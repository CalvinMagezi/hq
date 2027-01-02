//! HQ's coding-agent runtime: the built-in host (`hq host`).
//!
//! The host owns the terminals, recognises which agent is running in a pane, and
//! reports its lifecycle (`idle`, `working`, `blocked`, `done`). HQ drives it
//! over its control socket. A host is either this machine or a remote machine
//! reached over ssh through `hq host gate`, so the same calls work on the VPS
//! and on a laptop that is only sometimes online.
//!
//! Every call is blocking and bounded by a deadline. `AgentHostError::Unreachable`
//! means "could not ask"; callers must not read it as "the agent is gone".

// Off Unix the host backend is not built, which leaves its helpers unused.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

mod backend;
pub mod bridge_hosts;
pub mod busy;
pub mod google_client;
mod hub_term;
#[cfg(unix)]
mod native;
#[cfg(unix)]
pub mod pairing;
#[cfg(all(test, unix))]
pub(crate) mod test_computer;
// Builds on the SSH transport, which is Unix-only.
pub(crate) mod sandbox;
#[cfg(all(unix, any(test, feature = "test-support")))]
pub mod scripted;
pub mod tools;
#[cfg(unix)]
mod transport;

use anyhow::Context;
use hq_core::config::{AgentHostConfig, HqConfig, LOCAL_HOST, NATIVE_HOST, is_own_host};
#[cfg(unix)]
use hq_core::config::{
    HostTransport, MAX_LAUNCH_BOUND_SECS, MIN_LAUNCH_BOUND_SECS, RemoteHostConfig, native_host_dir,
};
use hq_core::quota::LaneQuota;
use serde::Serialize;
#[cfg(unix)]
use std::sync::Arc;
use std::time::Duration;

pub use backend::{
    AwaitingAgent, AwakeAnswer, ClaudeQuotaProfile, CodexQuotaProfile, CommandRun, EgressDecision,
    Host, HostBackend, HostEvent, HostEvents, HostLoad, HostPicture, QuotaAsk, QuotaProfile,
    RealPaths, UpdateOp,
};

#[cfg(unix)]
pub use native::{NATIVE_GATE_COMMAND, NativeBackend};

#[derive(Debug, thiserror::Error)]
pub enum AgentHostError {
    #[error("host '{host}' unreachable: {detail}")]
    Unreachable { host: String, detail: String },
    #[error("host {code}: {message}")]
    Api { code: String, message: String },
}

/// `AgentHostError::Api` code when the way to a computer is not fit for a login; its message is
/// written for the owner.
pub const OLD_LINK_CODE: &str = "old_link";

/// A computer with no sandbox program refuses a normal start. Say what works instead, so the
/// caller does not try the same thing again.
pub(crate) fn no_sandbox_hint(error: AgentHostError) -> AgentHostError {
    match error {
        AgentHostError::Api { code, message }
            if code == "sandbox_unavailable" && message.contains("no sandbox program") =>
        {
            AgentHostError::Api {
                code,
                message: format!(
                    "{message}. A helper can only run there with sandbox \"none\". If the owner trusts this computer (agent_host.unsandboxed.trusted_hosts), start it again with sandbox \"none\", sandbox_reason, the computer and a named harness. Otherwise only the owner's own HQ chat can ask them to approve it."
                ),
            }
        }
        other => other,
    }
}
/// `AgentHostError::Api` code for a key name that failed `validate_keys`.
pub const INVALID_KEYS_CODE: &str = "invalid_keys";

/// Longest logical key name the host accepts (`ctrl+shift+pagedown` is 19).
const MAX_KEY_LEN: usize = 32;

/// Logical key names only (`enter`, `ctrl+c`, `f5`): the first character is
/// alphanumeric so a key can never be read as a host flag.
pub fn validate_keys(keys: &[String]) -> Result<(), String> {
    for key in keys {
        let mut chars = key.chars();
        let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
        let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '_' | '-'));
        if !first_ok || !rest_ok || key.len() > MAX_KEY_LEN {
            return Err(format!(
                "invalid key {key:?}: use logical names such as enter, esc, down or ctrl+c (letters, digits, '+', '_', '-'; at most {MAX_KEY_LEN} characters)"
            ));
        }
    }
    Ok(())
}

impl AgentHostError {
    pub fn code(&self) -> Option<&str> {
        match self {
            AgentHostError::Api { code, .. } => Some(code),
            AgentHostError::Unreachable { .. } => None,
        }
    }

    pub fn is_unreachable(&self) -> bool {
        matches!(self, AgentHostError::Unreachable { .. })
    }

