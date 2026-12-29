//! `desktop.term`: the way HQ reaches the shells and agents in the desktop app's own terminals.
//!
//! The app keeps its terminals in a host of its own (`~/.hq/desktop/terminals`, see
//! `hq-desktop`'s `own_host`), apart from the host that runs HQ's helpers, so that host's
//! sandbox stays on and the owner's shells stay unsandboxed. HQ only ever talks to the machine's
//! own host, over the gate or a socket. This method is the one bridge between the two: it takes
//! `{method, params}`, runs that one call against the terminals' host and returns its answer, so
//! `host_agents`, `host_read` and `host_send` work on the owner's terminals unchanged, with the
//! same cards and the same taint marks as everywhere else.
//!
//! Only a short list of calls goes through. Looking (list, get, read, follow, pending, wait),
//! typing (text, keys, a prompt, an answer) and sizing, so the owner can read a terminal on a
//! small screen. Nothing in `desktop.term` starts, ends, resumes or removes a pane. A lockdown on the machine's host refuses the typing calls, because lockdown is the one stop
//! that must hold for every way of reaching an agent.
//!
//! One thing does start a pane, under a method of its own: `desktop.term_open` ([`open`]) adds a
//! terminal of the owner's own, a login shell with no sandbox, exactly what the app's New tab
//! gives them. The app shows it as a tab of theirs (a note in `~/.hq/desktop/opened/` tells it
//! to), so they can watch it, type in it and close it. HQ asks for it only after the owner said
//! yes to that terminal on a card (`desk_terminal` in `hq-tools`). Nothing here ends one.
//!
//! Each typing call leaves a stamp (`~/.hq/desktop/driven/<pane>.json`), which `desktop.look`
//! turns into `hq_input_secs_ago` on that pane, so the owner (and HQ) can tell a terminal HQ has
//! been typing into from one it has not touched. The stamp holds a time and nothing else.

use crate::client::{Client, ClientError};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Calls that only look.
const LOOKS: [&str; 10] = [
    "agent.follow",
    "agent.list",
    "agent.get",
    "agent.read",
    "agent.read_since",
    "agent.pending",
    "agent.wait",
    "agent.head",
    "agent.files",
    "agent.image",
];

/// Calls that put something into a pane.
const TYPES: [&str; 6] = [
    "agent.resize",
    "agent.send_text",
    "agent.paste",
    "agent.prompt",
    "agent.send_keys",
    "agent.answer",
];

/// How long a stamp counts as "HQ has been in this terminal", in `desktop.look`.
pub(crate) const DRIVEN_FOR_SECS: i64 = 3600;

/// Terminals opened for agents that may run at once. A forgotten one costs a process.
pub const MAX_OPENED: usize = 8;
const ROWS: u16 = 40;
const COLS: u16 = 120;

/// Where the app looks for terminals opened from outside it, to give each a tab.
pub fn opened_dir() -> PathBuf {
    crate::desk::desktop_dir().join("opened")
}

/// Tried in order when the host was started without `SHELL`.
fn login_shell() -> Option<String> {
    std::env::var("SHELL")
        .ok()
        .into_iter()
        .chain(["/bin/zsh", "/bin/bash", "/bin/sh"].map(String::from))
        .find(|s| s.starts_with('/') && Path::new(s).is_file())
}

/// What the app's own shells are started with (`hq_desktop::terminals::session::ShellSpec`), so a
/// terminal opened here behaves like one the owner opened.
fn shell_env(name: &str) -> serde_json::Map<String, Value> {
    let mut env = serde_json::Map::new();
    let lang = std::env::var("LANG")
        .ok()
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "en_US.UTF-8".into());
    for (key, value) in [
        ("COLORTERM", "truecolor".to_string()),
        ("TERM_PROGRAM", "hq".to_string()),
        ("LANG", lang),
        ("HQ_PANE", name.to_string()),
        (
            "HQ_PRESENCE_DIR",
            crate::desk::notes_dir().to_string_lossy().into_owned(),
        ),
    ] {
        env.insert(key.into(), json!(value));
    }
    if let Ok(sock) = std::env::var("SSH_AUTH_SOCK")
        && !sock.is_empty()
    {
        env.insert("SSH_AUTH_SOCK".into(), json!(sock));
    }
    env
}

/// Refused on a locked-down computer: nothing new runs there and nothing is typed.
fn refuse_locked_down(what: &str) -> Result<(), (&'static str, String)> {
    match crate::lockdown::read(&hq_core::config::native_host_dir()) {
        Some(lock) => Err((
            "locked_down",
            format!(
                "this computer is locked down ({}); {what} until it is unlocked there",
                lock.reason
            ),
        )),
        None => Ok(()),
    }
}

