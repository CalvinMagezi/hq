//! How a terminal coding agent is connected to HQ as one launched session.
//!
//! Every launched agent gets its own secret (`hq_db::session_tokens`). HQ looks the secret up to
//! learn which session is calling, so a session can only ever act as itself. What differs is how
//! each CLI takes an MCP server for one run, without writing into the person's own configuration:
//!
//! | kind       | delivery                                                                        |
//! |------------|---------------------------------------------------------------------------------|
//! | `claude`   | `--mcp-config <file>`                                                            |
//! | `copilot`  | `--additional-mcp-config @<file>`                                                |
//! | `codex`    | `-c mcp_servers.hq-session.*` flags, the secret in `HQ_SESSION_TOKEN`            |
//! | `opencode` | `OPENCODE_CONFIG_CONTENT` (inline config, merged over the person's own), the secret in `HQ_SESSION_TOKEN` |
//!
//! `cursor`, `agy` and `pi` have no per-run way to add a server from outside: their config is the
//! person's global file or a file inside the project. They get HQ's tools over ACP instead (a
//! profile with `transport: acp` and `hq_mcp: true`), where the server travels in the session
//! request. This module is pure so callers on any platform can ask which kinds are wired.

/// The name the agent sees for HQ's MCP server. Distinct from a user's own `agent-hq` entry, so
/// both can be configured at once.
pub const SESSION_MCP_SERVER: &str = "hq-session";

/// The variable that carries the session's secret to the agents that read it from their
/// environment.
pub const SESSION_TOKEN_ENV: &str = "HQ_SESSION_TOKEN";

/// The variable that carries HQ's address beside the secret, for `hq lockbox run` in the agent's shell.
pub const SESSION_URL_ENV: &str = "HQ_SESSION_URL";

/// The same for the agents whose secret stays in a file: where that file is.
pub const SESSION_FILE_ENV: &str = "HQ_SESSION_FILE";

/// The address and the secret in such a file.
pub fn endpoint_in(config: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(config).ok()?;
    let server = v.get("mcpServers")?.get(SESSION_MCP_SERVER)?;
    let auth = server.pointer("/headers/Authorization")?.as_str()?;
    Some((
        server.get("url")?.as_str()?.to_string(),
        auth.strip_prefix("Bearer ")?.to_string(),
    ))
}

/// The variable opencode reads an inline config from.
pub const OPENCODE_CONFIG_ENV: &str = "OPENCODE_CONFIG_CONTENT";

/// How one kind of agent takes HQ's MCP server for a single run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMcp {
    /// `--mcp-config <file>`.
    ClaudeFile,
    /// `--additional-mcp-config @<file>`.
    CopilotFile,
    /// `-c` overrides for a `mcp_servers.hq-session` table, the secret read from the environment.
    CodexFlags,
    /// An inline config in the environment.
    OpenCodeEnv,
}

/// How `agent` (a host agent kind) is connected, or `None` when it cannot be from outside.
pub fn session_mcp(agent: &str) -> Option<SessionMcp> {
    match agent {
        "claude" => Some(SessionMcp::ClaudeFile),
        "copilot" => Some(SessionMcp::CopilotFile),
        "codex" => Some(SessionMcp::CodexFlags),
        "opencode" => Some(SessionMcp::OpenCodeEnv),
        _ => None,
    }
}

/// Whether HQ can hand this kind of agent its session connection.
pub fn supports_session_mcp(agent: &str) -> bool {
    session_mcp(agent).is_some()
}

/// A TOML basic string. A JSON string is one: the escapes JSON writes (`\"`, `\\`, `\n`, `\uXXXX`)
/// are all valid TOML escapes.
fn toml_string(value: &str) -> String {
    serde_json::Value::String(value.to_string()).to_string()
}

/// The `-c` overrides that define HQ's server for one Codex run. The secret is not among them: it
/// is named by `bearer_token_env_var`, so it never shows in the process list.
/// `default_tools_approval_mode` stops an unattended run waiting on a prompt for each call; Codex
/// ignores a key it does not know.
pub fn codex_flags(url: &str) -> Vec<String> {
    let table = format!("mcp_servers.{SESSION_MCP_SERVER}");
    [
        format!("{table}.url={}", toml_string(url)),
        format!(
            "{table}.bearer_token_env_var={}",
            toml_string(SESSION_TOKEN_ENV)
        ),
        format!("{table}.default_tools_approval_mode=\"approve\""),
    ]
    .into_iter()
    .flat_map(|override_| ["-c".to_string(), override_])
    .collect()
}

/// The inline opencode config that adds HQ's server. `{env:HQ_SESSION_TOKEN}` is opencode's own
/// substitution, so the secret sits only in the environment. `oauth: false` because the server
/// takes a header, not an OAuth sign-in.
pub fn opencode_config(url: &str) -> String {
    serde_json::json!({ "mcp": { SESSION_MCP_SERVER: {
        "type": "remote",
        "url": url,
        "enabled": true,
        "oauth": false,
        "headers": { "Authorization": format!("Bearer {{env:{SESSION_TOKEN_ENV}}}") },
    } } })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_the_kinds_with_a_per_run_mechanism_are_wired() {
        for kind in ["claude", "copilot", "codex", "opencode"] {
            assert!(supports_session_mcp(kind), "{kind}");
        }
        for kind in [
            "cursor", "agy", "pi", "kimi", "qwen", "hermes", "openclaw", "",
        ] {
            assert!(!supports_session_mcp(kind), "{kind}");
        }
    }

    #[test]
    fn codex_flags_name_the_secret_by_variable_and_never_hold_it() {
        let flags = codex_flags("https://hq.example/mcp");
        assert_eq!(flags.len(), 6);
        assert!(flags.iter().step_by(2).all(|f| f == "-c"));
        assert_eq!(
            flags[1],
            "mcp_servers.hq-session.url=\"https://hq.example/mcp\""
        );
        assert_eq!(
            flags[3],
            "mcp_servers.hq-session.bearer_token_env_var=\"HQ_SESSION_TOKEN\""
        );
        assert!(flags.iter().all(|f| !f.contains("hqs_")));
    }

    #[test]
    fn a_url_with_quotes_or_backslashes_cannot_break_out_of_its_toml_string() {
        let flags = codex_flags("http://h/\"x\\y\n");
        assert_eq!(
            flags[1],
            "mcp_servers.hq-session.url=\"http://h/\\\"x\\\\y\\n\""
        );
    }

    #[test]
    fn the_opencode_config_reads_the_secret_from_the_environment() {
        let cfg: serde_json::Value =
            serde_json::from_str(&opencode_config("https://hq.example/mcp")).unwrap();
        let server = &cfg["mcp"]["hq-session"];
        assert_eq!(server["type"], "remote");
        assert_eq!(server["url"], "https://hq.example/mcp");
        assert_eq!(server["oauth"], false);
        assert_eq!(
            server["headers"]["Authorization"],
            "Bearer {env:HQ_SESSION_TOKEN}"
        );
    }
}