    /// The request field the host does not know, when it refused the call for that: a host built
    /// before HQ added the field rejects the whole request with serde's bare "unknown field `x`".
    /// That says the host is older than HQ, which is the owner's to fix by updating it; it says
    /// nothing about the work being asked for.
    pub fn unknown_field(&self) -> Option<&str> {
        let AgentHostError::Api { code, message } = self else {
            return None;
        };
        if code != "invalid_params" {
            return None;
        }
        let rest = message.split("unknown field `").nth(1)?;
        let field = rest.split('`').next()?;
        (!field.is_empty() && field.len() <= 40).then_some(field)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    Idle,
    Working,
    Blocked,
    Done,
    Unknown,
}

impl AgentStatus {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "idle" => Self::Idle,
            "working" => Self::Working,
            "blocked" => Self::Blocked,
            "done" => Self::Done,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Unknown => "unknown",
        }
    }
}

/// One coding agent as the host reports it. Agents a person started by hand have
/// no `name`; those HQ launches always do.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentInfo {
    pub name: Option<String>,
    pub kind: String,
    pub status: AgentStatus,
    pub pane_id: String,
    pub workspace_id: String,
    pub cwd: String,
    pub title: Option<String>,
    /// Bumps on every lifecycle change; lets a caller notify once per change.
    pub state_change_seq: u64,
    /// True while the host is still waiting for the agent to reach its prompt.
    pub launch_pending: bool,
    /// The agent's own id for its conversation, when the host knows it (the
    /// built-in host learns it from the agent's hooks). The host never does.
    pub agent_session_id: Option<String>,
    /// The process has ended but the host still lists the pane (its screen can
    /// still be read). HQ treats such an agent as gone.
    pub exited: bool,
    /// How the process ended, when `exited` and the host says. Zero is a run
    /// that finished; anything else is a crash or a refusal.
    pub exit_code: Option<u32>,
    /// The rule that decided the status (`hook:<event>` when the agent's own hook did).
    pub rule: Option<String>,
    /// The dialog a blocked agent waits at, shortened; `HostBackend::pending` reads it whole.
    pub pending: Option<Box<PendingDialog>>,
    /// The number an answer to `pending` must name; a new dialog gets a new one.
    pub pending_seq: Option<u64>,
    /// What an agent driven over ACP said about its work; None for a terminal agent.
    pub acp: Option<AcpFacts>,
}

/// What an ACP agent reported about its current or last turn: its own account, not verified.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct AcpFacts {
    /// Files its edit tools reported, absolute, leaving out edits it reported as failed.
    #[serde(default)]
    pub touched: Vec<String>,
    #[serde(default)]
    pub stop_reason: Option<String>,
    /// Tokens the last finished turn used, as the agent counted them.
    #[serde(default)]
    pub turn_tokens: Option<u64>,
    #[serde(default)]
    pub context_used: Option<u64>,
    #[serde(default)]
    pub context_size: Option<u64>,
    /// What the agent said in its last finished turn (the end of it when long): its words.
    #[serde(default)]
    pub result: Option<String>,
    /// Why the last turn failed, when it did: `auth`, `billing` or `other`.
    #[serde(default)]
    pub failure: Option<String>,
    /// What the last turn changed in its folder, read from git by the host and not reported by
    /// the agent. None for an agent outside a repository, and while a turn runs.
    #[serde(default)]
    pub changes: Option<hq_host::TurnChanges>,
    /// How far the agent says it is through the plan it announced this turn: its own word, not
    /// checked against anything. None when it sent no plan.
    #[serde(default)]
    pub plan: Option<hq_host::PlanProgress>,
}

/// A dialog an agent waits at, as the host read it off the screen.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct PendingDialog {
    /// `command`, `edit`, `path`, `question`, `trust` or `other`.
    pub kind: String,
    pub question: Option<String>,
    /// The command, file or path the dialog is about.
    pub command: Option<String>,
    pub options: Vec<PendingOption>,
    /// Something was cut: the whole dialog was too long, or (in a listing) a field was shortened.
    #[serde(default)]
    pub truncated: bool,
    /// The command (or path) itself may be incomplete, as against a long dialog whose command is
    /// whole (a big diff or heredoc body cut from `text`). `None` from a host that does not say:
    /// `truncated` then stands for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_cut: Option<bool>,
    /// Every line of the dialog; only in a full read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Working directory detected from the command being approved, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

impl PendingDialog {
    /// Whether it asks to run a tool of an MCP server the helper's program was not told to trust
    /// (Codex: `Allow the <server> MCP server to run tool "<name>"?`). HQ cannot tell what such a
    /// tool does, so only the owner says yes.
    pub fn asks_to_run_a_tool(&self) -> bool {
        self.kind == "question"
            && self.question.as_deref().is_some_and(|q| {
                let q = q.trim_start().to_lowercase();
                q.starts_with("allow ") && q.contains(" to run tool")
            })
    }

