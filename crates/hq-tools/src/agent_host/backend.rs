use super::{
    AgentHostError, AgentInfo, AgentStatus, AnswerOutcome, ExecAsk, ExecOutcome, GitHead,
    IntegrateOutcome, LaunchRequest, Launched, LogsSince, MergeAsk, MergeOutcome, PendingRead,
    PrChecks, PrChecksAsk, PromptOutcome, PublishAsk, PublishOutcome, WorktreeBase, WorktreeInfo,
    WorktreeRemoved, WorktreeStatus,
};
use hq_core::grants::SandboxDelta;
use hq_core::quota::LaneQuota;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

/// A profile's own quota reader, in the shape `host.quota` takes under `custom`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuotaProfile {
    pub lane: String,
    pub command: Vec<String>,
    pub timeout_secs: u64,
}

/// A Claude Code profile with its own `CLAUDE_CONFIG_DIR`, in the shape `host.quota` takes under
/// `claude_profiles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClaudeQuotaProfile {
    pub lane: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<String>,
}

/// A Codex seat with its own `CODEX_HOME`, in the shape `host.quota` takes under `codex_profiles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodexQuotaProfile {
    pub lane: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
}

/// How busy a host is, as its `host.status` reports it (`load`). Every part is optional: a machine
/// that cannot tell says nothing, which never counts as busy.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
pub struct HostLoad {
    #[serde(default)]
    pub load_1m: Option<f64>,
    #[serde(default)]
    pub cpus: usize,
    #[serde(default)]
    pub memory_free_percent: Option<f64>,
    /// macOS memory pressure: `normal`, `warn` or `critical`.
    #[serde(default)]
    pub pressure: Option<String>,
}

/// What `host.quota` is asked: one lane or all, the kinds the owner turned off, and the profile
/// readers. The host skips what it is told to and never gets a credential.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct QuotaAsk {
    pub lane: Option<String>,
    pub disabled: Vec<String>,
    pub custom: Vec<QuotaProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claude_profiles: Vec<ClaudeQuotaProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codex_profiles: Vec<CodexQuotaProfile>,
}

/// A program to run once on a host, in a pane of its own that is read and then removed: how
/// Paths as a host sees them: its home directory, and each path asked about with links resolved.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct RealPaths {
    pub home: String,
    pub resolved: Vec<String>,
}

/// One decision of a session's egress proxy.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct EgressDecision {
    pub host: String,
    pub port: u16,
    pub allowed: bool,
    #[serde(default)]
    pub reason: String,
}

/// A command in a pane of its own that belongs to no agent kind: HQ installs a helper or starts
/// its sign-in on that computer (`crate::helper_setup`), or runs a long command the owner approved
/// in the background (`host_run` with `background`).
#[derive(Debug, Clone, Default)]
pub struct CommandRun {
    /// Pane name: `[a-z][a-z0-9_-]{0,31}`, unique among live panes.
    pub name: String,
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The folder it runs in; the host's scratch folder when `None`.
    pub cwd: Option<String>,
    /// Whether it sees the owner's logins, as a helper the owner let out of its sandbox does.
    /// HQ's own files stay hidden from it.
    pub logins: bool,
    /// What the host is told about who started it and why (`spawned_by_kind`, `purpose`,
    /// `label`), shown by a window that lists the host's agents. Display only.
    pub meta: Vec<(String, String)>,
    /// `Some`: the strict helper sandbox with these additions and the logins hidden, whatever
    /// the host's configured profile is (`work_pass`). A host with no strict plan refuses.
    pub confine: Option<SandboxDelta>,
    /// Seconds after which the host ends it by itself, so a command on a computer HQ can no longer
    /// reach still ends (`work_pass`). A host too old to know this runs it without the limit.
    pub max_life: Option<u64>,
}

/// One step of updating a host's own build (`host_update`). The host does the work and answers;
/// nothing here changes a file on that machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOp {
    /// What the release channel offers against the build the host runs, and what is busy.
    Check,
    /// Starts the pull, swap and restart. Answers at once.
    Apply,
    /// The host's own account: build, update state, the journal.
    Status,
    /// Tells the new build it is wanted, ending its probation.
    Confirm,
}

/// The sentence that goes beside a host whose running code is older than what is installed.
pub const STALE_HOST_NOTE: &str = "A newer hq is installed on this machine than the one this host is running, so fixes made since it started (folder trust, sandbox, dialogs) are not in effect. Move it over with `hq host reload` (or rerun scripts/install-hq.sh with HQ_RESTART_HOST=1), which keeps open terminals. A host too old to reload has to be restarted when no agent is mid-task; that stops the agents it runs, and they stay resumable.";

