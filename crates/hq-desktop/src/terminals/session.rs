//! The live side of the terminals: shells started in the terminal host, and one attached view per
//! pane that is on screen. A pane's shell keeps running while nothing views it; `open` attaches
//! again and the host paints what the pane looks like now, so the window can close, reopen, or
//! change tabs and lose nothing.

use super::layout::PaneSpec;
use crate::agents::{self, AgentView};
use hq_host::attach::{KIND_CLOSE, KIND_EXIT, KIND_OUT, KIND_SCREEN, KIND_SCROLLBACK};
use hq_host::{AttachWriter, Client, ClientError};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What a pane's viewer is told, in the order the host sends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PaneEvent {
    /// Rows that scrolled off before the viewer attached, as text ready to write to a terminal.
    Scrollback { bytes: Vec<u8> },
    /// The screen as it is now: write it after the scrollback.
    Screen {
        rows: u16,
        cols: u16,
        bytes: Vec<u8>,
    },
    /// New output.
    Out { bytes: Vec<u8> },
    /// The shell ended with this code.
    Exit { code: u32 },
    /// The view ended: the pane is gone, or this viewer fell too far behind. The shell may live.
    Closed { reason: String },
}

pub type Sink = Arc<dyn Fn(&str, PaneEvent) + Send + Sync>;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("{0}")]
    Host(String),
    #[error("pane {0} is not open")]
    NotOpen(String),
}

impl From<ClientError> for SessionError {
    fn from(e: ClientError) -> Self {
        SessionError::Host(crate::plain::words(&e.to_string()))
    }
}

/// How a new shell is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellSpec {
    pub argv: Vec<String>,
    /// Added to the host's own allowlisted environment.
    pub env: Vec<(String, String)>,
}

impl ShellSpec {
    /// A login shell, so the person's profile runs as it does in any terminal window. The agent
    /// socket and a UTF-8 locale are passed on because the host's environment filter drops the
    /// first and a launched app often lacks the second.
    pub fn new(shell: Option<&str>, ssh_auth_sock: Option<&str>, lang: Option<&str>) -> Self {
        let shell = shell
            .filter(|s| Path::new(s).is_absolute())
            .map(str::to_string)
            .unwrap_or_else(|| default_shell().to_string());
        let mut env = vec![
            ("COLORTERM".to_string(), "truecolor".to_string()),
            ("TERM_PROGRAM".to_string(), "hq".to_string()),
            (
                "LANG".to_string(),
                lang.filter(|l| !l.is_empty())
                    .unwrap_or("en_US.UTF-8")
                    .to_string(),
            ),
        ];
        if let Some(sock) = ssh_auth_sock.filter(|s| !s.is_empty()) {
            env.push(("SSH_AUTH_SOCK".to_string(), sock.to_string()));
        }
        Self {
            argv: vec![shell, "-l".to_string()],
            env,
        }
    }

    /// One more variable for every shell this starts.
    pub fn with_env(mut self, key: &str, value: &str) -> Self {
        self.env.push((key.to_string(), value.to_string()));
        self
    }

    pub fn from_env() -> Self {
        Self::new(
            std::env::var("SHELL").ok().as_deref(),
            std::env::var("SSH_AUTH_SOCK").ok().as_deref(),
            std::env::var("LANG").ok().as_deref(),
        )
    }
}

fn default_shell() -> &'static str {
    if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        "/bin/sh"
    }
}

struct Link {
    id: u64,
    writer: AttachWriter,
}

pub struct Sessions {
    dir: PathBuf,
    shell: ShellSpec,
    sink: Sink,
    links: Arc<Mutex<HashMap<String, Link>>>,
    next_link: Mutex<u64>,
    opening: Mutex<()>,
}

impl Sessions {
    pub fn new(host_dir: PathBuf, shell: ShellSpec, sink: Sink) -> Self {
        Self {
            dir: host_dir,
            shell,
            sink,
            links: Arc::default(),
            next_link: Mutex::new(1),
            opening: Mutex::new(()),
        }
    }

