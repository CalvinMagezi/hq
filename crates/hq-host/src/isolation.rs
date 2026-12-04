//! What a strict helper is kept from seeing of the owner's own setup: tools and instructions.
//!
//! The strict sandbox limits files and the network, but a coding agent also loads things the
//! operator configured for themselves: every MCP server in their global config (a local stdio
//! server runs inside the sandbox and reads whatever the sandbox lets it; a remote one on an
//! allowed host such as HQ's own gateway answers with the operator's own key), the connectors tied
//! to their account, and their personal instruction files, which can grant authority (merge your
//! own pull requests) a helper must not have. A strict helper gets HQ's one session server and
//! nothing else, by whatever each CLI offers:
//!
//! | kind      | how                                                                         | level |
//! |-----------|-----------------------------------------------------------------------------|-------|
//! | `claude`  | `--strict-mcp-config --no-chrome`, `ENABLE_CLAUDEAI_MCP_SERVERS=false`, the personal `CLAUDE.md` masked | [`Level::Flags`] |
//! | `codex`   | `-c mcp_servers={}` before the session server's own `-c`, `AGENTS.md` masked | [`Level::Flags`] |
//! | `copilot` | the global `mcp-config.json` and instructions masked                          | [`Level::Masked`] |
//! | `cursor`  | the global `mcp.json` masked                                                  | [`Level::Masked`] |
//! | the rest  | nothing the host can do from outside                                          | [`Level::None`] |
//!
//! A masked file is empty to the agent (bubblewrap) or unreadable (Seatbelt). This module is pure:
//! it names flags, variables and paths, and the host applies them.

use std::path::{Path, PathBuf};

/// How far a strict launch of one kind of agent can be kept to HQ's own tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// The CLI has a switch that loads only the servers a launch names.
    Flags,
    /// The global configuration is masked in the sandbox; the CLI has no such switch.
    Masked,
    /// Nothing is done: the agent loads its global servers and the host cannot stop it.
    None,
}

impl Level {
    /// Whether the owner's own servers are kept out.
    pub fn is_isolated(self) -> bool {
        self != Level::None
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Level::Flags => "flags",
            Level::Masked => "masked",
            Level::None => "none",
        }
    }
}

/// The name an agent kind goes by here (`antigravity` is `agy`).
fn kind(agent: &str) -> &str {
    if agent == "antigravity" { "agy" } else { agent }
}

/// How `agent` is isolated under the strict profile.
pub fn level(agent: &str) -> Level {
    match kind(agent) {
        "claude" | "codex" => Level::Flags,
        "copilot" | "cursor" => Level::Masked,
        _ => Level::None,
    }
}

/// Whether a launch of `agent` takes the isolation flags from the host (so the call that writes
/// them is worth making for a kind that has no session connection).
pub fn has_flags(agent: &str) -> bool {
    !flags(agent).is_empty()
}

/// The arguments that load only the servers the launch names. They go before the session
/// server's own flags: for Codex the empty table must come first, so the server added after it
/// is the one left.
pub fn flags(agent: &str) -> Vec<String> {
    match kind(agent) {
        "claude" => vec!["--strict-mcp-config".into(), "--no-chrome".into()],
        "codex" => vec!["-c".into(), "mcp_servers={}".into()],
        _ => Vec::new(),
    }
}

/// Variables that turn off what a flag does not reach: Claude's connectors tied to the account.
pub fn env(agent: &str) -> Vec<(String, String)> {
    match kind(agent) {
        "claude" => vec![("ENABLE_CLAUDEAI_MCP_SERVERS".into(), "false".into())],
        _ => Vec::new(),
    }
}