    /// Whether the command or path the dialog shows may be missing a part.
    pub fn command_is_cut(&self) -> bool {
        self.command_cut.unwrap_or(self.truncated)
    }

    /// The verb of what answering yes would lose, from the command it shows (N17).
    pub fn losing_verb(&self) -> Option<&'static str> {
        hq_core::losing::dialog_verb(&self.kind, self.command.as_deref())
    }

    /// A yes here may lose something: it names a losing command, or it is a command dialog HQ
    /// cannot read whole (cut short, hidden code, inline scripts).
    pub fn may_lose(&self) -> bool {
        self.losing_verb().is_some()
            || (self.kind == "command" && self.truncated)
            || hq_core::losing::dialog_unreadable(&self.kind, self.command.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct PendingOption {
    pub id: u32,
    pub label: String,
    /// Picking it lets the agent do more from now on without asking ("don't ask again").
    #[serde(default)]
    pub remember: bool,
    /// Picking it opens a text field instead of answering.
    #[serde(default)]
    pub typed: bool,
    /// The cursor is on it.
    #[serde(default)]
    pub selected: bool,
}

impl PendingDialog {
    pub fn option(&self, id: u32) -> Option<&PendingOption> {
        self.options.iter().find(|o| o.id == id)
    }
}

/// What answering a dialog did.
#[derive(Debug, Clone)]
pub struct AnswerOutcome {
    /// The dialog went away, or another took its place.
    pub registered: bool,
    /// The agent after the answer, when the host said.
    pub agent: Option<AgentInfo>,
}

/// Output read from a cursor: what scrolled off the screen since it, and the screen now.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LogsSince {
    /// Lines that scrolled off since the cursor, oldest first.
    pub lines: Vec<String>,
    /// New lines left out because there were more than asked for (the oldest).
    pub skipped: usize,
    pub screen: Vec<String>,
    /// The cursor for the next read.
    pub next: String,
    /// The cursor could not be placed: `lines` are the newest lines, not the new ones.
    pub reset: bool,
}

/// What a worktree is checked out at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeBase {
    /// A writer's branch: checked out if it exists, else made at `from` (default: the folder's
    /// current commit).
    Branch { name: String, from: Option<String> },
    /// A commit (or a ref naming one) a reviewer checks out detached.
    Detached(String),
}

/// A worktree the host made or found again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct WorktreeInfo {
    pub path: String,
    /// The repository's main folder.
    pub repo: String,
    pub branch: Option<String>,
    pub head: String,
    /// False when it already existed (a retry or a resume).
    #[serde(default)]
    pub created: bool,
    /// Gitignored paths copied in from the main folder (`.worktreeinclude`).
    #[serde(default)]
    pub copied: Vec<String>,
    /// Paths `.worktreeinclude` named that could not be copied.
    #[serde(default)]
    pub not_copied: Vec<String>,
}

/// Where a worktree stands: uncommitted changes and distance from a ref.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct WorktreeStatus {
    pub branch: Option<String>,
    pub head: String,
    pub changed: usize,
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
}

/// What folding a member's branch into a team's integration branch did (`worktree.integrate`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum IntegrateOutcome {
    /// The member's work is on the integration branch, in `commit`.
    Merged {
        commit: String,
        files: usize,
        commits: u32,
    },
    /// Nothing on the member's branch was missing from the integration branch.
    Already,
    /// The two changed the same lines; nothing moved.
    Conflict { files: Vec<String> },
}

/// A publish asked of the host: the helper's committed branch pushed and its pull request opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PublishAsk {
    pub path: String,
    pub branch: String,
    pub title: String,
    pub body: String,
    /// The repository the worktree's `origin` must be. `None` only with `check_only`.
    pub repo_slug: Option<String>,
    /// Run every check and report the repository, pushing nothing.
    pub check_only: bool,
    pub max_files: u32,
    pub max_bytes: u64,
    /// Replace a branch HQ pushed before with its rebased self: the commit the remote branch must
    /// still be at. Set only by HQ's pipeline, for an `hq/*` branch; a host with no support
    /// refuses the request, which is the safe way to fail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replace: Option<String>,
    /// The commit a pre-PR review approved: the host refuses to push any other. An older host
    /// does not know the field and refuses the request, which is the safe way to fail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expect_head: Option<String>,
    /// The merge base the review read the change against; the host refuses a push whose branch
    /// forks from the base anywhere else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expect_merge_base: Option<String>,
    /// Report what a pre-PR review reads (head, merge base, size, paths, the patch). Off unless
    /// the review gate is on, so a publish with the gate off asks the host for exactly what it
    /// always did.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub review: bool,
    /// Carry GitHub workflow files, for the owner to read and approve. Sent only for a branch
    /// that changes one, so an older host is never asked about it otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub workflows: bool,
}

