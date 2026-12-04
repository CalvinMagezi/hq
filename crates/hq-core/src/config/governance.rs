use serde::{Deserialize, Serialize};

use super::default_true;

/// Governance configuration: agent self-review, skill-write approval, and
/// the bash tool's execution boundary.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GovernanceConfig {
    /// Run the post-session background review hook to propose memories/skills (one model call
    /// per review). Unset means on, except on a phone with its data saver on; see
    /// `HqConfig::reviews_skills_in_background`.
    #[serde(default)]
    pub background_review: Option<bool>,
    /// Require human approval before skill writes take effect.
    /// When true, skill_manage writes staged to `<skills_dir>/_proposed/`.
    #[serde(default)]
    pub skills_write_approval: bool,
    /// Environment and sandbox policy for the agent's `bash` tool.
    #[serde(default)]
    pub bash: BashConfig,
    /// Deprecated and ignored. The chat has one mode; see `docs/security/TOOL_PROVENANCE.md`.
    /// The key still parses so an existing config.yaml keeps loading; `HqConfig::load` logs
    /// once when it is set. Remove it after one release.
    #[serde(default)]
    pub orchestrator_role: bool,
    /// In a chat the owner drives (web chat, Telegram, Discord) in the default permission mode,
    /// wait for the owner's approval in their inbox before a call that changes things outside
    /// the vault and tasks (`hq_agent::governance::needs_owner`). Unset means on.
    #[serde(default)]
    pub ask_owner: Option<bool>,
    /// Which remote MCP tools wait for the owner: `writes` (default) lets a tool its server
    /// marks `readOnlyHint: true` run, `all` asks for every one. Env:
    /// `HQ_GOVERNANCE__REMOTE_MCP_ASK`.
    #[serde(default)]
    pub remote_mcp_ask: RemoteMcpAsk,
}

/// Which calls to a remote MCP server ask the owner first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteMcpAsk {
    /// A tool the server marks read-only runs; any other tool, or one with no usable mark, asks.
    #[default]
    Writes,
    /// Every remote tool asks, as before the read-only mark was honoured.
    All,
}

impl GovernanceConfig {
    /// Whether owner chats ask before such calls; see `ask_owner`.
    pub fn asks_owner(&self) -> bool {
        self.ask_owner.unwrap_or(true)
    }
}

/// How the `bash` tool isolates the commands it runs.
///
/// ```yaml
/// governance:
///   bash:
///     env_passthrough: [GH_TOKEN, GITHUB_TOKEN]
///     sandbox: required   # the default; best_effort or off must be chosen explicitly
///     network: true
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BashConfig {
    /// Secret env vars the operator deliberately hands to bash children, on
    /// top of the fixed non-secret allowlist. Empty by default, so a fresh
    /// install gives bash no credentials at all.
    #[serde(default)]
    pub env_passthrough: Vec<String>,
    /// Whether commands run inside bubblewrap (Linux) or sandbox-exec (macOS).
    #[serde(default)]
    pub sandbox: BashSandboxMode,
    /// Let sandboxed commands reach the network. Only enforced while a
    /// sandbox is active; `false` adds `--unshare-net` / a seatbelt deny.
    #[serde(default = "default_true")]
    pub network: bool,
}

impl Default for BashConfig {
    fn default() -> Self {
        Self {
            env_passthrough: Vec::new(),
            sandbox: BashSandboxMode::default(),
            network: true,
        }
    }
}

/// Sandbox strictness for the `bash` tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BashSandboxMode {
    /// Never wrap; env allowlist and policy checks only. Explicit opt-out.
    Off,
    /// Wrap when the sandbox tool works here, otherwise run unwrapped. Explicit
    /// opt-in to running model-written shell commands without isolation.
    BestEffort,
    /// Wrap every command; refuse to run any when the sandbox tool is missing
    /// or broken. The default, so a host without bubblewrap or sandbox-exec
    /// gets no model-generated bash until the operator decides otherwise.
    #[default]
    Required,
}

#[cfg(test)]
mod orchestrator_flag_tests {
    use super::GovernanceConfig;

    #[test]
    fn a_leftover_orchestrator_role_key_still_parses() {
        let on: GovernanceConfig = serde_yaml::from_str("orchestrator_role: true\n").unwrap();
        assert!(on.orchestrator_role);
        let parsed: GovernanceConfig = serde_yaml::from_str("background_review: true\n").unwrap();
        assert!(!parsed.orchestrator_role);
    }
}

#[cfg(test)]
mod remote_mcp_ask_tests {
    use super::{GovernanceConfig, RemoteMcpAsk};

    #[test]
    fn remote_mcp_ask_defaults_to_writes() {
        assert_eq!(
            GovernanceConfig::default().remote_mcp_ask,
            RemoteMcpAsk::Writes
        );
        let parsed: GovernanceConfig = serde_yaml::from_str("background_review: true\n").unwrap();
        assert_eq!(parsed.remote_mcp_ask, RemoteMcpAsk::Writes);
    }

    #[test]
    fn remote_mcp_ask_reads_both_values() {
        let all: GovernanceConfig = serde_yaml::from_str("remote_mcp_ask: all\n").unwrap();
        assert_eq!(all.remote_mcp_ask, RemoteMcpAsk::All);
        let writes: GovernanceConfig = serde_yaml::from_str("remote_mcp_ask: writes\n").unwrap();
        assert_eq!(writes.remote_mcp_ask, RemoteMcpAsk::Writes);
        assert!(serde_yaml::from_str::<GovernanceConfig>("remote_mcp_ask: some\n").is_err());
    }
}