/// A picture file a host read from an agent's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPicture {
    /// `image/png`, `image/jpeg` or `image/webp`, from the file's first bytes.
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// What HQ needs from whatever hosts coding agents: the host protocol today, a
/// built-in host later. Calls block, like the host protocol they wrap, so async
/// callers use [`super::blocking`].
/// What a host said to [`HostBackend::hold_awake`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwakeAnswer {
    /// The host holds its machine awake for this. False when its owner turned that off
    /// (`agent_host.hold_for_jobs: false`) or the machine has no way to stay awake.
    pub honoured: bool,
    /// Why not, in the host's words.
    pub why: Option<String>,
}

pub trait HostBackend: Send + Sync + std::fmt::Debug {
    fn name(&self) -> &str;
    /// Whether HQ can look for a harness binary itself.
    fn checks_binaries(&self) -> bool;
    /// Longest a launch waits for the agent to come up.
    fn launch_bound(&self) -> Duration;

    fn version(&self) -> Result<String, AgentHostError>;
    /// Whether a login may travel to this computer now: `Ok`, or why not in words for the owner.
    /// The call that brings one is held to the same answer.
    fn takes_logins(&self) -> Result<(), AgentHostError>;
    fn agents(&self) -> Result<Vec<AgentInfo>, AgentHostError>;
    fn agent(&self, target: &str) -> Result<Option<AgentInfo>, AgentHostError>;
    fn launch(&self, req: &LaunchRequest) -> Result<Launched, AgentHostError>;
    fn await_started(
        &self,
        name: &str,
        within: Duration,
    ) -> Result<Option<AgentInfo>, AgentHostError>;
    fn prompt(
        &self,
        target: &str,
        text: &str,
        wait: Option<Duration>,
    ) -> Result<PromptOutcome, AgentHostError>;
    fn submit(&self, target: &str, text: &str) -> Result<PromptOutcome, AgentHostError>;
    fn send_keys(&self, target: &str, keys: &[String]) -> Result<(), AgentHostError>;
    fn send_text(&self, pane_id: &str, text: &str) -> Result<(), AgentHostError>;
    fn read(&self, target: &str, lines: usize) -> Result<String, AgentHostError>;
    fn read_sourced(
        &self,
        target: &str,
        lines: usize,
    ) -> Result<(String, &'static str), AgentHostError>;
    /// Like `read`, with color and style as ANSI escape sequences. Only the built-in host can.
    fn read_styled(&self, _target: &str, _lines: usize) -> Result<String, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot read styled output", self.name()),
        })
    }
    fn wait(
        &self,
        target: &str,
        until: &[AgentStatus],
        timeout: Duration,
    ) -> Result<AgentInfo, AgentHostError>;
    /// Output since `cursor` (`None` starts one): lines that scrolled off, the screen, the next
    /// cursor. Only the built-in host keeps one.
    fn read_since(
        &self,
        _target: &str,
        _cursor: Option<&str>,
        _lines: usize,
    ) -> Result<LogsSince, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot read from a cursor", self.name()),
        })
    }
    fn close_workspace(&self, workspace_id: &str) -> Result<(), AgentHostError>;
    fn shell_pid(&self, pane_id: &str) -> Option<u32>;

    /// Whether this host can hand an agent a private config pointing back at
    /// HQ (the built-in host can; an external host cannot).
    fn accepts_mcp(&self) -> bool {
        false
    }

    /// Waits up to `wait` for events after `after` (`None` just reads the
    /// current position). Only the built-in host can push events; others are
    /// swept by polling.
    fn poll_events(
        &self,
        _after: Option<u64>,
        _wait: Duration,
    ) -> Result<HostEvents, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' has no event stream", self.name()),
        })
    }

    /// The dialog `target` waits at, read whole, with the number an answer must name. `None`
    /// when it waits at none this host can read.
    fn pending(&self, _target: &str) -> Result<Option<PendingRead>, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot read dialogs", self.name()),
        })
    }

    /// Answers dialog `seq` of `target`: picks option `option`, or declines when it is `None`.
    fn answer(
        &self,
        _target: &str,
        _seq: u64,
        _option: Option<u32>,
    ) -> Result<AnswerOutcome, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot answer dialogs", self.name()),
        })
    }

    /// Makes (or finds again) session `session`'s git worktree of the repository `repo` is in,
    /// under the host's HQ folder. Only the built-in host can.
    fn worktree_add(
        &self,
        _repo: &str,
        _session: &str,
        _base: &WorktreeBase,
    ) -> Result<WorktreeInfo, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot make worktrees", self.name()),
        })
    }

    /// [`Self::worktree_add`], optionally without copying the repository's gitignored files
    /// (`.worktreeinclude`: `.env` and the like). A host that cannot leave them out refuses the
    /// request instead of copying them, so a start that must not carry them never does.
    fn worktree_add_with(
        &self,
        repo: &str,
        session: &str,
        base: &WorktreeBase,
        copy_ignored: bool,
    ) -> Result<WorktreeInfo, AgentHostError> {
        if copy_ignored {
            return self.worktree_add(repo, session, base);
        }
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!(
                "host '{}' cannot make a worktree without copying ignored files",
                self.name()
            ),
        })
    }

    /// Removes a worktree the host made, unless it has uncommitted changes.
    fn worktree_remove(&self, _path: &str) -> Result<WorktreeRemoved, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot remove worktrees", self.name()),
        })
    }

    /// Uncommitted changes in a worktree and its distance from `against` (default: its start).
    fn worktree_status(
        &self,
        _path: &str,
        _against: Option<&str>,
    ) -> Result<WorktreeStatus, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot read worktrees", self.name()),
        })
    }

    /// Adds a member's branch to a team's integration branch, checked out in `path`, as one
    /// commit on top of it. Only the built-in host can.
    fn worktree_integrate(
        &self,
        _path: &str,
        _from: &str,
    ) -> Result<IntegrateOutcome, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot fold branches together", self.name()),
        })
    }

    /// Pushes a helper's committed branch and opens its pull request with the host's own login,
    /// after the host's mechanical checks. Only the built-in host can.
    fn worktree_publish(&self, _ask: &PublishAsk) -> Result<PublishOutcome, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot publish branches", self.name()),
        })
    }

    /// Reads the check status of a pull request through the host's own login. Only the built-in
    /// host can.
    fn pr_checks(&self, _ask: &PrChecksAsk) -> Result<PrChecks, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot read pull request checks", self.name()),
        })
    }

    /// Reads a pull request through the host's own login, and merges it (squash) when
    /// `approved_sha` is set and is still the head. Only the built-in host can.
    fn pr_merge(&self, _ask: &MergeAsk) -> Result<MergeOutcome, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot merge pull requests", self.name()),
        })
    }

    /// Runs one command the owner approved, with the host's own logins and no sandbox. Only the
    /// built-in host can.
    fn exec(&self, _ask: &ExecAsk) -> Result<ExecOutcome, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot run a command", self.name()),
        })
    }

    /// Opens a shell of the owner's own, with their logins and no sandbox, that stays open between
    /// calls (`host_terminal`). `name` starts with `hq_host::TERMINAL_PREFIX`; `cwd` is the
    /// home folder when `None`. Returns the folder it starts in. Only the built-in host can.
    fn terminal_open(&self, _name: &str, _cwd: Option<&str>) -> Result<String, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot open a terminal", self.name()),
        })
    }

    /// One of the few calls the owner's Terminals page makes (`agent.follow`, `agent.send_text`,
    /// `agent.resize`), on the computer or its desktop view. Only the built-in host can.
    fn owner_terminal(
        &self,
        _method: &str,
        _params: serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot show a terminal", self.name()),
        })
    }

    /// `desktop.term_open`: a new terminal of the owner's own in the desktop app's Terminals on this
    /// computer, for `desk_terminal`, once they said yes to it. `name` starts with
    /// `hq_host::DESK_OPENED_PREFIX`. Returns the folder it starts in. With `check`, nothing opens:
    /// it only says whether one could. Only the built-in host can.
    fn desk_open(
        &self,
        _name: &str,
        _cwd: Option<&str>,
        _check: bool,
    ) -> Result<String, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' has no desktop app terminals", self.name()),
        })
    }

    /// Pastes `text` into a pane and presses Enter once, never a second time as `submit` may: in
    /// the owner's own terminal a spare Enter can answer a question nobody saw.
    fn paste_enter(&self, _target: &str, _text: &str) -> Result<(), AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot type into a terminal", self.name()),
        })
    }

    /// `host.credential_look`, `_take`, `_clean` or `_sweep`: a login or key in a file of the owner's, on its way
    /// to the Lockbox and out of the file (`credential_move`). Only the built-in host can, and only a build that
    /// knows them.
    fn credential(
        &self,
        _method: &str,
        _params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot look for logins in a file", self.name()),
        })
    }

    /// One of the three file methods (`host.file_look`, `_read`, `_write`): a file of the owner's
    /// own moved to or from this machine, a piece at a time (`host_file`). Only the built-in host
    /// can, and only a build that knows them.
    fn owner_file(
        &self,
        _method: &str,
        _params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot move files", self.name()),
        })
    }

    /// One of the `coder.*` methods: HQ's own coder working on this machine (`hq code-worker`).
    /// Only the built-in host can, and only a build that knows them.
    fn coder(
        &self,
        _method: &str,
        _params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot run HQ's coder", self.name()),
        })
    }

    /// Runs a self-made tool in the host's sandbox, with no network and only the folders it names.
    /// Only the built-in host can.
    fn tool_run(&self, _ask: &super::ToolRunAsk) -> Result<ExecOutcome, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot run a self-made tool", self.name()),
        })
    }

    /// Empties a self-made tool's scratch folder on the host.
    fn tool_clear(&self, _name: &str) -> Result<(), AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot clear a self-made tool", self.name()),
        })
    }

    /// Delivers owner-submitted secrets to a git-ignored env file on this host (`secret.deliver`).
    /// Only the built-in host supports this. Returns metadata only.
    fn deliver_secrets(
        &self,
        _ask: &super::SecretDeliverAsk,
    ) -> Result<super::SecretDeliverOutcome, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot accept secret delivery", self.name()),
        })
    }

    /// The commit `target`'s folder is at; `None` outside a repository.
    fn head(&self, _target: &str) -> Result<Option<GitHead>, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot read commits", self.name()),
        })
    }

    /// Whether each of `paths` is there in `target`'s folder, with its size and SHA-256. Never
    /// looks outside that folder. An older host refuses the call: the caller says "not checked".
    fn files(
        &self,
        _target: &str,
        _paths: &[String],
    ) -> Result<Vec<hq_host::FileFact>, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot look at files", self.name()),
        })
    }

    /// One picture file from inside `target`'s folder (png, jpeg or webp, at most 8 MB), for a
    /// document a helper's picture goes into. Never looks outside that folder. An older host
    /// refuses the call.
    fn image(&self, _target: &str, _path: &str) -> Result<HostPicture, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!(
                "host '{}' cannot hand over a picture yet; update it",
                self.name()
            ),
        })
    }

    /// Agents the host restored but is holding until their env is supplied.
    /// Only the built-in host has any.
    fn awaiting(&self) -> Result<Vec<AwaitingAgent>, AgentHostError> {
        Ok(Vec::new())
    }
    /// Tells the host the command that brings `name` back after the host
    /// restarts. Only the built-in host restarts agents, so others ignore it.
    fn update_resume(
        &self,
        _name: &str,
        _kind: &str,
        _args: Vec<String>,
    ) -> Result<(), AgentHostError> {
        Ok(())
    }
    fn resume_awaiting(
        &self,
        name: &str,
        _env: Vec<(String, String)>,
        _mcp: Option<crate::agent_host::McpAccess>,
    ) -> Result<(), AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!(
                "host '{}' does not hold agents for resume ({name})",
                self.name()
            ),
        })
    }

    /// Which of these programs the host can start. `None` when it cannot say.
    /// Starts `run.argv` in a pane that belongs to no agent kind. Read it with `agent` and `read`
    /// and remove it with `close_workspace`. A host that cannot says so.
    fn run_command(&self, _run: &CommandRun) -> Result<(), AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot run a setup command", self.name()),
        })
    }

    /// Gives a command started with [`CommandRun::max_life`] `secs` more from now. Stop calling
    /// and the host ends it by itself.
    fn keep(&self, _name: &str, _secs: u64) -> Result<(), AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!(
                "host '{}' cannot hold a command to a time limit",
                self.name()
            ),
        })
    }

    /// How busy the host is now. None when the host cannot say (an older host, or one out of reach).
    fn load(&self) -> Option<HostLoad> {
        None
    }

    /// `paths` with their links resolved as this host sees them, and the home directory there,
    /// so a grant is decided against the machine the session runs on. None when the host cannot
    /// say (an older host).
    fn realpaths(&self, _paths: &[String]) -> Option<RealPaths> {
        None
    }

    /// What the egress proxy decided for `name`'s recent requests, as `(host, port, allowed,
    /// reason)`. None when the host cannot say (an older host, or one with no proxy).
    fn egress_decisions(&self, _name: &str) -> Option<Vec<EgressDecision>> {
        None
    }

    fn installed_programs(&self, _names: &[String]) -> Option<Vec<String>> {
        None
    }

    /// What the desktop app on this computer shows in its terminals: spaces, folders, the agent in
    /// each pane and its state, never a terminal's title (`desktop.look`, read-only). Only the
    /// built-in host can say; a host too old to know the method answers `unknown_method`.
    fn desk(&self) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot see a desktop app", self.name()),
        })
    }

    /// One `desktop.mod_*` method of the desktop app's mods folder on this computer
    /// (`desktop_mod`). Only the built-in host can; a host too old to know them answers
    /// `unknown_method`.
    fn desk_mod(
        &self,
        _method: &str,
        _params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot take desktop mods", self.name()),
        })
    }

    /// One `phone.*` method of the owner's phone, reached through adb from this computer
    /// (`phone_adb`). Only the built-in host can; a host too old to know them answers
    /// `unknown_method`.
    fn phone(
        &self,
        _method: &str,
        _params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot reach a phone", self.name()),
        })
    }

    /// One `screen.*` method: this computer's own screen, to see it or to click and type on it
    /// (`hq_screen`). A host too old to know them answers `unknown_method`.
    fn screen(
        &self,
        _method: &str,
        _params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' has no screen HQ can reach", self.name()),
        })
    }

    /// One `e2e.*` method of the browser lanes this computer runs (`e2e`). Only the built-in host
    /// can; a host too old to know them answers `unknown_method`.
    fn lane(
        &self,
        _method: &str,
        _params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot run browser lanes", self.name()),
        })
    }

    /// One `browser.*` method of the Chrome profiles on this computer (`browser`). Only the
    /// built-in host can; a host too old to know them answers `unknown_method`.
    fn browser(
        &self,
        _method: &str,
        _params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot reach a browser", self.name()),
        })
    }

    /// The folder agents started from the web run in by default on this host, created if
    /// missing: `{root, os, wsl, explorer_path}`. Only the built-in host has one.
    fn workspace(&self) -> Result<serde_json::Value, AgentHostError> {
        Err(self.no_workspace())
    }
    /// The sub-folders of `path` (the HQ folder when `None`), resolved on the host.
    fn list_dirs(&self, _path: Option<&str>) -> Result<serde_json::Value, AgentHostError> {
        Err(self.no_workspace())
    }
    /// Creates `name` inside `parent` (the HQ folder when `None`) and returns `{path}`.
    fn make_dir(
        &self,
        _parent: Option<&str>,
        _name: &str,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(self.no_workspace())
    }
    /// Whether `path` is an existing folder on this host: `None` when it cannot be told from
    /// here (a remote host), so the caller must let the launch decide.
    fn dir_exists(&self, _path: &std::path::Path) -> Option<bool> {
        None
    }
    /// The kill switch: stops every agent this host runs and refuses new ones until
    /// someone on that machine runs `hq host unlock`. Returns the lockdown in force.
    fn lockdown(&self, _reason: &str) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' has no lockdown", self.name()),
        })
    }
    /// Whether a newer `hq` is installed on the host's machine than the one the running host was
    /// started from. A host keeps running the code it started with: pre-trust, sandbox and
    /// dialog fixes reach it only when it is restarted. `None` when this host cannot say.
    fn binary_stale(&self) -> Option<bool> {
        None
    }
    /// One step of a host updating itself from the signed release channel. Only the built-in
    /// host can, and only a build that knows the method.
    fn update_call(
        &self,
        _op: UpdateOp,
        _params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot update itself", self.name()),
        })
    }
    /// The lockdown in force on this host, `null` when there is none.
    fn lockdown_status(&self) -> Result<serde_json::Value, AgentHostError> {
        Ok(serde_json::Value::Null)
    }

    /// Asks the host's machine to stay awake until `until` (seconds since 1970) for `reason`:
    /// a lease the host drops by itself a few minutes after the last ask, so HQ renews it while
    /// the reason holds. An `until` not in the future releases it. Only the built-in host can,
    /// and only a build that knows the method.
    fn hold_awake(&self, _until: i64, _reason: &str) -> Result<AwakeAnswer, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot be asked to stay awake", self.name()),
        })
    }

    /// The machine's typed facts (`host.facts`): disk, power, heat, memory, network, uptime. No
    /// command line is run for the caller and no approval is involved. Only the built-in host
    /// can, and only a build that knows the method.
    fn facts(&self) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot report machine facts", self.name()),
        })
    }

    /// What this machine could give back and what getting it back costs (`host.clean_look`). It
    /// measures and deletes nothing, runs no command line and needs no approval. Only the built-in
    /// host can, and only a build that knows the method.
    fn clean_look(&self) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!(
                "host '{}' cannot say what disk it could give back",
                self.name()
            ),
        })
    }

    /// Removes the listed ids from the list a look gave, those still finished (`host.clean_apply`).
    /// The owner approves exactly these ids on a card first; the host works the list out again and
    /// leaves anything that changed. Only the built-in host can.
    fn clean_apply(&self, _ids: &[String]) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot clean its disk", self.name()),
        })
    }

    /// HQ's own services, the processes HQ started, and whether this machine can sleep or
    /// restart (`host.ops_look`). It changes nothing and needs no approval.
    fn ops_look(&self) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!(
                "host '{}' cannot say what could be fixed there",
                self.name()
            ),
        })
    }

    /// One change the owner approved on a card (`host.ops_apply`, an `hq_core::machine_ops::Op`).
    fn ops_apply(&self, _op: &serde_json::Value) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot be fixed from here", self.name()),
        })
    }

    /// One of the four restore point methods (`host.restore_begin`, `_seal`, `_undo`, `_list`):
    /// the way back from a command that changed files in a git repository on this machine. They
    /// run no command line. Only the built-in host can, and only a build that knows them.
    fn restore(
        &self,
        _method: &str,
        _params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot keep restore points", self.name()),
        })
    }

    /// Each lane's remaining allowance as this host reads it from the logins on its own machine.
    /// Only the built-in host can.
    fn quota(&self, _ask: &QuotaAsk) -> Result<Vec<LaneQuota>, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot read lane quotas", self.name()),
        })
    }

    /// Incremental local harness token/cost usage deltas from this host (`host.usage`).
    fn usage_deltas(
        &self,
        _cursors: &std::collections::BTreeMap<String, hq_host::UsageCursor>,
        _limit: usize,
    ) -> Result<hq_host::UsageDeltasReply, AgentHostError> {
        Err(AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' cannot report harness usage deltas", self.name()),
        })
    }

    fn no_workspace(&self) -> AgentHostError {
        AgentHostError::Api {
            code: "unsupported".into(),
            message: format!("host '{}' has no HQ folder", self.name()),
        }
    }

    /// The same host with a different launch ceiling.
    fn with_launch_bound_dyn(&self, bound: Duration) -> Host;
    /// The same host with a different ceiling for non-wait calls.
    fn with_command_timeout_dyn(&self, timeout: Duration) -> Host;
}