/// What the host's checks found, and the pull request once it is open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct PublishOutcome {
    pub repo: String,
    pub branch: String,
    pub base: String,
    pub files: usize,
    pub bytes: u64,
    pub commits: u32,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub existing: bool,
    /// What the review gate reads; an older host sends none of it.
    #[serde(default)]
    pub head: String,
    #[serde(default)]
    pub merge_base: String,
    #[serde(default)]
    pub lines: u32,
    #[serde(default)]
    pub docs_or_comments_only: bool,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub diff: Option<String>,
    /// The workflow files the branch changes, with their patches.
    #[serde(default)]
    pub workflows: Vec<WorkflowChange>,
}

/// One changed workflow file and its whole patch.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, Serialize)]
pub struct WorkflowChange {
    pub path: String,
    pub diff: String,
}

/// A pull request whose check status the host reads with its own `gh` login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrChecksAsk {
    pub repo: String,
    pub number: u64,
}

pub use hq_core::merge_check::PrChecks;

/// A pull request the host reads, or merges when `approved_sha` is set and still the head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MergeAsk {
    pub repo: String,
    pub number: u64,
    /// The commit the owner approved. `None` only reads the pull request and merges nothing.
    pub approved_sha: Option<String>,
    /// A `Co-authored-by` trailer the owner configured, for the host to put last in the squash
    /// message. Only on the call that merges, and only for a repository the owner listed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit: Option<String>,
    /// The owner is shown both branches on a card, so the host allows any base branch and a
    /// long-lived head. Left off the wire when false, so a host that predates it still answers
    /// every other merge.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub any_branch: bool,
    /// With `any_branch`, the base branch the owner saw: a pull request retargeted since is
    /// not merged (a retarget adds no commit, so the commit alone would not catch it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_base: Option<String>,
    /// Rules the owner set aside on the card (`hq_core::merge_check::Waiver` words). Left off
    /// the wire when empty, so a host that predates it still answers every other merge.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub waive: Vec<String>,
}

/// What the host found on the pull request, and whether it merged it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct MergeOutcome {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub head_sha: String,
    pub base: String,
    /// The repository's default branch, as the host read it. Empty from a host that predates it.
    #[serde(default)]
    pub default_branch: String,
    pub head_ref: String,
    pub checks: Vec<String>,
    pub merged: bool,
    /// The files the pull request changes, as a check-only read lists them. `None` from an older
    /// host, or when the list was too long or could not be read: the rule then treats it as
    /// unknown (`hq_core::merge_on_green`).
    #[serde(default)]
    pub files: Option<Vec<String>>,
    /// Rules the host set aside because the call said the owner accepted them. Empty from a host
    /// that predates it, and when nothing was broken.
    #[serde(default)]
    pub exceptions: Vec<hq_core::merge_check::Waived>,
}

/// Which wall the host puts around a command that nobody approved word for word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExecWall {
    /// HQ and the owner's logins are out of reach.
    Closed,
    /// Only HQ is: the command is no use without a login.
    Logins,
    /// It can only look: no writes, no network, no login. Where a host cannot make that wall the
    /// command does not run (`host_run::everyday`).
    Sealed,
    /// The same, but it may change in its own folder what a restore point holds.
    Project,
}

/// One command for a host to run (`host_run`): with the computer's own logins when the owner
/// approved it, behind `wall` when nobody was asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExecAsk {
    pub argv: Vec<String>,
    pub cwd: String,
    pub timeout_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wall: Option<ExecWall>,
}

/// One secret variable to deliver over encrypted host RPC. `Debug` never prints the raw value.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct SecretDeliverVar {
    pub name: String,
    pub value: String,
}

impl std::fmt::Debug for SecretDeliverVar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretDeliverVar")
            .field("name", &self.name)
            .field("value", &"[REDACTED]")
            .finish()
    }
}

/// Zero-knowledge secret delivery payload sent over encrypted host RPC (`secret.deliver`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretDeliverAsk {
    pub target_kind: String,
    pub cwd: String,
    pub env_file: String,
    pub vars: Vec<SecretDeliverVar>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_name: Option<String>,
}

/// Metadata-only outcome returned by `secret.deliver`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct SecretDeliverOutcome {
    pub vars_delivered: Vec<String>,
    pub target_summary: String,
}