fn unreachable() -> (&'static str, String) {
    (
        "desk_unreachable",
        "the desktop app's terminals are not running; open the app on that computer once".into(),
    )
}

/// Answers `desktop.term_open` `{name, cwd?, check?}`: a new terminal in the desktop app's
/// Terminals. With `check`, only says whether one could be opened, so nobody is asked to approve
/// a terminal that cannot be.
pub(crate) fn open(params: &Value, now: i64) -> Result<Value, (&'static str, String)> {
    open_in(params, now, &terminals_dir(), &opened_dir())
}

fn open_in(
    params: &Value,
    now: i64,
    terminals: &Path,
    opened: &Path,
) -> Result<Value, (&'static str, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let plain = name
        .strip_prefix(crate::DESK_OPENED_PREFIX)
        .is_some_and(|rest| {
            !rest.is_empty() && rest.len() <= 32 && rest.chars().all(|c| c.is_ascii_alphanumeric())
        });
    if !plain {
        return Err(("bad_params", "not a name for an opened terminal".into()));
    }
    let asked = params
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let cwd = match asked {
        Some(path) => PathBuf::from(path),
        None => std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or(("bad_params", "name a folder".to_string()))?,
    };
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err((
            "bad_params",
            "the folder must be the full path of a folder that exists on this computer".into(),
        ));
    }
    refuse_locked_down("no terminal is opened")?;
    let shell = login_shell().ok_or((
        "unsupported",
        "this computer has no shell to start".to_string(),
    ))?;
    let mut client = Client::connect(terminals).map_err(|_| unreachable())?;
    client.set_timeout(Some(std::time::Duration::from_secs(60)));
    let failed = |e: ClientError| ("desk_error", e.to_string());
    let listed = client.call("agent.list", json!({})).map_err(failed)?;
    let running = listed
        .get("agents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|a| {
            a.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.starts_with(crate::DESK_OPENED_PREFIX))
                && a.get("status").and_then(Value::as_str) != Some("exited")
        })
        .count();
    if running >= MAX_OPENED {
        return Err((
            "too_many_agents",
            format!("{MAX_OPENED} terminals opened for agents are running; close one first"),
        ));
    }
    if params.get("check").and_then(Value::as_bool) == Some(true) {
        return Ok(json!({ "pane": name, "cwd": cwd }));
    }
    let argv = vec![shell, "-l".to_string()];
    client
        .call(
            "agent.spawn",
            json!({
                "name": name,
                "argv": argv,
                "resume_argv": argv,
                "cwd": cwd,
                "env": shell_env(name),
                "rows": ROWS,
                "cols": COLS,
            }),
        )
        .map_err(failed)?;
    // Without the note the terminal runs but has no tab, so say so rather than fail: it is there.
    let noted = std::fs::create_dir_all(opened).is_ok()
        && std::fs::write(
            opened.join(format!("{name}.json")),
            json!({ "pane": name, "folder": cwd, "at": now }).to_string(),
        )
        .is_ok();
    Ok(json!({ "pane": name, "cwd": cwd, "tab": noted }))
}

/// Where the app's own terminals' host keeps its socket.
pub fn terminals_dir() -> PathBuf {
    hq_core::config::desktop_terminals_dir()
}

/// Where the typing stamps are kept.
pub fn driven_dir() -> PathBuf {
    crate::desk::desktop_dir().join("driven")
}

/// A stamp file name for a pane: its id with anything unusual dropped, so a pane id can never
/// name a path outside the folder.
fn stamp_name(pane: &str) -> String {
    let clean: String = pane
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(80)
        .collect();
    format!("{clean}.json")
}

/// Records that HQ typed into `pane` at `now`. Best effort: a stamp that cannot be written never
/// stops the typing it describes.
pub(crate) fn stamp(dir: &Path, pane: &str, now: i64) {
    if pane.is_empty() || std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let _ = std::fs::write(dir.join(stamp_name(pane)), json!({ "at": now }).to_string());
}

/// When HQ last typed into `pane`, if the stamp is still recent at `now`.
pub(crate) fn driven_secs_ago(dir: &Path, pane: &str, now: i64) -> Option<i64> {
    let text = std::fs::read_to_string(dir.join(stamp_name(pane))).ok()?;
    let at = serde_json::from_str::<Value>(&text)
        .ok()?
        .get("at")?
        .as_i64()?;
    let ago = (now - at).max(0);
    (ago <= DRIVEN_FOR_SECS).then_some(ago)
}

