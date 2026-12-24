//! Restore points: a way back from a command that changed files.
//!
//! One shape for the host that takes a restore point (`hq-host`'s `restore`) and the hub that
//! records and offers it (`host_run`, `host_undo`, the walk-away summary). A restore point is a
//! picture of a repository's working tree taken just before a command runs and another taken just
//! after it. Undo puts back only what the command changed, and only where nobody has changed it
//! since, so it can never wipe out later work.
//!
//! What a picture holds is every file git does not ignore: tracked files with their uncommitted
//! changes, and new files git has not been told about. Ignored files (`target/`, `node_modules/`,
//! `.env`) are not in it, so a command that would delete one is refused a restore point, and a
//! command that needs one in order to run without a card does not run.
//!
//! Ids name a point, never a path: a short lowercase word of letters and digits. The host finds
//! the point in the repository's own `refs/hq/restore/` and nothing a caller sends becomes a ref.

use serde::{Deserialize, Serialize};

/// The shape's version, so an older reader can tell a newer one.
pub const SCHEMA: u32 = 1;
/// Longest id.
pub const MAX_ID_CHARS: usize = 24;
/// Most path words one command hands the host to check.
pub const MAX_PATHS: usize = 16;
/// Files and bytes a restore point will hold of new, untracked files. Past it no point is taken.
pub const MAX_UNTRACKED_FILES: usize = 5_000;
pub const MAX_UNTRACKED_BYTES: u64 = 64 * 1024 * 1024;
/// Largest single file a point will hold (the host reads it back through a pipe).
pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Most files and bytes under the paths a command is about to delete, move or overwrite.
pub const MAX_PATH_FILES: usize = 20_000;
pub const MAX_PATH_BYTES: u64 = 256 * 1024 * 1024;
/// Most changed files one undo puts back. A bigger change is a job for git.
pub const MAX_UNDO_FILES: usize = 1_000;
/// Points kept per repository, and how long.
pub const KEEP_POINTS: usize = 200;
pub const KEEP_DAYS: i64 = 14;
/// Changed paths a report names.
pub const MAX_NAMED: usize = 12;

/// The folders coding agents keep a project's settings in.
const AGENT_FOLDERS: &[&str] = &[
    ".claude",
    ".cursor",
    ".codex",
    ".gemini",
    ".agents",
    ".opencode",
    ".copilot",
];
/// What in one of those can start a program or say what the agent may do. The rest is text it
/// reads (rules, skills, agents, commands).
const AGENT_ORDERS: &[&str] = &[
    "settings.json",
    "settings.local.json",
    "config.toml",
    "config.json",
    "cli.json",
    "permissions.json",
    "sandbox.json",
    "environment.json",
    "opencode.json",
    "opencode.jsonc",
    "hooks",
    "hooks.json",
    "mcp",
    "mcp.json",
    "mcp_config.json",
    "mcp-config.json",
    "plugin",
    "plugins",
];

/// Whether `path` ends in a name another program takes orders from: git, in any folder that holds
/// a `.git`, and a coding agent or an editor in its settings, hooks and tool servers. Those run
/// later and with none of a command's limits, so a command nobody approved does not get to write
/// one. In any case, as a Mac's disk does not tell them apart.
pub fn runs_later(path: &std::path::Path) -> bool {
    let mut names = path
        .components()
        .rev()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase());
    let Some(name) = names.next() else {
        return false;
    };
    let folder = names.next().unwrap_or_default();
    match folder.as_str() {
        _ if matches!(
            name.as_str(),
            ".git" | ".mcp.json" | "opencode.json" | "opencode.jsonc"
        ) =>
        {
            true
        }
        ".github" => matches!(name.as_str(), "hooks" | "mcp.json"),
        ".vscode" => matches!(name.as_str(), "mcp.json" | "tasks.json"),
        // Copilot's own, below GitHub's.
        "copilot" => {
            names.next().as_deref() == Some(".github")
                && matches!(name.as_str(), "settings.json" | "settings.local.json")
        }
        ".codex" if name == "rules" => true,
        folder => AGENT_FOLDERS.contains(&folder) && AGENT_ORDERS.contains(&name.as_str()),
    }
}

/// Whether `name` is a folder that holds such files, so putting a whole folder there, or a link,
/// brings them with it.
pub fn holds_orders(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_lowercase();
    matches!(name.as_str(), ".git" | ".github" | ".vscode")
        || AGENT_FOLDERS.contains(&name.as_str())
}