/// One self-made tool for a host to run in its sandbox (`my_tool`). The host recomputes `digest`
/// from the files and refuses a mismatch, so what runs is what the owner approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolRunAsk {
    pub name: String,
    pub digest: String,
    pub interpreter: String,
    pub entry: String,
    pub files: Vec<hq_core::tool_bundle::SourceFile>,
    pub input: String,
    /// Folders on the host the tool may read and write. Each is checked again on the host.
    pub read: Vec<String>,
    pub write: Vec<String>,
    pub timeout_secs: Option<u64>,
}

/// What running it did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ExecOutcome {
    pub program: String,
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub signal: Option<i32>,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub duration_ms: u64,
}

/// The commit an agent's folder is at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct GitHead {
    pub sha: String,
    pub subject: String,
    pub branch: Option<String>,
}

/// What removing a worktree did.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct WorktreeRemoved {
    pub removed: bool,
    /// It has changes nobody committed, so it was kept.
    pub dirty: bool,
    /// It was kept because of these: finished files git ignores (empty from an older host, which
    /// does not look).
    #[serde(default)]
    pub ignored: Vec<String>,
}

/// A host reply that did not have the shape its method promises.
pub(crate) fn bad_reply(method: &str, e: impl std::fmt::Display) -> AgentHostError {
    AgentHostError::Api {
        code: "bad_reply".into(),
        message: format!("the host's {method} reply could not be read: {e}"),
    }
}

/// The readings in a `host.quota` reply. A reading this build cannot read (a newer host) is
/// skipped rather than failing the others.
pub(crate) fn parse_quotas(reply: &serde_json::Value) -> Result<Vec<LaneQuota>, AgentHostError> {
    let list = reply
        .get("quotas")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| bad_reply("host.quota", "no `quotas` list"))?;
    Ok(list
        .iter()
        .filter_map(|q| serde_json::from_value(q.clone()).ok())
        .collect())
}

/// A dialog read whole, with what an answer needs.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingRead {
    /// The number an answer must name.
    pub seq: u64,
    /// The rule that recognised the dialog.
    pub rule: Option<String>,
    pub dialog: PendingDialog,
}

/// A host's `agent.pending` reply; `None` when the agent waits at no dialog.
pub(crate) fn parse_pending(v: &serde_json::Value) -> Option<PendingRead> {
    Some(PendingRead {
        seq: v.get("pending_seq")?.as_u64()?,
        rule: v.get("rule").and_then(|r| r.as_str()).map(str::to_string),
        dialog: serde_json::from_value(v.get("pending")?.clone()).ok()?,
    })
}

impl AgentInfo {
    /// False while the host is still waiting for a launch and cannot classify the
    /// agent: a missing binary leaves a pane in exactly this state forever. An
    /// `unknown` status without `launch_pending` is an agent the host just does
    /// not classify, which is running.
    pub fn is_started(&self) -> bool {
        !(self.launch_pending && self.status == AgentStatus::Unknown)
    }
}

/// How far an owner-approved start lifts a helper's sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lift {
    /// The open profile with the saved logins visible (`sandbox: "off"`). HQ's own tokens,
    /// `~/.hq`, the vault database and the config stay walled off.
    Wide,
    /// No sandbox at all (`sandbox: "none"`): HQ's own files are readable too.
    Full,
}

#[derive(Debug, Clone)]
pub struct LaunchRequest {
    /// host agent name: `[a-z][a-z0-9_-]{0,31}`, unique among live agents.
    pub name: String,
    /// host agent kind (`claude`, `codex`, `cursor`, ...).
    pub kind: String,
    pub cwd: String,
    pub label: String,
    pub env: Vec<(String, String)>,
    /// Native arguments for the agent CLI.
    pub args: Vec<String>,
    /// Wrapper typed into the pane's shell in place of `agent start`,
    /// for a launcher the host does not know by name. It must end up running a CLI
    /// The host recognizes as `kind`.
    pub command: Option<String>,
    /// Arguments that bring this agent back after the host itself restarts.
    /// Only the built-in host uses them; None means a restart leaves it gone.
    pub resume_args: Option<Vec<String>>,
    /// How the agent connects back to HQ as this session. Only the built-in host
    /// delivers it, as a private config file next to the agent.
    pub mcp: Option<McpAccess>,
    pub start_timeout: Duration,
    /// The command policy the agent starts under (`hq_core::command_policy::Policy` as JSON).
    /// The built-in host turns it into a Claude Code hook that refuses what it denies.
    pub policy: Option<serde_json::Value>,
    /// The program and arguments of the agent's ACP server, when it runs over the Agent Client
    /// Protocol instead of in a terminal. Then `args`, `command`, `resume_args`, `mcp` and
    /// `policy` do not apply.
    pub acp_argv: Option<Vec<String>>,
    /// The model an ACP agent is switched to once its session is open.
    pub acp_model: Option<String>,
    /// Run under the strict sandbox whatever the host's default profile is. Set for a session
    /// started after the chat read outside text.
    pub strict: bool,
    /// Run with the sandbox the owner approved for this one session, whatever the default or
    /// `strict` says. Set only from an unexpired approval recorded on the session
    /// (`harness_session::unsandboxed`).
    pub unsandboxed: Option<Lift>,
    /// What this session's active sandbox grants add to the plan (`hq_db::sandbox_grants`),
    /// read again at every launch so a resumed session keeps them.
    pub grants: hq_core::grants::SandboxDelta,
    /// Who started the session and for what (`spawned_by_kind`, `spawned_by`, `purpose`), listed with the
    /// agent on a host that knows the field. Shown to the owner, never acted on.
    pub meta: Vec<(String, String)>,
}