/// The error codes a caller on the other end tells apart; any other code of the terminals' host
/// comes back as `desk_error` with its own code and words in the message.
fn static_code(code: &str) -> &'static str {
    match code {
        "agent_not_found" => "agent_not_found",
        "invalid_keys" => "invalid_keys",
        "not_blocked" => "not_blocked",
        "no_pending" => "no_pending",
        _ => "desk_error",
    }
}

/// Answers `desktop.term`.
pub(crate) fn call(params: &Value, now: i64) -> Result<Value, (&'static str, String)> {
    let method = params
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let inner = params.get("params").cloned().unwrap_or_else(|| json!({}));
    if !inner.is_object() {
        return Err(("bad_params", "`params` must be a JSON object".into()));
    }
    let typing = TYPES.contains(&method);
    if !typing && !LOOKS.contains(&method) {
        return Err((
            "desk_refused",
            format!(
                "{method:?} is not something HQ may do in the desktop app's terminals: it can \
                 look, and type into a pane, but not start, stop, resume or remove one"
            ),
        ));
    }
    if typing {
        refuse_locked_down("nothing is typed into any terminal")?;
    }
    let dir = terminals_dir();
    let mut client = Client::connect(&dir).map_err(|_| unreachable())?;
    client.set_timeout(Some(std::time::Duration::from_secs(60)));
    let reply = client.call(method, inner.clone());
    // Stamp after a typing call that reached the pane, not before, so a refused one leaves none.
    // The owner at their own terminal from another device (`owner`) is not HQ typing.
    let owner = params.get("owner").and_then(Value::as_bool) == Some(true);
    if typing && !owner && reply.is_ok() {
        let pane = inner
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        stamp(&driven_dir(), pane, now);
    }
    reply.map_err(|e| match e {
        ClientError::Remote { code, message } => {
            let known = static_code(&code);
            if known == "desk_error" {
                (known, format!("{code}: {message}"))
            } else {
                (known, message)
            }
        }
        other => ("desk_unreachable", other.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_id_cannot_name_a_path() {
        assert_eq!(stamp_name("../../etc/passwd"), "etcpasswd.json");
        assert_eq!(stamp_name("t-3_a"), "t-3_a.json");
    }

    #[test]
    fn a_stamp_is_read_back_until_it_is_old() {
        let dir = tempfile::tempdir().unwrap();
        stamp(dir.path(), "t1", 1_000);
        assert_eq!(driven_secs_ago(dir.path(), "t1", 1_090), Some(90));
        assert_eq!(
            driven_secs_ago(dir.path(), "t1", 1_000 + DRIVEN_FOR_SECS + 1),
            None
        );
        assert_eq!(driven_secs_ago(dir.path(), "t2", 1_090), None);
    }

    #[test]
    fn starting_and_ending_panes_are_refused_before_anything_is_connected() {
        for m in [
            "agent.spawn",
            "agent.kill",
            "agent.remove",
            "agent.resume",
            "host.exec",
            "host.terminal_open",
        ] {
            let err = call(&json!({"method": m, "params": {}}), 0).unwrap_err();
            assert_eq!(err.0, "desk_refused", "{m}");
        }
    }

    #[test]
    fn only_a_plain_opened_name_and_a_real_folder_open_a_terminal() {
        let nowhere = tempfile::tempdir().unwrap();
        let open = |params: Value| {
            open_in(&params, 0, nowhere.path(), &nowhere.path().join("opened"))
                .unwrap_err()
                .0
        };
        for name in ["", "t1", "ag-", "ag-../x", "ag-a b", "hqterm-main"] {
            assert_eq!(open(json!({ "name": name })), "bad_params", "{name:?}");
        }
        for cwd in ["code", "/no/such/folder"] {
            assert_eq!(open(json!({ "name": "ag-1", "cwd": cwd })), "bad_params");
        }
        // Everything right, but no terminals host there: nothing is noted for the app.
        let here = nowhere.path().to_str().unwrap();
        assert_eq!(
            open(json!({ "name": "ag-1", "cwd": here })),
            "desk_unreachable"
        );
        assert!(!nowhere.path().join("opened").exists());
    }

    #[test]
    fn params_must_be_an_object() {
        let err = call(&json!({"method": "agent.list", "params": [1]}), 0).unwrap_err();
        assert_eq!(err.0, "bad_params");
    }
}
