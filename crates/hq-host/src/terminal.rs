//! `host.terminal_open`: a shell of the owner's own for HQ's chat, kept open between messages.
//!
//! `host.exec` runs one command and ends, and a background job runs behind the helper sandbox. An
//! ssh session, an `adb shell` or a board's serial log needs neither: it needs a terminal that stays
//! open, with the owner's logins. This starts one in a pane of the host, so everything a pane
//! already has works on it: `agent.read_since` for what is new, `agent.send_text` and
//! `agent.send_keys` to type, the desktop app to watch it or take it over.
//!
//! It is the owner's login shell with no sandbox, also on a host that starts only sandboxed agents,
//! because the owner is the one it stands for: it can do what `host.exec` already can, and only the
//! same operator token reaches it. What HQ may type into it is decided by HQ's governance before
//! the call (`host_terminal` in `hq-tools`). The caller names no program: the shell is this
//! computer's own.
//!
//! Its name starts with [`crate::TERMINAL_PREFIX`], which nothing else may use, so a caller can tell a terminal
//! from a helper by name alone. A lockdown stops it like any pane. It does not come back after the
//! host restarts, and one nobody used for [`IDLE_TTL`] is closed.

use crate::error::HostError;
use crate::host::{Host, PaneStatus, SpawnSpec};
use crate::names::is_terminal_name;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Terminals open at once. A forgotten one costs a process and a scrollback.
pub const MAX_OPEN: usize = 8;
/// Closed after this long with nothing printed and nothing typed.
const IDLE_TTL: Duration = Duration::from_secs(8 * 60 * 60);
/// Wide enough that a build line or a log line is not folded.
const ROWS: u16 = 50;
const COLS: u16 = 200;
/// The owner's handles a login shell normally has and an agent never gets (`env.rs`).
const OWNER_ENV: &[&str] = &["SSH_AUTH_SOCK", "XDG_RUNTIME_DIR"];
/// Tried in order when the host was started without `SHELL`.
const SHELLS: &[&str] = &["/bin/zsh", "/bin/bash", "/bin/sh"];

/// What was opened.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Opened {
    pub name: String,
    pub cwd: PathBuf,
    pub shell: String,
}

/// The shell to start: `SHELL` when it is a real program, else the first of [`SHELLS`] there is.
fn shell_from(env: Option<String>, exists: impl Fn(&str) -> bool) -> Option<String> {
    env.into_iter()
        .chain(SHELLS.iter().map(|s| s.to_string()))
        .find(|s| s.starts_with('/') && exists(s))
}

/// The folder to start in: the one asked for, or the home folder.
fn folder(asked: Option<&str>, home: Option<PathBuf>) -> Result<PathBuf, HostError> {
    let dir = match asked.map(str::trim).filter(|s| !s.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => home.ok_or(HostError::Unsupported(
            "this host does not know its home folder; name a folder",
        ))?,
    };
    if !dir.is_absolute() || !dir.is_dir() {
        return Err(HostError::Unsupported(
            "the folder must be the full path of a folder that exists on this computer",
        ));
    }
    Ok(dir)
}

/// Opens a terminal called `name` in `cwd` (the home folder when `None`).
pub fn open(host: &Host, name: &str, cwd: Option<&str>) -> Result<Opened, HostError> {
    if !is_terminal_name(name) {
        return Err(HostError::InvalidName(name.to_string()));
    }
    let (running, ended): (Vec<_>, Vec<_>) = host
        .list()
        .into_iter()
        .filter(|p| is_terminal_name(&p.name))
        .partition(|p| p.status == PaneStatus::Running);
    // A shell that was left with `exit` keeps its last screen until the next one is opened.
    for old in ended {
        let _ = host.remove(&old.name);
    }
    if running.len() >= MAX_OPEN {
        return Err(HostError::TooManyAgents(MAX_OPEN));
    }
    let shell = shell_from(std::env::var("SHELL").ok(), |s| Path::new(s).is_file()).ok_or(
        HostError::Unsupported("this computer has no shell to start"),
    )?;
    let cwd = folder(cwd, std::env::var_os("HOME").map(PathBuf::from))?;

    let mut spec = SpawnSpec::new(name, vec![shell.clone(), "-l".into()], &cwd);
    spec.owner_shell = true;
    spec.rows = ROWS;
    spec.cols = COLS;
    spec.idle_ttl = Some(IDLE_TTL);
    spec.env = OWNER_ENV
        .iter()
        .filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?)))
        // A pager waits for a key at the end of every long answer.
        .chain([("PAGER", "cat"), ("GIT_PAGER", "cat")].map(|(k, v)| (k.into(), v.into())))
        .chain([(crate::ops::STARTED_BY_ENV.to_string(), "chat".to_string())])
        .collect();
    spec.meta = [
        ("spawned_by_kind", "ask"),
        ("purpose", "terminal"),
        ("label", "HQ's terminal"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    host.spawn(spec)?;
    Ok(Opened {
        name: name.to_string(),
        cwd,
        shell,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_is_the_owners_and_falls_back_to_one_that_is_there() {
        let all = |_: &str| true;
        assert_eq!(
            shell_from(Some("/opt/bin/fish".into()), all).as_deref(),
            Some("/opt/bin/fish")
        );
        assert_eq!(shell_from(None, all).as_deref(), Some("/bin/zsh"));
        let only_sh = |s: &str| s == "/bin/sh";
        assert_eq!(
            shell_from(Some("/gone/zsh".into()), only_sh).as_deref(),
            Some("/bin/sh")
        );
        // A name is looked up on a PATH somebody else may have set.
        assert_eq!(
            shell_from(Some("zsh".into()), only_sh).as_deref(),
            Some("/bin/sh")
        );
        assert_eq!(shell_from(None, |_| false), None);
    }

    #[test]
    fn it_starts_at_home_or_in_a_folder_that_exists() {
        let here = tempfile::tempdir().unwrap();
        let path = here.path().to_str().unwrap();
        assert_eq!(folder(Some(path), None).unwrap(), here.path());
        assert_eq!(
            folder(Some("  "), Some(here.path().into())).unwrap(),
            here.path()
        );
        assert!(folder(None, None).is_err());
        assert!(folder(Some("code/app"), None).is_err());
        assert!(folder(Some(&format!("{path}/missing")), None).is_err());
    }
}