/// The HQ endpoint and the session's own token.
#[derive(Clone)]
pub struct McpAccess {
    pub url: String,
    pub token: String,
}

impl std::fmt::Debug for McpAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpAccess")
            .field("url", &self.url)
            .field("token", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct Launched {
    pub workspace_id: String,
    pub pane_id: String,
    pub agent: Option<AgentInfo>,
    /// False when the agent is up but blocked on a dialog before its prompt.
    pub ready: bool,
}

#[derive(Debug, Clone)]
pub enum PromptOutcome {
    /// Sent; the caller did not ask to wait.
    Submitted,
    /// The host saw no activity, so Enter was pressed once more. Read the screen
    /// to confirm the turn began.
    Resubmitted,
    /// Waited until the agent settled (`idle`, `done` or `blocked`).
    Settled(Box<AgentInfo>),
    /// The host saw no `working`/`blocked` activity after submission. The prompt
    /// is very likely delivered (a fast agent can finish between polls), so
    /// read the screen before resending.
    Stalled(String),
    TimedOut(String),
}

/// The host calls block on a subprocess or ssh, so async callers hand them to the
/// blocking pool instead of stalling a runtime thread.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> anyhow::Result<T> {
    Ok(tokio::task::spawn_blocking(f).await?)
}

/// The host a caller named, or the configured default.
pub fn host(name: Option<&str>) -> anyhow::Result<Host> {
    let cfg = HqConfig::load_cached()
        .context("loading config for hosts")?
        .agent_host;
    let name = name.unwrap_or(&cfg.default_host).to_string();
    build_with(&cfg, &bridge_hosts::load(), &name)
}

/// A host by name, among the configured ones and those bridge setup made; configured ones win.
fn build_with(
    cfg: &AgentHostConfig,
    setup: &[bridge_hosts::SetupHost],
    name: &str,
) -> anyhow::Result<Host> {
    // `mac:desk` is the desktop app's terminals on `mac`: set up the same way, by the base name.
    let base = name.strip_suffix(DESK_SUFFIX).unwrap_or(name);
    build(&bridge_hosts::for_host(cfg, setup, base), name)
}

#[cfg(not(unix))]
fn build(_cfg: &AgentHostConfig, name: &str) -> anyhow::Result<Host> {
    anyhow::bail!(
        "coding-agent host '{name}' is not available on this platform: the host runs on Linux, \
         macOS and WSL2. HQ Lite on Windows has no coding agents; use Full HQ in WSL2."
    )
}

/// Added to a host's name for the desktop app's own terminals on that computer: `mac:desk`. It is
/// the same computer reached the same way; only what it shows differs (`NativeBackend::into_desk`).
pub const DESK_SUFFIX: &str = ":desk";

#[cfg(unix)]
fn build(cfg: &AgentHostConfig, name: &str) -> anyhow::Result<Host> {
    if let Some(base) = name.strip_suffix(DESK_SUFFIX) {
        return Ok(Arc::new(desk_backend(cfg, base)?));
    }
    // `local` was the host on this machine; it now names the built-in one.
    if is_own_host(name) {
        let launch = cfg
            .launch_bound_secs
            .clamp(MIN_LAUNCH_BOUND_SECS, MAX_LAUNCH_BOUND_SECS);
        let host = NativeBackend::new(native_host_dir())
            .with_launch_bound(Duration::from_secs(launch))
            .with_command_timeout(Duration::from_secs(cfg.command_timeout_secs))
            .with_sandbox(sandbox::plan(cfg))
            .with_strict_paths(cfg.sandbox.strict_paths.clone(), sandbox::strict_plan(cfg))
            .with_lift_plans(sandbox::unsandboxed_plan(cfg), sandbox::full_plan())
            .with_idle_ttl(sandbox::idle_ttl_secs(cfg));
        return Ok(Arc::new(host));
    }
    let remote = cfg.hosts.get(name).with_context(|| {
        let known: Vec<&str> = cfg.hosts.keys().map(String::as_str).collect();
        format!(
            "unknown host '{name}' (known: {NATIVE_HOST}, {})",
            known.join(", ")
        )
    })?;
    Ok(Arc::new(remote_native(cfg, name, remote)?))
}

