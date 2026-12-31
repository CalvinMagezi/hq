//! RPC request parameter schemas and bounds for the host control socket.

use crate::detect::AgentState;
use crate::host::ReadSource;
use crate::spawn_params::McpParams;
use serde::Deserialize;
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

use super::DEFAULT_WAIT_TIMEOUT_MS;

/// Most paths one `host.realpath` call resolves.
pub(super) const MAX_REALPATHS: usize = 64;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Named {
    pub(super) name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorktreeAddParams {
    /// A folder in the repository; the worktree is of the repository it is in.
    pub(super) repo: String,
    /// Names the worktree's folder.
    pub(super) session: String,
    pub(super) branch: Option<String>,
    pub(super) detached: Option<String>,
    /// Where a new branch starts; the folder's current commit when absent.
    pub(super) from: Option<String>,
    /// Leave out the ignored files `.worktreeinclude` names; an older host refuses the field.
    #[serde(default)]
    pub(super) no_copy: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorktreeRemoveParams {
    pub(super) path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorktreeIntegrateParams {
    /// The team's integration worktree.
    pub(super) path: String,
    /// The member's branch, one of HQ's own (`hq/...`).
    pub(super) from: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorktreeStatusParams {
    pub(super) path: String,
    /// A commit or ref to count commits ahead of and behind.
    pub(super) against: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorktreePublishParams {
    pub(super) path: String,
    pub(super) branch: String,
    pub(super) title: String,
    #[serde(default)]
    pub(super) body: String,
    pub(super) repo_slug: Option<String>,
    /// Run every check and report, push nothing.
    #[serde(default)]
    pub(super) check_only: bool,
    pub(super) max_files: usize,
    pub(super) max_bytes: u64,
    /// A rebased branch HQ pushed before: the commit the remote branch must still be at.
    #[serde(default)]
    pub(super) replace: Option<String>,
    /// The commit the caller approved; the push is refused if the branch is elsewhere.
    #[serde(default)]
    pub(super) expect_head: Option<String>,
    /// The merge base the caller reviewed against; refused if the branch forks elsewhere now.
    #[serde(default)]
    pub(super) expect_merge_base: Option<String>,
    /// Report what a pre-PR review reads.
    #[serde(default)]
    pub(super) review: bool,
    /// Carry GitHub workflow files the owner reads and approves.
    #[serde(default)]
    pub(super) workflows: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PrChecksParams {
    pub(super) repo: String,
    pub(super) number: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TerminalParams {
    pub(super) name: String,
    #[serde(default)]
    pub(super) cwd: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExecParams {
    pub(super) argv: Vec<String>,
    pub(super) cwd: String,
    #[serde(default)]
    pub(super) timeout_secs: Option<u64>,
    /// Set when nobody approved the command itself (see [`crate::exec::Wall`]).
    #[serde(default)]
    pub(super) wall: Option<crate::exec::Wall>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PrMergeParams {
    pub(super) repo: String,
    pub(super) number: u64,
    /// The commit the owner approved. Without it the host only reports readiness.
    pub(super) approved_sha: Option<String>,
    /// A `Co-authored-by` trailer for the squash message; checked again by the host.
    #[serde(default)]
    pub(super) credit: Option<String>,
    /// The owner's card names both branches, so any base and a long-lived head are allowed.
    #[serde(default)]
    pub(super) any_branch: bool,
    /// The base branch on that card; a pull request retargeted since is not merged.
    #[serde(default)]
    pub(super) approved_base: Option<String>,
    /// Rules the owner set aside on the card (`hq_core::merge_check::Waiver` words).
    #[serde(default)]
    pub(super) waive: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AnswerParams {
    pub(super) name: String,
    /// The dialog's number, from `pending_seq`.
    pub(super) seq: u64,
    pub(super) option: Option<u32>,
    #[serde(default)]
    pub(super) decline: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SpawnParams {
    pub(super) name: String,
    pub(super) argv: Vec<String>,
    pub(super) cwd: PathBuf,
    pub(super) agent: Option<String>,
    pub(super) resume_argv: Option<Vec<String>>,
    #[serde(default)]
    pub(super) env: std::collections::BTreeMap<String, String>,
    pub(super) rows: Option<u16>,
    pub(super) cols: Option<u16>,
    pub(super) scrollback_rows: Option<usize>,
    pub(super) sandbox: Option<crate::sandbox::SandboxSpec>,
    pub(super) idle_ttl_secs: Option<u64>,
    /// End it after this long whatever happens (`SpawnSpec::max_life`).
    pub(super) max_life_secs: Option<u64>,
    /// `pty` (the default) or `acp`.
    pub(super) transport: Option<String>,
    /// HQ's MCP address and the session's token, for an ACP agent.
    pub(super) mcp: Option<McpParams>,
    /// The model an ACP agent is switched to once its session is open.
    pub(super) model: Option<String>,
    /// What the starter says about the agent: who started it, for what. Shown with the agent.
    #[serde(default)]
    pub(super) meta: std::collections::BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PollParams {
    pub(super) after: Option<u64>,
    pub(super) timeout_ms: Option<u64>,
}

/// The longest an `agent.wait` may hold a connection, whatever the caller asks.
pub(super) const MAX_WAIT_TIMEOUT_MS: u64 = 10 * 60 * 1000;

pub(super) fn clamp_wait(requested: Option<u64>) -> Duration {
    Duration::from_millis(
        requested
            .unwrap_or(DEFAULT_WAIT_TIMEOUT_MS)
            .min(MAX_WAIT_TIMEOUT_MS),
    )
}

/// How long an `events.poll` waits when the caller names no timeout, and the
/// most it may be asked to wait.
pub(super) const DEFAULT_POLL_MS: u64 = 25_000;
pub(super) const MAX_POLL_MS: u64 = 60_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct McpConfigParams {
    pub(super) name: String,
    pub(super) agent: String,
    pub(super) url: String,
    pub(super) token: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HookFlagsParams {
    pub(super) name: String,
    pub(super) agent: String,
    /// The command policy the agent runs under, enforced by a Claude Code hook.
    #[serde(default)]
    pub(super) policy: Option<Value>,
    /// Whether the agent runs without the owner's own MCP servers: `true` for a strict helper,
    /// `false` to lift it, absent to leave it as it was (a restart).
    #[serde(default)]
    pub(super) isolate: Option<bool>,
}

/// Largest command policy an agent's hook is given.
pub(super) const MAX_POLICY_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetDetectParams {
    pub(super) name: String,
    pub(super) agent: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetResumeParams {
    pub(super) name: String,
    pub(super) argv: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReportParams {
    pub(super) name: Option<String>,
    pub(super) event: String,
    pub(super) notification_type: Option<String>,
    pub(super) session_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CredentialsParams {
    pub(super) name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResumeParams {
    pub(super) name: String,
    #[serde(default)]
    pub(super) env: std::collections::BTreeMap<String, String>,
    /// HQ's MCP address and the session's token, for an ACP agent being brought back.
    #[serde(default)]
    pub(super) mcp: Option<McpParams>,
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(super) enum SourceParam {
    Visible,
    Recent,
    #[default]
    RecentUnwrapped,
    Styled,
}

impl From<SourceParam> for ReadSource {
    fn from(p: SourceParam) -> Self {
        match p {
            SourceParam::Visible => ReadSource::Visible,
            SourceParam::Styled => ReadSource::Styled,
            SourceParam::Recent => ReadSource::Recent,
            SourceParam::RecentUnwrapped => ReadSource::RecentUnwrapped,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadParams {
    pub(super) name: String,
    #[serde(default)]
    pub(super) source: SourceParam,
    pub(super) lines: Option<usize>,
}

/// Lines an `agent.read_since` returns when the caller names no number, and the most it may ask for.
pub(super) const DEFAULT_SINCE_LINES: usize = 200;
pub(super) const MAX_SINCE_LINES: usize = 5_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadSinceParams {
    pub(super) name: String,
    pub(super) cursor: Option<String>,
    pub(super) lines: Option<usize>,
}

/// The longest an `agent.follow` holds for new output. Under the time a caller through the gate
/// gives a call.
pub(super) const MAX_FOLLOW_MS: u64 = 15_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FollowParams {
    pub(super) name: String,
    /// The pane the viewer was following and the place it reached, from the last reply.
    pub(super) stream: Option<u64>,
    pub(super) from: Option<u64>,
    /// The size the viewer draws at; another size is painted afresh.
    pub(super) rows: Option<u16>,
    pub(super) cols: Option<u16>,
    pub(super) wait_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeepParams {
    pub(super) name: String,
    pub(super) max_life_secs: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TextParams {
    pub(super) name: String,
    pub(super) text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeysParams {
    pub(super) name: String,
    pub(super) keys: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResizeParams {
    pub(super) name: String,
    pub(super) rows: u16,
    pub(super) cols: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WaitParams {
    pub(super) name: String,
    pub(super) until: String,
    pub(super) timeout_ms: Option<u64>,
    pub(super) quiet_ms: Option<u64>,
    /// For `until: "state"`: the states to wait for.
    #[serde(default)]
    pub(super) states: Vec<AgentState>,
    /// For `until: "state"`: how long the state must hold.
    pub(super) stable_ms: Option<u64>,
}
