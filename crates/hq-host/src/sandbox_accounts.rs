//! Which login directory belongs to the launch an agent runs in: a Claude Code profile with its own
//! `CLAUDE_CONFIG_DIR`, a Codex seat with its own `CODEX_HOME`. The sandbox hides every other
//! account's directory from the agent (`sandbox::wall`).

use std::path::{Path, PathBuf};

use crate::sandbox::home;

const CLAUDE_CONFIG_DIR_ENV: &str = "CLAUDE_CONFIG_DIR";
pub(crate) const DEFAULT_CLAUDE_DIR: &str = ".claude";
/// Other Codex seats (`~/.codex-<name>`, a `CODEX_HOME` of a second subscription) likewise.
const OTHER_CODEX_PREFIX: &str = ".codex-";
const CODEX_HOME_ENV: &str = "CODEX_HOME";
const DEFAULT_CODEX_DIR: &str = ".codex";

/// Where one Claude Code account keeps its state: the default `~/.claude` (with
/// `~/.claude.json` beside it), or the directory a launch profile names with
/// `CLAUDE_CONFIG_DIR` (with `.claude.json` inside it).
pub(crate) struct ClaudeConfig {
    pub(crate) dir: PathBuf,
    /// The directory holding `.claude.json`.
    pub(crate) json_dir: PathBuf,
    pub(crate) is_default: bool,
}

pub(crate) fn claude_config(env: &[(String, String)]) -> Option<ClaudeConfig> {
    let custom = env
        .iter()
        .find(|(k, _)| k == CLAUDE_CONFIG_DIR_ENV)
        .map(|(_, v)| PathBuf::from(v))
        .filter(|p| p.is_absolute() && p.is_dir());
    if let Some(dir) = custom {
        let dir = dir.canonicalize().unwrap_or(dir);
        return Some(ClaudeConfig {
            json_dir: dir.clone(),
            dir,
            is_default: false,
        });
    }
    let home = home()?;
    let home = home.canonicalize().unwrap_or(home);
    Some(ClaudeConfig {
        dir: home.join(DEFAULT_CLAUDE_DIR),
        json_dir: home,
        is_default: true,
    })
}

/// The Codex home a launch names with `CODEX_HOME`, when it is an existing absolute directory.
pub(crate) fn codex_home(env: &[(String, String)]) -> Option<PathBuf> {
    env.iter()
        .find(|(k, _)| k == CODEX_HOME_ENV)
        .map(|(_, v)| PathBuf::from(v))
        .filter(|p| p.is_absolute() && p.is_dir())
        .map(|p| p.canonicalize().unwrap_or(p))
}

/// The Codex logins a launch must not see: every `~/.codex-<name>` seat except the one it runs
/// on, and, for a Codex launch on a seat of its own, the default `~/.codex`, which is another
/// account then. A seat whose `CODEX_HOME` lies elsewhere is protected by being named by no one.
pub(crate) fn other_codex_seats(
    home: &Path,
    kind: Option<&str>,
    own: Option<&Path>,
) -> (Vec<PathBuf>, Option<PathBuf>) {
    let own_home = if kind == Some("codex") { own } else { None };
    let seats = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(OTHER_CODEX_PREFIX)
        })
        .map(|e| e.path())
        .filter(|p| own_home.is_none_or(|o| p.canonicalize().ok().as_deref() != Some(o)))
        .collect();
    let default = home.join(DEFAULT_CODEX_DIR);
    let on_a_seat = own_home.is_some_and(|o| !o.starts_with(&default));
    (seats, on_a_seat.then_some(default))
}