/// The desktop app's own terminals on the computer `base` names. A different view of the same
/// computer and the same link, so one gate, one key and one lockdown cover both.
#[cfg(unix)]
fn desk_backend(cfg: &AgentHostConfig, base: &str) -> anyhow::Result<NativeBackend> {
    let desk = format!("{base}{DESK_SUFFIX}");
    if is_own_host(base) {
        return Ok(NativeBackend::new(native_host_dir())
            .with_command_timeout(Duration::from_secs(cfg.command_timeout_secs))
            .into_desk(&desk));
    }
    let remote = cfg
        .hosts
        .get(base)
        .with_context(|| format!("unknown host '{base}' for {desk}"))?;
    Ok(remote_native(cfg, base, remote)?.into_desk(&desk))
}

/// A built-in host on another machine, through ssh or the signed TCP gate. Its ssh gate command
/// defaults to `hq host gate` unless the config names one.
#[cfg(unix)]
fn remote_native(
    cfg: &AgentHostConfig,
    name: &str,
    remote: &RemoteHostConfig,
) -> anyhow::Result<NativeBackend> {
    let backend = match remote.transport {
        HostTransport::Ssh => ssh_backend(cfg, name, remote)?,
        HostTransport::Tcp => tcp_backend(name, remote)?,
    };
    Ok(backend
        .with_launch_bound(Duration::from_secs(
            cfg.launch_bound_secs
                .clamp(MIN_LAUNCH_BOUND_SECS, MAX_LAUNCH_BOUND_SECS),
        ))
        .with_command_timeout(Duration::from_secs(cfg.command_timeout_secs))
        .with_sandbox(sandbox::plan(cfg))
        .with_strict_paths(cfg.sandbox.strict_paths.clone(), sandbox::strict_plan(cfg))
        .with_lift_plans(sandbox::unsandboxed_plan(cfg), sandbox::full_plan())
        .with_idle_ttl(sandbox::idle_ttl_secs(cfg)))
}

#[cfg(unix)]
fn ssh_backend(
    cfg: &AgentHostConfig,
    name: &str,
    remote: &RemoteHostConfig,
) -> anyhow::Result<NativeBackend> {
    anyhow::ensure!(
        !remote.ssh.trim().is_empty(),
        "host '{name}' uses the ssh transport and needs `ssh: user@address`"
    );
    let mux_dir = cfg
        .ssh_multiplex
        .then(|| transport::prepare_mux_dir(&HqConfig::hq_dir().join("run").join("ssh")))
        .flatten();
    Ok(NativeBackend::remote(
        name,
        &remote.ssh,
        remote.port,
        remote.identity_file.clone(),
        remote.gate_command.as_str(),
        mux_dir,
    ))
}

#[cfg(unix)]
fn tcp_backend(name: &str, remote: &RemoteHostConfig) -> anyhow::Result<NativeBackend> {
    let addr = remote.addr.as_deref().with_context(|| {
        format!("host '{name}' uses the tcp transport and needs `addr: <tunnel address>:<port>`")
    })?;
    let addr: std::net::SocketAddr = addr
        .parse()
        .with_context(|| format!("host '{name}': addr {addr:?} is not an address:port"))?;
    let key_path = match remote.gate_key_file.as_deref() {
        Some(path) => expand_home(path),
        None => gate_key_path(name),
    };
    Ok(NativeBackend::remote_tcp(name, addr, key_path))
}

/// Where this server keeps its gate key for the host `name`.
pub fn gate_key_path(name: &str) -> std::path::PathBuf {
    HqConfig::hq_dir().join("gate").join(format!("{name}.key"))
}

/// The key file for the host `name` as the config sets it, or the default location.
pub fn configured_gate_key_path(name: &str) -> std::path::PathBuf {
    let custom = HqConfig::load_cached().ok().and_then(|c| {
        c.agent_host
            .hosts
            .get(name)
            .and_then(|h| h.gate_key_file.clone())
    });
    match custom {
        Some(path) => expand_home(&path),
        None => gate_key_path(name),
    }
}

/// The file that lists which keys may call this machine's TCP gate.
pub fn gate_authorized_keys_path(cfg: &AgentHostConfig) -> std::path::PathBuf {
    match cfg.gate_authorized_keys.as_deref() {
        Some(path) => expand_home(path),
        None => HqConfig::hq_dir().join("gate_authorized_keys"),
    }
}