    /// Starts the pane's shell when the host has none by that name, then attaches a view to it.
    /// An earlier view of the same pane is ended first, so the pane has one viewer. Blocking.
    pub fn open(&self, pane: &PaneSpec, rows: u16, cols: u16) -> Result<(), SessionError> {
        // One open at a time: two views of the same pane starting at once would each see the other's
        // half-made shell (one removes what the other just started).
        let _one_at_a_time = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        self.start_if_needed(pane, rows, cols)?;
        self.detach(&pane.id);
        let attach = match self.attach_when_there(&pane.id, Some((rows, cols))) {
            Ok(attach) => attach,
            // It ended between the start and the attach. Show what it printed and how it ended,
            // so a shell that fails at once (a folder that is gone) says why.
            Err(e) if e.code() == Some("agent_exited") => {
                self.show_ended(&pane.id);
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        self.link_up(&pane.id, attach);
        Ok(())
    }

    /// Views a pane that already runs, without starting anything: how the helpers HQ drives are
    /// looked at. With no `size` the pane keeps the size it has (the view does not resize someone
    /// else's terminal); with one, the pane takes it, as when a person takes over. Blocking.
    pub fn watch(&self, pane: &str, size: Option<(u16, u16)>) -> Result<(), SessionError> {
        let _one_at_a_time = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        self.detach(pane);
        match self.attach_when_there(pane, size) {
            Ok(attach) => {
                self.link_up(pane, attach);
                Ok(())
            }
            Err(e) if e.code() == Some("agent_exited") => {
                self.show_ended(pane);
                Ok(())
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Starts reading an attached view and passing it to the sink, in a thread of its own.
    fn link_up(&self, pane: &str, attach: hq_host::Attach) {
        let (mut reader, writer) = attach.split();
        let id = {
            let mut next = self.next_link.lock().unwrap();
            *next += 1;
            *next
        };
        self.links
            .lock()
            .unwrap()
            .insert(pane.to_string(), Link { id, writer });
        let (name, sink, links) = (pane.to_string(), self.sink.clone(), self.links.clone());
        std::thread::spawn(move || {
            let reason = pump(&mut reader, &name, &sink);
            let mut links = links.lock().unwrap();
            // A newer view of this pane may have replaced ours; leave it be.
            if links.get(&name).is_some_and(|l| l.id == id) {
                links.remove(&name);
            }
            drop(links);
            sink(&name, PaneEvent::Closed { reason });
        });
    }

    /// Attaches. A shell the host is bringing back after its own restart is named but not there
    /// for a moment, so "not found" is tried again for a few seconds.
    fn attach_when_there(
        &self,
        pane: &str,
        size: Option<(u16, u16)>,
    ) -> Result<hq_host::Attach, ClientError> {
        let mut tries = 0;
        loop {
            match Client::connect(&self.dir)?.attach(pane, size, None) {
                Err(e) if e.code() == Some("agent_not_found") && tries < 120 => {
                    tries += 1;
                    // Looked at every 25 ms (for the same few seconds as before), so a restored
                    // shell is shown the moment the host has it.
                    std::thread::sleep(Duration::from_millis(25));
                }
                other => return other,
            }
        }
    }

    fn show_ended(&self, pane: &str) {
        let Ok(mut client) = Client::connect(&self.dir) else {
            return;
        };
        if let Ok(read) = client.call("agent.read", json!({ "name": pane })) {
            let text = read.get("text").and_then(|t| t.as_str()).unwrap_or("");
            if !text.is_empty() {
                let bytes = text.replace('\n', "\r\n").into_bytes();
                (self.sink)(pane, PaneEvent::Out { bytes });
            }
        }
        let code = client
            .call("agent.get", json!({ "name": pane }))
            .ok()
            .and_then(|i| i.get("exit_code").and_then(|c| c.as_u64()))
            .unwrap_or(0) as u32;
        (self.sink)(pane, PaneEvent::Exit { code });
        (self.sink)(
            pane,
            PaneEvent::Closed {
                reason: "the shell has ended".to_string(),
            },
        );
    }

    /// What a shell in `pane` is started with: the environment the window supplies, and the pane's
    /// own name so an agent in it can ask `hq space` who else is around.
    fn env_for(&self, pane: &str) -> serde_json::Map<String, serde_json::Value> {
        self.shell
            .env
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .chain([("HQ_PANE".to_string(), json!(pane))])
            .collect()
    }

    /// Starts again every shell a restarted host remembers and is waiting to be told how to start
    /// (the environment only the window can supply). Returns their names. A host that remembers
    /// nothing returns an empty list.
    pub fn resume_awaiting(&self) -> Result<Vec<String>, SessionError> {
        let _one_at_a_time = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        let mut client = Client::connect(&self.dir)?;
        let waiting = client.call("agent.awaiting", json!({}))?;
        let names: Vec<String> = waiting
            .get("agents")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
            .filter_map(|a| a.get("name").and_then(|n| n.as_str()).map(String::from))
            .collect();
        for name in &names {
            client.call(
                "agent.resume",
                json!({ "name": name, "env": self.env_for(name) }),
            )?;
        }
        Ok(names)
    }

    /// Types `text` into a pane's shell as if the person had, without a view being open.
    pub fn send_text(&self, pane: &str, text: &str) -> Result<(), SessionError> {
        let mut client = Client::connect(&self.dir)?;
        client.call("agent.send_text", json!({ "name": pane, "text": text }))?;
        Ok(())
    }

    /// Pastes `text` and presses Enter in a pane via the host's `agent.prompt` call, which also
    /// refuses if the pane is waiting at a dialog.
    pub fn prompt(&self, pane: &str, text: &str) -> Result<(), SessionError> {
        let mut client = Client::connect(&self.dir)?;
        client.call("agent.prompt", json!({ "name": pane, "text": text }))?;
        Ok(())
    }

    /// What is left of one agent lane's allowance on this computer, read by this host from the
    /// agent's own login (`host.quota`). The host caches a reading for a minute. Only the readings
    /// that match `lane` come back, and a lane the host left out comes back as an unknown reading that says why. An older host ignores the flag and sends nothing.
    pub fn quota(&self, lane: &str) -> Result<serde_json::Value, SessionError> {
        let mut client = Client::connect(&self.dir)?;
        let reply = client.call(
            "host.quota",
            json!({ "lane": lane, "explain_missing": true }),
        )?;
        Ok(reply.get("quotas").cloned().unwrap_or_else(|| json!([])))
    }

    /// The process id of the host at this folder, when it answers.
    pub fn host_pid(&self) -> Option<u32> {
        let mut client = Client::connect(&self.dir).ok()?;
        let status = client.call("host.status", json!({})).ok()?;
        status
            .get("pid")
            .and_then(|p| p.as_u64())
            .and_then(|p| u32::try_from(p).ok())
    }

    fn start_if_needed(&self, pane: &PaneSpec, rows: u16, cols: u16) -> Result<(), SessionError> {
        let mut client = Client::connect(&self.dir)?;
        let listed = client.call("agent.list", json!({}))?;
        let mut known = false;
        for entry in listed
            .get("agents")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
        {
            if entry.get("name").and_then(|n| n.as_str()) == Some(pane.id.as_str()) {
                if entry.get("status").and_then(|s| s.as_str()) == Some("exited") {
                    // A finished shell is replaced by a new one in the same place.
                    client.call("agent.remove", json!({ "name": pane.id }))?;
                } else {
                    known = true;
                }
            }
        }
        if known {
            return Ok(());
        }
        let argv = pane.argv.clone().unwrap_or_else(|| self.shell.argv.clone());
        let env = self.env_for(&pane.id);
        // After the host restarted, a shell it remembers waits to be started again with the
        // environment its starter supplies: this is that starter.
        if let Ok(waiting) = client.call("agent.awaiting", json!({}))
            && waiting
                .get("agents")
                .and_then(|a| a.as_array())
                .is_some_and(|all| {
                    all.iter()
                        .any(|a| a.get("name").and_then(|n| n.as_str()) == Some(pane.id.as_str()))
                })
        {
            client.call("agent.resume", json!({ "name": pane.id, "env": env }))?;
            return Ok(());
        }
        let spawned = client.call(
            "agent.spawn",
            json!({
                "name": pane.id,
                "argv": argv,
                // After a host restart the same shell comes back in the same folder.
                "resume_argv": argv,
                "cwd": pane.folder,
                "env": env,
                "rows": rows,
                "cols": cols,
            }),
        );
        match spawned {
            Ok(_) => Ok(()),
            // Another view of the same pane started it a moment ago: the shell is there, attach.
            Err(e) if e.code() == Some("name_taken") => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Types into a pane. Blocking only for as long as the socket takes to accept the bytes.
    pub fn input(&self, pane: &str, bytes: &[u8]) -> Result<(), SessionError> {
        let mut links = self.links.lock().unwrap();
        let link = links
            .get_mut(pane)
            .ok_or_else(|| SessionError::NotOpen(pane.to_string()))?;
        Ok(link.writer.input(bytes)?)
    }

    pub fn resize(&self, pane: &str, rows: u16, cols: u16) -> Result<(), SessionError> {
        let mut links = self.links.lock().unwrap();
        let link = links
            .get_mut(pane)
            .ok_or_else(|| SessionError::NotOpen(pane.to_string()))?;
        Ok(link.writer.resize(rows, cols)?)
    }

    /// Ends the view of a pane. Its shell keeps running.
    pub fn detach(&self, pane: &str) {
        if let Some(mut link) = self.links.lock().unwrap().remove(pane) {
            link.writer.detach();
        }
    }

    /// Ends the view of every pane, as when the window closes. The shells keep running.
    pub fn detach_all(&self) {
        let all: Vec<Link> = self.links.lock().unwrap().drain().map(|(_, l)| l).collect();
        for mut link in all {
            link.writer.detach();
        }
    }

    /// Stops a pane's shell and everything it started, and forgets it.
    pub fn remove(&self, pane: &str) -> Result<(), SessionError> {
        self.detach(pane);
        match Client::connect(&self.dir)?.call("agent.remove", json!({ "name": pane })) {
            Ok(_) => Ok(()),
            // Already gone is the state asked for.
            Err(e) if e.code() == Some("agent_not_found") => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Tells the host to read a pane's screen as an agent of this kind (`None` to stop), because
    /// someone started one in its shell. A kind the host has no rule file for is not an error to
    /// try again: the pane is an agent whose state the host cannot read, and says `unknown`.
    pub fn set_detect(&self, pane: &str, kind: Option<&str>) -> Result<(), SessionError> {
        match Client::connect(&self.dir)?
            .call("agent.set_detect", json!({ "name": pane, "agent": kind }))
        {
            Ok(_) => Ok(()),
            Err(e) if e.code() == Some("unsupported") => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// What the host knows of every pane: the sidebar's Working and Idle groups come from it.
    pub fn status(&self) -> agents::AgentsView {
        agents::read(&self.dir)
    }

    pub fn agent(&self, pane: &str) -> Option<AgentView> {
        self.status().agents.into_iter().find(|a| a.name == pane)
    }
}

/// Reads frames until the stream ends and passes each on. Returns why it ended.
fn pump(reader: &mut hq_host::AttachReader, pane: &str, sink: &Sink) -> String {
    loop {
        match reader.next_frame() {
            Ok(Some((kind, payload))) => match kind {
                KIND_SCROLLBACK => sink(pane, PaneEvent::Scrollback { bytes: payload }),
                KIND_SCREEN if payload.len() >= 4 => {
                    let rows = u16::from_le_bytes([payload[0], payload[1]]);
                    let cols = u16::from_le_bytes([payload[2], payload[3]]);
                    sink(
                        pane,
                        PaneEvent::Screen {
                            rows,
                            cols,
                            bytes: payload[4..].to_vec(),
                        },
                    );
                }
                KIND_OUT => sink(pane, PaneEvent::Out { bytes: payload }),
                KIND_EXIT if payload.len() >= 4 => sink(
                    pane,
                    PaneEvent::Exit {
                        code: u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
                    },
                ),
                KIND_CLOSE => return String::from_utf8_lossy(&payload).into_owned(),
                _ => {}
            },
            Ok(None) => return "the host ended the view".to_string(),
            Err(e) => return e.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_shell_is_a_login_shell_with_the_agent_socket_and_a_locale() {
        let s = ShellSpec::new(Some("/bin/zsh"), Some("/tmp/agent.sock"), None);
        assert_eq!(s.argv, ["/bin/zsh", "-l"]);
        let get = |k: &str| s.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("SSH_AUTH_SOCK"), Some("/tmp/agent.sock"));
        assert_eq!(get("LANG"), Some("en_US.UTF-8"));
        assert_eq!(get("COLORTERM"), Some("truecolor"));
    }

    #[test]
    fn a_relative_or_missing_shell_falls_back_to_the_default() {
        for given in [None, Some("zsh"), Some("")] {
            let s = ShellSpec::new(given, None, Some("fr_FR.UTF-8"));
            assert_eq!(s.argv[0], default_shell());
            assert!(s.env.iter().any(|(k, v)| k == "LANG" && v == "fr_FR.UTF-8"));
            assert!(!s.env.iter().any(|(k, _)| k == "SSH_AUTH_SOCK"));
        }
    }
}