/// Whether `id` is a point id a host made.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_CHARS
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// What a command needs of a restore point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// No point is taken (reads, and builds with nothing to put back).
    Off,
    /// Take one when the host can, run the command either way.
    IfPossible,
    /// Take one or do not run: what a walk-away charter lifts the owner's yes for.
    Required,
}

/// The host's answer to taking a point (`host.restore_begin`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Begun {
    pub schema: u32,
    pub id: String,
}

/// The host's answer to closing a point after the command ran (`host.restore_seal`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sealed {
    pub schema: u32,
    pub id: String,
    /// Files the command added, changed or removed.
    pub changed: u32,
    /// The branch moved (a rebase, an amend, a reset).
    pub head_moved: bool,
    /// False when nothing changed, so nothing was kept.
    pub kept: bool,
    /// A few of the changed paths, from the repository's top folder.
    #[serde(default)]
    pub files: Vec<String>,
}

/// A file undo left as it is, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Left {
    pub path: String,
    pub why: String,
}

/// What an undo did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Undone {
    pub schema: u32,
    pub id: String,
    /// Files put back as they were (or made again).
    pub restored: u32,
    /// Files the command had made, now removed.
    pub removed: u32,
    /// Files left as they are, because they changed after the command or could not be written.
    #[serde(default)]
    pub left: Vec<Left>,
    /// The branch was moved back to where it stood.
    pub head_restored: bool,
    /// Why the branch was left, when it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_note: Option<String>,
}

impl Undone {
    /// Whether everything the command changed is back.
    pub fn complete(&self) -> bool {
        self.left.is_empty() && self.head_note.is_none()
    }
}

/// One point as a host lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub id: String,
    pub at: i64,
    pub command: String,
    pub changed: u32,
    pub head_moved: bool,
}

/// The first word of a command, with any folder in front of it dropped, for the point's label.
pub fn command_head(argv: &[String]) -> String {
    let first = argv.first().map(String::as_str).unwrap_or_default();
    let name = first.rsplit('/').next().unwrap_or(first);
    let sub = argv
        .get(1)
        .filter(|w| !w.starts_with('-'))
        .map(String::as_str)
        .filter(|_| matches!(name, "git" | "cargo" | "npm" | "pnpm" | "yarn" | "bun"));
    match sub {
        Some(s) => format!("{name} {s}"),
        None => name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_plain_lowercase_words() {
        assert!(valid_id("r1a2b3"));
        assert!(!valid_id(""));
        assert!(!valid_id("R1"));
        assert!(!valid_id("a/b"));
        assert!(!valid_id("a..b"));
        assert!(!valid_id(&"a".repeat(MAX_ID_CHARS + 1)));
    }

    #[test]
    fn a_label_is_the_program_and_its_subcommand() {
        let w = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(command_head(&w(&["git", "reset", "--hard"])), "git reset");
        assert_eq!(command_head(&w(&["/bin/rm", "-rf", "build"])), "rm");
        assert_eq!(command_head(&w(&["git", "-C", "x"])), "git");
    }

    #[test]
    fn what_a_later_program_takes_orders_from_is_told_from_text_it_reads() {
        let runs = |p: &str| runs_later(std::path::Path::new(p));
        for path in [
            ".git",
            "sub/.GIT",
            ".mcp.json",
            "app/.claude/settings.local.json",
            ".claude/hooks",
            ".cursor/hooks.json",
            ".cursor/mcp.json",
            ".codex/config.toml",
            ".codex/rules",
            ".gemini/settings.json",
            ".agents/hooks.json",
            ".github/copilot/settings.json",
            ".github/hooks",
            ".vscode/tasks.json",
            "opencode.json",
            ".opencode/plugins",
        ] {
            assert!(runs(path), "{path}");
        }
        for path in [
            "",
            "hooks",
            "src/config.toml",
            "settings.json",
            "mcp.json",
            ".claude/agents/a.md",
            ".claude/rules",
            ".cursor/rules",
            ".agents/skills",
            ".github/workflows/ci.yml",
            ".vscode/settings.json",
            "copilot/settings.json",
            ".claude/worktrees/x/settings.json",
        ] {
            assert!(!runs(path), "{path}");
        }
        assert!(holds_orders(".Cursor".as_ref()) && !holds_orders("cursor".as_ref()));
    }
}