/// A leading `~/` means the home directory, as people write it in a config.
pub fn expand_home(path: &str) -> std::path::PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => std::path::PathBuf::from(home).join(rest),
        _ => std::path::PathBuf::from(path),
    }
}

/// The machine HQ itself runs on.
pub fn local() -> anyhow::Result<Host> {
    host(Some(LOCAL_HOST))
}

/// Names of the hosts HQ may talk to: this machine's built-in host and every
/// configured remote.
pub fn native_host_names() -> Vec<String> {
    let cfg = HqConfig::load_cached()
        .map(|c| c.agent_host)
        .unwrap_or_default();
    let remotes = bridge_hosts::merged(cfg, &bridge_hosts::load()).hosts;
    std::iter::once(NATIVE_HOST.to_string())
        .chain(remotes.into_keys())
        .collect()
}

/// Whether `name` is this machine's host or a remote HQ still has, desktop terminals included.
pub fn is_known_host(name: &str) -> bool {
    let base = name.strip_suffix(DESK_SUFFIX).unwrap_or(name);
    is_own_host(base) || native_host_names().iter().any(|n| n == base)
}

/// This machine's host plus every configured remote.
pub fn all_hosts() -> anyhow::Result<Vec<Host>> {
    let cfg = HqConfig::load_cached()
        .context("loading config for hosts")?
        .agent_host;
    let setup = bridge_hosts::load();
    let mut names = vec![NATIVE_HOST.to_string()];
    names.extend(bridge_hosts::merged(cfg.clone(), &setup).hosts.into_keys());
    names.iter().map(|n| build_with(&cfg, &setup, n)).collect()
}

/// `command` is typed as written, so it may carry its own arguments or a `~`.
/// Arguments are quoted for a POSIX shell.
fn shell_line(command: &str, args: &[String]) -> String {
    let mut line = command.to_string();
    for arg in args {
        line.push(' ');
        line.push_str(&shell_quote(arg));
    }
    line
}

fn shell_quote(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if plain {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

pub fn prompt_note(outcome: PromptOutcome) -> Option<String> {
    match outcome {
        PromptOutcome::Resubmitted => Some(RESUBMITTED_NOTE.into()),
        PromptOutcome::Stalled(_) => Some(
            "The host saw no activity after the prompt; a fast agent can finish first. Read the output before resending.".into(),
        ),
        PromptOutcome::TimedOut(msg) => Some(format!("prompt wait timed out: {msg}")),
        PromptOutcome::Submitted | PromptOutcome::Settled(_) => None,
    }
}

const RESUBMITTED_NOTE: &str = "The host saw no activity after the prompt, so Enter was pressed once more. Read the output to confirm the agent started.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launch_bound_comes_from_config_and_stays_under_the_transport_limit() {
        let bound = |secs: u64| {
            let cfg = AgentHostConfig {
                launch_bound_secs: secs,
                ..AgentHostConfig::default()
            };
            build(&cfg, NATIVE_HOST).unwrap().launch_bound()
        };
        assert_eq!(AgentHostConfig::default().launch_bound_secs, 25);
        assert_eq!(bound(25), Duration::from_secs(25));
        assert_eq!(bound(1), Duration::from_secs(5));
        assert_eq!(bound(600), Duration::from_secs(50));
    }

    #[test]
    fn local_names_the_built_in_host_and_an_unknown_name_lists_the_known_ones() {
        let mut cfg = AgentHostConfig::default();
        cfg.hosts.insert(
            "laptop".into(),
            serde_yaml::from_str("ssh: \"me@100.64.0.1\"").unwrap(),
        );
        assert_eq!(build(&cfg, LOCAL_HOST).unwrap().name(), NATIVE_HOST);
        assert_eq!(build(&cfg, "laptop").unwrap().name(), "laptop");
        let err = build(&cfg, "nope")
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(err.contains("laptop") && err.contains("native"), "{err}");
    }

    #[test]
    fn a_desk_name_is_the_same_computer_seen_through_its_desktop_terminals() {
        let mut cfg = AgentHostConfig::default();
        cfg.hosts.insert(
            "laptop".into(),
            serde_yaml::from_str("ssh: \"me@100.64.0.1\"").unwrap(),
        );
        assert_eq!(build(&cfg, "laptop:desk").unwrap().name(), "laptop:desk");
        assert_eq!(build(&cfg, "native:desk").unwrap().name(), "native:desk");
        // Built the way `host()` does, so a computer set up by pairing works too.
        assert_eq!(
            build_with(&cfg, &[], "laptop:desk").unwrap().name(),
            "laptop:desk"
        );
        let err = build(&cfg, "nope:desk")
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(err.contains("nope"), "{err}");
    }
}