/// Files in the operator's home that carry their own MCP servers or personal instructions, to be
/// masked from a strict helper. `claude_dir` is the Claude config directory in use (a launch
/// profile can move it). Nothing the agent needs to sign in or to keep its own state is here:
/// `~/.claude.json`, `~/.codex/config.toml` and `~/.gemini/settings.json` hold both servers and
/// the login or the trust record, so they cannot be masked and a kind that depends on them is
/// [`Level::Flags`] or [`Level::None`].
pub fn masked_files(agent: &str, home: &Path, claude_dir: &Path) -> Vec<PathBuf> {
    match kind(agent) {
        "claude" => vec![claude_dir.join("CLAUDE.md"), claude_dir.join("AGENTS.md")],
        "codex" => vec![
            home.join(".codex/AGENTS.md"),
            home.join(".codex/AGENTS.override.md"),
        ],
        "copilot" => vec![
            home.join(".copilot/mcp-config.json"),
            home.join(".copilot/copilot-instructions.md"),
        ],
        "cursor" => vec![home.join(".cursor/mcp.json")],
        // Instruction files only: their settings files hold the login.
        "agy" => vec![home.join(".gemini/GEMINI.md")],
        _ => Vec::new(),
    }
}

/// What a caller says when it refuses to start a narrowed helper that cannot be isolated.
pub fn refusal(agent: &str) -> String {
    format!(
        "'{agent}' cannot be kept from the owner's own MCP servers and connectors under the strict sandbox, \
         and this launch is narrowed because the chat read outside text. Start the helper with a harness that can \
         (claude-code, codex, copilot or cursor), or have the owner start it from a chat that has not read outside text."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_stated_level() {
        for (agent, want) in [
            ("claude", Level::Flags),
            ("codex", Level::Flags),
            ("copilot", Level::Masked),
            ("cursor", Level::Masked),
            ("agy", Level::None),
            ("antigravity", Level::None),
            ("opencode", Level::None),
            ("pi", Level::None),
            ("hermes", Level::None),
            ("", Level::None),
        ] {
            assert_eq!(level(agent), want, "{agent}");
        }
    }

    #[test]
    fn a_flag_kind_has_flags_and_a_masked_kind_has_files() {
        for agent in ["claude", "codex"] {
            assert!(has_flags(agent), "{agent}");
        }
        let (home, claude) = (Path::new("/h"), Path::new("/h/.claude"));
        for agent in ["copilot", "cursor"] {
            assert!(!has_flags(agent), "{agent}");
            assert!(!masked_files(agent, home, claude).is_empty(), "{agent}");
        }
        assert!(masked_files("opencode", home, claude).is_empty());
    }

    #[test]
    fn claude_loads_only_the_servers_named_and_no_account_connectors() {
        assert_eq!(flags("claude"), ["--strict-mcp-config", "--no-chrome"]);
        assert_eq!(
            env("claude"),
            [(
                "ENABLE_CLAUDEAI_MCP_SERVERS".to_string(),
                "false".to_string()
            )]
        );
    }

    #[test]
    fn codex_empties_its_server_table_before_the_session_server_is_added() {
        assert_eq!(flags("codex"), ["-c", "mcp_servers={}"]);
        // Both are `-c` overrides, applied in order: this one has to come first.
        let all: Vec<String> = flags("codex")
            .into_iter()
            .chain(crate::session_mcp::codex_flags("https://hq.example/mcp"))
            .collect();
        let empty = all.iter().position(|a| a == "mcp_servers={}").unwrap();
        let session = all
            .iter()
            .position(|a| a.starts_with("mcp_servers.hq-session.url="))
            .unwrap();
        assert!(empty < session);
    }

    #[test]
    fn a_file_that_holds_the_login_is_never_masked() {
        let (home, claude) = (Path::new("/h"), Path::new("/h/.claude"));
        let all: Vec<PathBuf> = ["claude", "codex", "copilot", "cursor", "agy"]
            .iter()
            .flat_map(|a| masked_files(a, home, claude))
            .collect();
        for keep in [
            ".claude.json",
            "config.toml",
            "settings.json",
            "auth.json",
            "oauth_creds.json",
            "config.json",
        ] {
            assert!(
                all.iter().all(|p| !p.ends_with(keep)),
                "{keep} must stay readable"
            );
        }
    }

    #[test]
    fn the_masked_claude_files_follow_a_moved_config_directory() {
        let m = masked_files("claude", Path::new("/h"), Path::new("/h/.claude-work"));
        assert!(m.contains(&PathBuf::from("/h/.claude-work/CLAUDE.md")));
    }

    #[test]
    fn the_refusal_names_the_harnesses_that_can_be_isolated() {
        let r = refusal("agy");
        assert!(r.contains("'agy'") && r.contains("claude-code") && r.contains("codex"));
    }
}