/// One thing that happened to an agent on the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostEvent {
    pub seq: u64,
    pub name: String,
    /// `spawned`, `state`, `exited`, `removed` or `lockdown`.
    pub kind: String,
    pub state: Option<String>,
    /// What decided it: the rule for a state, the reason for a lockdown.
    pub rule: Option<String>,
    /// Set when the event showed a new dialog: the number an answer to it must name.
    pub pending_seq: Option<u64>,
}

/// What a wait for host events returned.
#[derive(Debug, Clone, Default)]
pub struct HostEvents {
    pub events: Vec<HostEvent>,
    /// Pass this as `after` next time.
    pub last_seq: u64,
    /// The host dropped events the caller had not read; re-read everything.
    pub lost: bool,
}

/// A restored agent that cannot restart until HQ supplies its environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwaitingAgent {
    pub name: String,
    pub env_keys: Vec<String>,
}

/// A shared handle to a host, as callers hold it.
pub type Host = Arc<dyn HostBackend>;

impl<T: HostBackend + ?Sized> HostBackend for Arc<T> {
    fn name(&self) -> &str {
        (**self).name()
    }
    fn checks_binaries(&self) -> bool {
        (**self).checks_binaries()
    }
    fn launch_bound(&self) -> Duration {
        (**self).launch_bound()
    }
    fn version(&self) -> Result<String, AgentHostError> {
        (**self).version()
    }
    fn takes_logins(&self) -> Result<(), AgentHostError> {
        (**self).takes_logins()
    }
    fn agents(&self) -> Result<Vec<AgentInfo>, AgentHostError> {
        (**self).agents()
    }
    fn agent(&self, target: &str) -> Result<Option<AgentInfo>, AgentHostError> {
        (**self).agent(target)
    }
    fn launch(&self, req: &LaunchRequest) -> Result<Launched, AgentHostError> {
        (**self).launch(req)
    }
    fn await_started(
        &self,
        name: &str,
        within: Duration,
    ) -> Result<Option<AgentInfo>, AgentHostError> {
        (**self).await_started(name, within)
    }
    fn prompt(
        &self,
        target: &str,
        text: &str,
        wait: Option<Duration>,
    ) -> Result<PromptOutcome, AgentHostError> {
        (**self).prompt(target, text, wait)
    }
    fn submit(&self, target: &str, text: &str) -> Result<PromptOutcome, AgentHostError> {
        (**self).submit(target, text)
    }
    fn send_keys(&self, target: &str, keys: &[String]) -> Result<(), AgentHostError> {
        (**self).send_keys(target, keys)
    }
    fn send_text(&self, pane_id: &str, text: &str) -> Result<(), AgentHostError> {
        (**self).send_text(pane_id, text)
    }
    fn read(&self, target: &str, lines: usize) -> Result<String, AgentHostError> {
        (**self).read(target, lines)
    }
    fn read_sourced(
        &self,
        target: &str,
        lines: usize,
    ) -> Result<(String, &'static str), AgentHostError> {
        (**self).read_sourced(target, lines)
    }
    fn read_styled(&self, target: &str, lines: usize) -> Result<String, AgentHostError> {
        (**self).read_styled(target, lines)
    }
    fn wait(
        &self,
        target: &str,
        until: &[AgentStatus],
        timeout: Duration,
    ) -> Result<AgentInfo, AgentHostError> {
        (**self).wait(target, until, timeout)
    }
    fn read_since(
        &self,
        target: &str,
        cursor: Option<&str>,
        lines: usize,
    ) -> Result<LogsSince, AgentHostError> {
        (**self).read_since(target, cursor, lines)
    }
    fn close_workspace(&self, workspace_id: &str) -> Result<(), AgentHostError> {
        (**self).close_workspace(workspace_id)
    }
    fn shell_pid(&self, pane_id: &str) -> Option<u32> {
        (**self).shell_pid(pane_id)
    }
    fn accepts_mcp(&self) -> bool {
        (**self).accepts_mcp()
    }
    fn poll_events(
        &self,
        after: Option<u64>,
        wait: Duration,
    ) -> Result<HostEvents, AgentHostError> {
        (**self).poll_events(after, wait)
    }
    fn pending(&self, target: &str) -> Result<Option<PendingRead>, AgentHostError> {
        (**self).pending(target)
    }
    fn answer(
        &self,
        target: &str,
        seq: u64,
        option: Option<u32>,
    ) -> Result<AnswerOutcome, AgentHostError> {
        (**self).answer(target, seq, option)
    }
    fn update_resume(
        &self,
        name: &str,
        kind: &str,
        args: Vec<String>,
    ) -> Result<(), AgentHostError> {
        (**self).update_resume(name, kind, args)
    }
    fn worktree_add(
        &self,
        repo: &str,
        session: &str,
        base: &WorktreeBase,
    ) -> Result<WorktreeInfo, AgentHostError> {
        (**self).worktree_add(repo, session, base)
    }
    fn worktree_add_with(
        &self,
        repo: &str,
        session: &str,
        base: &WorktreeBase,
        copy_ignored: bool,
    ) -> Result<WorktreeInfo, AgentHostError> {
        (**self).worktree_add_with(repo, session, base, copy_ignored)
    }
    fn worktree_remove(&self, path: &str) -> Result<WorktreeRemoved, AgentHostError> {
        (**self).worktree_remove(path)
    }
    fn worktree_status(
        &self,
        path: &str,
        against: Option<&str>,
    ) -> Result<WorktreeStatus, AgentHostError> {
        (**self).worktree_status(path, against)
    }
    fn worktree_integrate(
        &self,
        path: &str,
        from: &str,
    ) -> Result<IntegrateOutcome, AgentHostError> {
        (**self).worktree_integrate(path, from)
    }
    fn worktree_publish(&self, ask: &PublishAsk) -> Result<PublishOutcome, AgentHostError> {
        (**self).worktree_publish(ask)
    }
    fn pr_checks(&self, ask: &PrChecksAsk) -> Result<PrChecks, AgentHostError> {
        (**self).pr_checks(ask)
    }
    fn pr_merge(&self, ask: &MergeAsk) -> Result<MergeOutcome, AgentHostError> {
        (**self).pr_merge(ask)
    }
    fn exec(&self, ask: &ExecAsk) -> Result<ExecOutcome, AgentHostError> {
        (**self).exec(ask)
    }
    fn coder(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).coder(method, params)
    }
    fn terminal_open(&self, name: &str, cwd: Option<&str>) -> Result<String, AgentHostError> {
        (**self).terminal_open(name, cwd)
    }
    fn desk_open(
        &self,
        name: &str,
        cwd: Option<&str>,
        check: bool,
    ) -> Result<String, AgentHostError> {
        (**self).desk_open(name, cwd, check)
    }
    fn paste_enter(&self, target: &str, text: &str) -> Result<(), AgentHostError> {
        (**self).paste_enter(target, text)
    }
    fn keep(&self, name: &str, secs: u64) -> Result<(), AgentHostError> {
        (**self).keep(name, secs)
    }
    fn owner_file(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).owner_file(method, params)
    }
    fn tool_run(&self, ask: &super::ToolRunAsk) -> Result<ExecOutcome, AgentHostError> {
        (**self).tool_run(ask)
    }
    fn tool_clear(&self, name: &str) -> Result<(), AgentHostError> {
        (**self).tool_clear(name)
    }
    fn deliver_secrets(
        &self,
        ask: &super::SecretDeliverAsk,
    ) -> Result<super::SecretDeliverOutcome, AgentHostError> {
        (**self).deliver_secrets(ask)
    }
    fn head(&self, target: &str) -> Result<Option<GitHead>, AgentHostError> {
        (**self).head(target)
    }
    fn files(
        &self,
        target: &str,
        paths: &[String],
    ) -> Result<Vec<hq_host::FileFact>, AgentHostError> {
        (**self).files(target, paths)
    }
    fn image(&self, target: &str, path: &str) -> Result<HostPicture, AgentHostError> {
        (**self).image(target, path)
    }
    fn facts(&self) -> Result<serde_json::Value, AgentHostError> {
        (**self).facts()
    }
    fn credential(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).credential(method, params)
    }
    fn clean_look(&self) -> Result<serde_json::Value, AgentHostError> {
        (**self).clean_look()
    }
    fn clean_apply(&self, ids: &[String]) -> Result<serde_json::Value, AgentHostError> {
        (**self).clean_apply(ids)
    }
    fn restore(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).restore(method, params)
    }
    fn quota(&self, ask: &QuotaAsk) -> Result<Vec<LaneQuota>, AgentHostError> {
        (**self).quota(ask)
    }
    fn usage_deltas(
        &self,
        cursors: &std::collections::BTreeMap<String, hq_host::UsageCursor>,
        limit: usize,
    ) -> Result<hq_host::UsageDeltasReply, AgentHostError> {
        (**self).usage_deltas(cursors, limit)
    }
    fn awaiting(&self) -> Result<Vec<AwaitingAgent>, AgentHostError> {
        (**self).awaiting()
    }
    fn resume_awaiting(
        &self,
        name: &str,
        env: Vec<(String, String)>,
        mcp: Option<crate::agent_host::McpAccess>,
    ) -> Result<(), AgentHostError> {
        (**self).resume_awaiting(name, env, mcp)
    }
    fn realpaths(&self, paths: &[String]) -> Option<RealPaths> {
        (**self).realpaths(paths)
    }
    fn load(&self) -> Option<HostLoad> {
        (**self).load()
    }
    fn egress_decisions(&self, name: &str) -> Option<Vec<EgressDecision>> {
        (**self).egress_decisions(name)
    }
    fn installed_programs(&self, names: &[String]) -> Option<Vec<String>> {
        (**self).installed_programs(names)
    }
    fn desk(&self) -> Result<serde_json::Value, AgentHostError> {
        (**self).desk()
    }
    fn desk_mod(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).desk_mod(method, params)
    }
    fn screen(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).screen(method, params)
    }
    fn phone(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).phone(method, params)
    }
    fn lane(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).lane(method, params)
    }
    fn browser(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).browser(method, params)
    }
    fn workspace(&self) -> Result<serde_json::Value, AgentHostError> {
        (**self).workspace()
    }
    fn lockdown(&self, reason: &str) -> Result<serde_json::Value, AgentHostError> {
        (**self).lockdown(reason)
    }
    fn lockdown_status(&self) -> Result<serde_json::Value, AgentHostError> {
        (**self).lockdown_status()
    }
    fn hold_awake(&self, until: i64, reason: &str) -> Result<AwakeAnswer, AgentHostError> {
        (**self).hold_awake(until, reason)
    }
    fn update_call(
        &self,
        op: UpdateOp,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).update_call(op, params)
    }
    fn list_dirs(&self, path: Option<&str>) -> Result<serde_json::Value, AgentHostError> {
        (**self).list_dirs(path)
    }
    fn make_dir(
        &self,
        parent: Option<&str>,
        name: &str,
    ) -> Result<serde_json::Value, AgentHostError> {
        (**self).make_dir(parent, name)
    }
    fn dir_exists(&self, path: &std::path::Path) -> Option<bool> {
        (**self).dir_exists(path)
    }
    fn with_launch_bound_dyn(&self, bound: Duration) -> Host {
        (**self).with_launch_bound_dyn(bound)
    }
    fn with_command_timeout_dyn(&self, timeout: Duration) -> Host {
        (**self).with_command_timeout_dyn(timeout)
    }
}
