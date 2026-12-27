use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Reserved host name for the machine HQ itself runs on.
pub const LOCAL_HOST: &str = "local";

/// Reserved host name for the built-in agent host (`hq host serve`). Set it as
/// `default_host` to start new sessions there; sessions already running keep
/// the host they were started on.
pub const NATIVE_HOST: &str = "native";

/// Whether `host` is the machine HQ itself runs on, under either of its reserved names.
pub fn is_own_host(host: &str) -> bool {
    host == LOCAL_HOST || host == NATIVE_HOST
}

impl AgentHostConfig {
    /// Whether the owner opened `host` to HQ (`open_hosts`). Never HQ's own computer or phone.
    pub fn is_open(&self, host: &str) -> bool {
        let host = host.trim();
        !host.is_empty()
            && !is_own_host(host)
            && host != "this-phone"
            && self.open_hosts.iter().any(|open| open.trim() == host)
    }
}

/// Where the owner keeps agent state rule files that replace or add to the
/// built-in ones (`<id>.toml`, the same format). The host reads them at start, so
/// a CLI that changes its screens is fixed with a file instead of a release.
pub fn detect_overrides_dir() -> std::path::PathBuf {
    super::HqConfig::hq_dir().join("detect")
}

/// The control socket `hq host serve` binds inside [`native_host_dir`]; the same name as in `hq-host`.
pub const HOST_SOCKET_FILE: &str = "host.sock";

/// Where the host behind the desktop app's own terminals keeps its socket and token.
pub fn desktop_terminals_dir() -> std::path::PathBuf {
    super::HqConfig::hq_dir().join("desktop").join("terminals")
}

/// Where the built-in host keeps its socket, token and `session.json`:
/// `HQ_HOST_DIR` when set, else `~/.hq/run/host`. A unix socket path is limited to
/// about 100 bytes, so a long override can fail to bind.
pub fn native_host_dir() -> std::path::PathBuf {
    host_dir_from(std::env::var_os("HQ_HOST_DIR"), &super::HqConfig::hq_dir())
}

fn host_dir_from(set: Option<std::ffi::OsString>, hq: &std::path::Path) -> std::path::PathBuf {
    // A shell in the desktop app's terminals inherits `HQ_HOST_DIR` naming that terminals host,
    // which never runs HQ's helpers: following it would hide them and lock down the wrong host.
    set.filter(|dir| !dir.is_empty())
        .map(std::path::PathBuf::from)
        .filter(|dir| *dir != hq.join("desktop").join("terminals"))
        .unwrap_or_else(|| hq.join("run").join("host"))
}

/// Where coding-agent sessions run and how HQ reaches each machine's built-in
/// host. With no `hosts` configured every session runs on this machine. (Keys
/// from the retired setup, `binary`, `session` and a host's `kind`, are
/// ignored if a config still has them.)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostConfig {
    /// The HQ MCP endpoint a launched agent connects to with its own session
    /// token (for example `https://hq.example.ts.net:8444/mcp`), reachable from
    /// the machine the agent runs on. Unset leaves agents without it.
    #[serde(default)]
    pub agent_mcp_url: Option<String>,

    /// Host that new sessions start on when the caller names none: `local`, a
    /// configured remote, or `native` for the built-in host.
    #[serde(default = "default_host")]
    pub default_host: String,

    /// Remote machines reachable over SSH, keyed by host name.
    #[serde(default)]
    pub hosts: BTreeMap<String, RemoteHostConfig>,

    /// This machine's host answers the TCP gate on this `address:port`, which must be one address
    /// of the tunnel interface (never all interfaces). Unset: no listener.
    #[serde(default)]
    pub gate_listen: Option<String>,

    /// Source addresses allowed to connect to the gate: the server's address on the tunnel.
    /// Required when `gate_listen` is set.
    #[serde(default)]
    pub gate_allowed_sources: Vec<String>,

    /// The keys allowed to call the gate. Default: `~/.hq/gate_authorized_keys`.
    #[serde(default)]
    pub gate_authorized_keys: Option<String>,

    /// Reuse one ssh connection per remote host (ControlMaster) so each the host
    /// call skips the handshake. If the control socket cannot be set up, HQ
    /// falls back to a fresh connection per call. Set false to always do that.
    #[serde(default = "default_ssh_multiplex")]
    pub ssh_multiplex: bool,

    /// Seconds a launch waits for the agent to come up before the workspace is
    /// closed and the call fails. Clamped to 5..=50 so the answer arrives before
    /// an MCP client's roughly 60 second transport limit.
    #[serde(default = "default_launch_bound_secs")]
    pub launch_bound_secs: u64,

    /// Ceiling for any single the host call that is not an explicit wait.
    #[serde(default = "default_command_timeout_secs")]
    pub command_timeout_secs: u64,

    /// Custom launchers layered on a built-in harness, keyed by the name callers
    /// pass as `harness` (for example a wrapper script that selects an account).
    #[serde(default)]
    pub harness_profiles: BTreeMap<String, HarnessProfileConfig>,

    /// How often a web chat driving a session checks on it when nothing
    /// happened, to catch an agent that says it is working but is stuck.
    #[serde(default = "default_driver_checkin_minutes")]
    pub driver_checkin_minutes: u64,

    /// Minutes a running helper's screen may stay exactly as it is, while the host reads it as
    /// neither blocked nor finished, before HQ treats it as stuck and tells whoever answers for
    /// it (the chat that watches it, else your inbox). A prompt HQ does not recognise, a hung
    /// command and a helper waiting for a key all look like this. 0 turns it off. At most 1440.
    #[serde(default = "default_stall_minutes")]
    pub stall_minutes: u64,

    /// Starting a helper with its sandbox off, after you approve that exact start in your chat.
    #[serde(default)]
    pub unsandboxed: super::UnsandboxedConfig,

    /// HQ answering a helper's routine requests (a registry, a cache, a scratch folder, a start in
    /// one of your work folders) itself instead of asking you. See [`super::AutonomyConfig`].
    #[serde(default)]
    pub autonomy: super::AutonomyConfig,

    /// Whether HQ on another machine may ask this machine's host to update itself from a signed
    /// release, and which channel and repository it follows.
    #[serde(default)]
    pub update: super::HostUpdateConfig,

    /// Minutes a helper that a chat drives may wait at a prompt before you are told. HQ gets
    /// that long to answer the prompt itself, and asks you in your inbox when the answer is
    /// yours to give. 0 tells you about every prompt at once. At most 120.
    #[serde(default = "default_driver_grace_minutes")]
    pub driver_grace_minutes: u64,

    /// Whether `host_run` commands that only work inside a project (git add, commit, switch,
    /// fetch, pull, merge; building and testing) run with no card
    /// when the folder is one of your work folders (`host_run_work_roots`, or the usual places
    /// such as `~/Documents/GitHub` and `~/Developer`). Looking at files, history and GitHub
    /// never asks. False keeps the old rule: you allow each kind once per folder and chat.
    #[serde(default = "default_host_run_unasked_in_work_folders")]
    pub host_run_unasked_in_work_folders: bool,

    /// More folders that hold your projects, besides the usual places. An absolute path, or one
    /// starting with `~/` for any home folder. A command runs with no card, and a helper starts
    /// with no card (`autonomy.silent_spawn`), only inside one of them (never in the folder
    /// itself), so a repository you downloaded elsewhere still asks.
    #[serde(default)]
    pub host_run_work_roots: Vec<String>,

    /// Computers you opened to HQ, by their host name. On one of these, a call from your own chat
    /// that would have shown a card runs without it, and so do the permission prompts of helpers
    /// your chat starts there. Payments, messages to other people and tapping a phone by hand
    /// still ask; from HQ's chat so do deletes outside a project, sending keys out and changes to
    /// HQ's own security. Empty by default, and `Stop everything` empties it. HQ's own computer
    /// is never one of them (`hq_tools::open_computers`).
    #[serde(default)]
    pub open_hosts: Vec<String>,

    /// Instructions (prompts, keys) the driver may send one session before Drive
    /// switches itself off, counted from the last time the user turned Drive on.
    /// Clamped to 1..=100 by `nudge_budget`.
    #[serde(default = "default_driver_nudge_budget")]
    pub driver_nudge_budget: u32,

    /// Key presses (permission dialogs, menus) the driver may send one session, counted like
    /// the instruction budget. Separate and larger, so a healthy task with many dialogs
    /// is not cut off. Clamped to 1..=500 by `key_allowance`.
    #[serde(default = "default_driver_key_allowance")]
    pub driver_key_allowance: u32,

    /// Running sessions started by an MCP client with no chat (spawn or handoff) at once.
    /// Clamped to 1..=500 by `mcp_started_session_cap`.
    #[serde(default = "default_max_mcp_started_sessions")]
    pub max_mcp_started_sessions: u32,

    /// Full-mode `hq_ask` questions that may wait for an answer at once. Clamped to 1..=10.
    #[serde(default = "default_max_full_asks")]
    pub max_full_asks: u32,

    /// Finished turns in a row with no new tool activity after which Drive
    /// switches itself off. Clamped to 2..=20 by `no_progress_limit`.
    #[serde(default = "default_driver_no_progress_limit")]
    pub driver_no_progress_limit: u32,

    /// Running sessions HQ may drive at once. A watch that would exceed it
    /// starts observation-only. Clamped to 1..=500 by `driven_session_cap`.
    #[serde(default = "default_max_driven_sessions")]
    pub max_driven_sessions: u32,

    /// Minutes a driven session may sit idle or done, with nothing happening to it, before it
    /// gives its Drive slot back (the session keeps running). 0 keeps slots until the host's
    /// own idle limit. Clamped to at most 7 days by `driver_idle_release`.
    #[serde(default = "default_driver_idle_release_minutes")]
    pub driver_idle_release_minutes: u64,

    /// How many times HQ is asked to decide on a helper that is done and idle: the finished turn's
    /// own wake counts as the first, so 3 means two more pings. HQ decides by stopping the helper,
    /// keeping it or sending it more work, and the pings stop as soon as it does. 0 or 1 sends only
    /// the finished turn's wake. At most 10.
    #[serde(default = "default_settle_pings")]
    pub settle_pings: u32,

    /// Seconds between those pings. Clamped to 10..=600.
    #[serde(default = "default_settle_ping_secs")]
    pub settle_ping_secs: u64,

    /// Minutes after the finished turn at which a helper HQ did not decide on is closed (stopped,
    /// output and resume token kept), unless HQ marked it to keep. The chat is told once before.
    /// 0 never closes one. At most 1440.
    #[serde(default = "default_settle_close_minutes")]
    pub settle_close_minutes: u64,

    /// Running sessions that chats started by `hq_ask` may own at once, which
    /// bounds an agent asking HQ to start agents. 0 refuses them. Clamped to 0..=100.
    #[serde(default = "default_max_ask_spawned_sessions")]
    pub max_ask_spawned_sessions: u32,

    /// Directories no session may start in, matched as case-insensitive
    /// substrings of the working directory after `.` and `..` are resolved
    /// (`/clients/acme` also blocks `/home/me/clients/acme/app`). Applies to
    /// `harness_session_spawn`, `work_intake` and resume. Empty by
    /// default. The match is on the path as written, so a symlink into a denied
    /// directory is not caught.
    #[serde(default)]
    pub spawn_cwd_deny: Vec<String>,

    /// When non-empty, a session started through the handoff-scoped MCP key
    /// (`AGENTHQ_HANDOFF_API_KEY`) must have a working directory in or under
    /// one of these absolute paths. Empty leaves that key unrestricted, which
    /// makes it equivalent to shell access on every configured host. A claude.ai connector
    /// may use these and the host's own HQ folder (`Documents/HQ`), never anything else.
    #[serde(default)]
    pub handoff_cwd_allow: Vec<String>,

    /// How agents on the built-in host are confined.
    #[serde(default)]
    pub sandbox: SandboxConfig,

    /// Access profiles a task or spawn can opt into, so HQ can approve a helper's request for
    /// something inside one without asking you. Empty by default: nothing is auto approved.
    #[serde(default)]
    pub grants: crate::grants::GrantsConfig,

    /// Hours a session on the built-in host may sit silent and not working before
    /// the host stops it (it stays resumable, and HQ tells you it ended). 0 keeps
    /// sessions until someone stops them. Applies to sessions started afterwards.
    #[serde(default = "default_idle_reap_hours")]
    pub idle_reap_hours: u64,

    /// How far a team of sessions may grow when launched agents delegate work
    /// to new sessions (`agent_delegate`).
    #[serde(default)]
    pub teams: TeamsConfig,

    /// Which agent HQ starts when a start names none (`harness` omitted or `auto`).
    #[serde(default)]
    pub routing: super::agent_routing::RoutingConfig,

    /// Limits on sessions started outside any team, and the spend gate on starting one.
    #[serde(default)]
    pub spawn_limits: SpawnLimitsConfig,

    /// Which computer a start that names none goes to, when several are paired.
    #[serde(default)]
    pub placement: super::placement::PlacementConfig,

    /// Helpers running at once across every way HQ starts one (terminal sessions, delegated
    /// workers, reviews, stack jobs, the edge coder and in-process sub-agents). One shared
    /// ceiling: a start past it waits for one to finish instead of starting. Default 20,
    /// clamped to 1..=500. The caps in `spawn_limits` and `teams` still apply below it.
    #[serde(default = "default_max_live_helpers")]
    pub max_live_helpers: u32,

    /// Minutes a host with running sessions may go without answering before HQ raises one
    /// "not answering" alert (a laptop that slept, a machine off the network). A notice
    /// follows when it answers again. 0 turns the alert off. Clamped to 1..=1440.
    #[serde(default = "default_unreachable_alert_minutes")]
    pub unreachable_alert_minutes: u64,

    /// Whether `hq host serve` keeps this machine from sleeping while an agent runs on it
    /// (`caffeinate` on macOS, `systemd-inhibit` on Linux). Off by default. A laptop with its
    /// lid closed on battery still sleeps.
    #[serde(default)]
    pub keep_awake: KeepAwake,

    /// Whether `hq host serve` also stays awake while HQ says a job is live on this machine: a
    /// job card the owner approved, or pipeline work (queued builders, reviews, CI watches) that
    /// waits between agents. A lease HQ renews every minute, bounded by the card's end, so it
    /// lets go when the card ends or HQ stops asking. On by default because the card is the
    /// owner's approval for this machine; set false to leave sleep alone. Needs a platform with a
    /// way to stay awake (`caffeinate`, `systemd-inhibit`).
    #[serde(default = "super::default_true")]
    pub hold_for_jobs: bool,

    /// Named command policies (`allow`, `deny`, `otherwise`, `scripts`, `extends`,
    /// `allow_remove`, `deny_remove`). An entry named `builder` or `reviewer` replaces the
    /// built-in one. A coding session gets `builder` and a reviewer `reviewer` unless the
    /// caller names another, or `none`. See `crate::command_policy`.
    #[serde(default)]
    pub command_policies: BTreeMap<String, crate::command_policy::PolicyConfig>,

    /// HQ pushing a helper's branch and opening its pull request. See [`PublishConfig`].
    #[serde(default)]
    pub publish: PublishConfig,

    /// A helper that fails before doing any work moving to the next healthy lane by itself.
    #[serde(default)]
    pub failover: FailoverConfig,
}

/// `agent_host.failover`: what HQ does when a helper stops at a sign-in, quota or sandbox start-up
/// failure having changed nothing. HQ stops it, keeps the brief and the branch, and starts the same
/// work on the next lane of the routing order that is usable and has not already failed, with no
/// question to the owner. It only ever happens when HQ can show the helper changed nothing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailoverConfig {
    /// Off leaves such a failure to the owner, as before.
    #[serde(default = "default_failover_enabled")]
    pub enabled: bool,
    /// Lanes one piece of work may be moved through before HQ gives up and tells the owner.
    /// Clamped to 1..=6 by `max_moves`.
    #[serde(default = "default_failover_max_moves")]
    pub max_moves: u32,
    /// A helper whose screen stands still (`agent_host.stall_minutes`) is spoken to once, and one
    /// stuck at a sign-in, quota or sandbox failure is moved when it did nothing. Off leaves a stall
    /// to the owner at once, as before.
    #[serde(default = "default_failover_enabled")]
    pub on_stall: bool,
}

impl FailoverConfig {
    pub fn max_moves(&self) -> u32 {
        self.max_moves.clamp(1, 6)
    }
}

impl Default for FailoverConfig {
    fn default() -> Self {
        Self {
            enabled: default_failover_enabled(),
            max_moves: default_failover_max_moves(),
            on_stall: default_failover_enabled(),
        }
    }
}

fn default_failover_enabled() -> bool {
    true
}

fn default_failover_max_moves() -> u32 {
    2
}

/// `agent_host.publish`: what a sandboxed helper may ask HQ to publish for it with
/// `harness_session_publish`. HQ does the push and the pull request with the host's own login;
/// the helper never holds a credential.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishConfig {
    /// Off refuses every request.
    #[serde(default = "default_publish_enabled")]
    pub enabled: bool,
    /// `<owner>/<repo>` names HQ opens pull requests for without asking when `ask_first` is on.
    #[serde(default)]
    pub repos: Vec<String>,
    /// Ask the owner once per repository not in `repos` before a helper's first pull request
    /// there (the answer lasts 30 days). Off by default: the host's checks (never the default
    /// branch, never forced, no CI or hook files, nothing shaped like a credential) are the gate.
    #[serde(default)]
    pub ask_first: bool,
    /// Most changed files in one publish. Clamped to 1..=CEILING_PUBLISH_FILES.
    #[serde(default = "default_publish_max_files")]
    pub max_files: u32,
    /// Largest changed file, in bytes, and the most one publish may add up to is this times
    /// `max_files`. Clamped to 1..=CEILING_PUBLISH_BYTES.
    #[serde(default = "default_publish_max_bytes")]
    pub max_bytes: u64,
    /// Publishes one session may make per day. Clamped to 1..=CEILING_PUBLISH_PER_DAY.
    #[serde(default = "default_publish_per_day")]
    pub max_per_session_per_day: u32,
    /// Whether HQ may merge a helper's green pull request, after the owner says yes.
    #[serde(default)]
    pub merge: MergeConfig,
    /// `<owner>/<repo>` names HQ never merges for, whatever `merge.repos` says. A client
    /// repository whose rule is to open pull requests and never merge belongs here.
    #[serde(default)]
    pub never_merge: Vec<String>,
    /// The risk-tiered review a helper's branch gets before HQ pushes it.
    #[serde(default)]
    pub pre_pr_review: PrePrReviewConfig,
    /// Credit HQ as a GitHub contributor on the repositories listed here. Off until set; see
    /// `docs/CONTRIBUTOR_CREDIT.md`.
    #[serde(default)]
    pub contributor: crate::contributor::ContributorConfig,
}

/// `agent_host.publish.pre_pr_review`: a second model reads the branch before the pull request
/// opens, in proportion to its risk. Off by default: it sends the diff to another model or lane.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrePrReviewConfig {
    #[serde(default)]
    pub enabled: bool,
    /// A change of at most this many lines (or one that only touches docs or comments) is read
    /// once by `hq_advise` and starts no helper.
    #[serde(default = "default_tier0_max_lines")]
    pub tier0_max_lines: u32,
    /// Times a helper may be sent back with findings before the owner is asked instead.
    #[serde(default = "default_max_fix_rounds")]
    pub max_fix_rounds: u32,
    /// Refuse the publish when the reviewer says changes are needed. Off records the verdict and
    /// publishes anyway.
    #[serde(default = "default_block_on_changes_needed")]
    pub block_on_changes_needed: bool,
    /// Folders (whole path segments, like `deploy/`) whose changes always count as sensitive.
    /// HQ adds `tasks.verification.tier2_paths` to these when it reads the configuration.
    #[serde(default)]
    pub tier2_paths: Vec<String>,
    /// Require two independent model families on sensitive changes even when claude-total is available.
    #[serde(default)]
    pub tier2_require_two_families: bool,
}

fn default_tier0_max_lines() -> u32 {
    25
}
fn default_max_fix_rounds() -> u32 {
    2
}
fn default_block_on_changes_needed() -> bool {
    true
}

impl Default for PrePrReviewConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            tier0_max_lines: default_tier0_max_lines(),
            max_fix_rounds: default_max_fix_rounds(),
            block_on_changes_needed: default_block_on_changes_needed(),
            tier2_paths: Vec::new(),
            tier2_require_two_families: false,
        }
    }
}

/// `agent_host.publish.merge`: `harness_session_request_merge`. HQ never merges on its own: it
/// asks the owner about one pull request at one commit and merges only on a yes. Off by default,
/// so a stranger's install never merges.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeConfig {
    #[serde(default)]
    pub enabled: bool,
    /// `<owner>/<repo>` names HQ may merge in. Empty means `publish.repos`.
    #[serde(default)]
    pub repos: Vec<String>,
    /// `<owner>/<repo>` names where HQ merges a green pull request of its own pipeline with no
    /// card: an `hq/*` branch whose latest independent review approved, every check green, no
    /// protected path touched (`hq_core::merge_on_green`). Empty, the default, means every merge
    /// waits for the owner's card. Never read from a model's words: only the owner's card or the
    /// config file sets it. `never_merge` still wins.
    #[serde(default)]
    pub on_green: Vec<String>,
    /// Most merges on green in any 24 hours. Clamped to 1..=[`CEILING_ON_GREEN_PER_DAY`]; 5 when unset.
    #[serde(default = "default_on_green_per_day")]
    pub on_green_per_day: u32,
}

pub const CEILING_ON_GREEN_PER_DAY: u32 = 20;

fn default_on_green_per_day() -> u32 {
    5
}

impl Default for MergeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            repos: Vec::new(),
            on_green: Vec::new(),
            on_green_per_day: default_on_green_per_day(),
        }
    }
}

pub const CEILING_PUBLISH_FILES: u32 = 500;
pub const CEILING_PUBLISH_BYTES: u64 = 10 * 1024 * 1024;
pub const CEILING_PUBLISH_PER_DAY: u32 = 50;

fn default_publish_enabled() -> bool {
    true
}
fn default_publish_max_files() -> u32 {
    100
}
fn default_publish_max_bytes() -> u64 {
    1024 * 1024
}
fn default_publish_per_day() -> u32 {
    10
}

impl Default for PublishConfig {
    fn default() -> Self {
        Self {
            enabled: default_publish_enabled(),
            repos: Vec::new(),
            ask_first: false,
            max_files: default_publish_max_files(),
            max_bytes: default_publish_max_bytes(),
            max_per_session_per_day: default_publish_per_day(),
            merge: MergeConfig::default(),
            never_merge: Vec::new(),
            contributor: Default::default(),
            pre_pr_review: PrePrReviewConfig::default(),
        }
    }
}

impl PublishConfig {
    pub fn files(&self) -> u32 {
        self.max_files.clamp(1, CEILING_PUBLISH_FILES)
    }
    pub fn bytes(&self) -> u64 {
        self.max_bytes.clamp(1, CEILING_PUBLISH_BYTES)
    }
    pub fn per_day(&self) -> u32 {
        self.max_per_session_per_day
            .clamp(1, CEILING_PUBLISH_PER_DAY)
    }
    /// Whether `repo` (`owner/name`, any case) is on the allowlist.
    pub fn lists(&self, repo: &str) -> bool {
        self.repos.iter().any(|r| r.eq_ignore_ascii_case(repo))
    }
    /// Whether `repo` may never be merged by HQ.
    pub fn never_merges(&self, repo: &str) -> bool {
        self.never_merge
            .iter()
            .any(|r| r.eq_ignore_ascii_case(repo))
    }
    /// Whether the owner turned on merge on green for `repo`, and nothing forbids it.
    pub fn merges_on_green(&self, repo: &str) -> bool {
        !self.never_merges(repo)
            && self
                .merge
                .on_green
                .iter()
                .any(|r| r.eq_ignore_ascii_case(repo))
    }
    /// Most merges on green in any 24 hours.
    pub fn on_green_per_day(&self) -> u32 {
        self.merge
            .on_green_per_day
            .clamp(1, CEILING_ON_GREEN_PER_DAY)
    }
    /// Whether HQ may ask to merge in `repo`: `merge.repos`, or `repos` when that is empty.
    pub fn merge_lists(&self, repo: &str) -> bool {
        let list = if self.merge.repos.is_empty() {
            &self.repos
        } else {
            &self.merge.repos
        };
        list.iter().any(|r| r.eq_ignore_ascii_case(repo))
    }
}

/// `agent_host.keep_awake`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeepAwake {
    /// The machine sleeps as it normally would.
    #[default]
    Off,
    /// Held awake while at least one agent's process is running.
    WhileSessions,
}

/// Limits on a team: every session reachable through delegation from one root
/// (the session a person or HQ's chat started). Values are clamped on read.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamsConfig {
    /// Levels of delegation below the root (1 makes every delegated session a
    /// leaf). Default 3, clamped to 1..=8.
    #[serde(default = "default_team_max_depth")]
    pub max_depth: u32,
    /// Running sessions in one team, the root included. Default 20 (the helper ceiling), clamped to 2..=400.
    #[serde(default = "default_team_max_live")]
    pub max_live_per_tree: u32,
    /// Running children of one session, so one node cannot take the whole
    /// team. Default 20 (the helper ceiling), clamped to 1..=40.
    #[serde(default = "default_team_max_children")]
    pub max_live_children: u32,
    /// Sessions a team may start per hour, running or ended. Default 30,
    /// clamped to 1..=2400.
    #[serde(default = "default_team_spawns_per_hour")]
    pub max_spawns_per_hour: u32,
    /// Agents (built-in harnesses or `harness_profiles` names) a delegator may
    /// start besides its own kind. Empty keeps every worker on the delegator's
    /// own agent. A profile that runs on another account spends that account's
    /// credit, so list one only when that is intended.
    #[serde(default)]
    pub harnesses: Vec<String>,
    /// Tell a session HQ starts for a person or chat (a team's root) that it may lead a team:
    /// the tools, the limits and how results come back. Default on.
    #[serde(default = "super::default_true")]
    pub brief_roots: bool,
}

/// Upper bound on `max_live_children`, which callers can rely on at compile time.
pub const TEAM_MAX_LIVE_CHILDREN_CEILING: u32 = 40;
/// Ceilings, not defaults: an owner running a large fleet raises the setting, and a stranger's
/// install keeps the small default. Counts of running sessions are bounded by the machine's
/// memory and the model spend, which `agent_host.spawn_limits` and the driver budgets guard.
pub const CEILING_TEAM_DEPTH: u32 = 8;
pub const CEILING_TEAM_LIVE_PER_TREE: u32 = 400;
pub const CEILING_TEAM_SPAWNS_PER_HOUR: u32 = 2400;
pub const CEILING_SPAWN_LIVE_SESSIONS: u32 = 500;
pub const CEILING_LIVE_HELPERS: u32 = 500;
pub const CEILING_SPAWN_PER_HOUR: u32 = 6000;
pub const CEILING_DRIVEN_SESSIONS: u32 = 500;
pub const CEILING_MCP_STARTED_SESSIONS: u32 = 500;
pub const CEILING_ASK_SPAWNED_SESSIONS: u32 = 100;

fn default_team_max_depth() -> u32 {
    3
}
fn default_team_max_live() -> u32 {
    DEFAULT_MAX_LIVE_HELPERS
}
fn default_team_max_children() -> u32 {
    DEFAULT_MAX_LIVE_HELPERS
}
fn default_team_spawns_per_hour() -> u32 {
    30
}

impl Default for TeamsConfig {
    fn default() -> Self {
        Self {
            max_depth: default_team_max_depth(),
            max_live_per_tree: default_team_max_live(),
            max_live_children: default_team_max_children(),
            max_spawns_per_hour: default_team_spawns_per_hour(),
            harnesses: Vec::new(),
            brief_roots: true,
        }
    }
}

impl TeamsConfig {
    pub fn depth_limit(&self) -> i64 {
        i64::from(self.max_depth.clamp(1, CEILING_TEAM_DEPTH))
    }
    pub fn live_per_tree(&self) -> usize {
        self.max_live_per_tree.clamp(2, CEILING_TEAM_LIVE_PER_TREE) as usize
    }
    pub fn live_children(&self) -> usize {
        self.max_live_children
            .clamp(1, TEAM_MAX_LIVE_CHILDREN_CEILING) as usize
    }
    pub fn spawns_per_hour(&self) -> i64 {
        i64::from(
            self.max_spawns_per_hour
                .clamp(1, CEILING_TEAM_SPAWNS_PER_HOUR),
        )
    }
}

/// Limits on `harness_session_spawn` calls that name no team, so a runaway caller cannot start
/// sessions without bound. Values are clamped on read; zero is not allowed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpawnLimitsConfig {
    /// Running sessions started outside a team. Default 20 (the same as `max_live_helpers`), clamped to 1..=500.
    #[serde(default = "default_spawn_max_live")]
    pub max_live_sessions: u32,
    /// Sessions started outside a team per hour, running or ended. Default 60,
    /// clamped to 1..=6000.
    #[serde(default = "default_spawn_per_hour")]
    pub max_spawns_per_hour: u32,
    /// Also refuse a start when a hard-limited global budget is used up. Global budgets leave
    /// harness spend out of their sum, so this is off by default; an `origin:harness` budget
    /// is always checked.
    #[serde(default)]
    pub count_harness_in_global: bool,
    /// Running sessions per harness (lane), keyed by harness name such as `copilot-lean`. A
    /// harness not listed has no cap of its own and only counts toward `max_live_sessions`.
    /// Empty by default. Each value is clamped to 1..=500.
    #[serde(default)]
    pub max_live_per_harness: std::collections::BTreeMap<String, u32>,
    /// Refuse every session start, resume and handoff whose agent draws on the same subscription
    /// as HQ's own brain (GitHub Copilot while the brain runs on it, OpenCode Go likewise). On by
    /// default; off, such an agent is only held back to last place when HQ picks one itself.
    #[serde(default = "default_brain_meter_cap")]
    pub brain_meter_cap: bool,
    /// Hold a start HQ routes itself while the computer it would run on is swamped (see
    /// `busy_load_per_core` and `busy_memory_free_percent`). The work is not refused for good: it
    /// waits like any start that finds no free lane, and goes when the machine eases. Naming a
    /// harness outright is never held. Default on.
    #[serde(default = "super::default_true")]
    pub hold_when_busy: bool,
    /// Busy when the one-minute load per core is at or above this. Default 2.5.
    #[serde(default = "default_busy_load_per_core")]
    pub busy_load_per_core: f64,
    /// Busy when the memory left is at or below this percent of all (or macOS reports critical
    /// memory pressure). Default 7.
    #[serde(default = "default_busy_memory_free_percent")]
    pub busy_memory_free_percent: f64,
}

fn default_busy_load_per_core() -> f64 {
    2.5
}
fn default_busy_memory_free_percent() -> f64 {
    7.0
}

fn default_brain_meter_cap() -> bool {
    true
}

/// The default live-session cap is the helper ceiling's own default, so the older cap never
/// refuses a start the helper ceiling would admit (the team evaluation hit a card at 13).
fn default_spawn_max_live() -> u32 {
    DEFAULT_MAX_LIVE_HELPERS
}
fn default_spawn_per_hour() -> u32 {
    60
}

impl Default for SpawnLimitsConfig {
    fn default() -> Self {
        Self {
            max_live_sessions: default_spawn_max_live(),
            max_spawns_per_hour: default_spawn_per_hour(),
            count_harness_in_global: false,
            max_live_per_harness: Default::default(),
            brain_meter_cap: default_brain_meter_cap(),
            hold_when_busy: true,
            busy_load_per_core: default_busy_load_per_core(),
            busy_memory_free_percent: default_busy_memory_free_percent(),
        }
    }
}

impl SpawnLimitsConfig {
    /// The live-session cap of one harness, when the owner set one.
    pub fn live_for_harness(&self, harness: &str) -> Option<usize> {
        use crate::harness_alias::canonical_name;
        let canon = canonical_name(harness);
        self.max_live_per_harness
            .get(harness)
            .or_else(|| {
                self.max_live_per_harness
                    .iter()
                    .find(|(k, _)| canonical_name(k) == canon)
                    .map(|(_, v)| v)
            })
            .map(|n| (*n).clamp(1, CEILING_SPAWN_LIVE_SESSIONS) as usize)
    }
    pub fn live_sessions(&self) -> usize {
        self.max_live_sessions.clamp(1, CEILING_SPAWN_LIVE_SESSIONS) as usize
    }
    pub fn spawns_per_hour(&self) -> i64 {
        i64::from(self.max_spawns_per_hour.clamp(1, CEILING_SPAWN_PER_HOUR))
    }
}

/// How agents on the built-in host are confined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxMode {
    /// The platform sandbox with a proxy-only network. The default: a launch
    /// fails when it cannot be applied, it never falls back to unsandboxed.
    #[default]
    Process,
    /// No confinement. The agent can read the host's token and reach any network.
    None,
}

/// How tightly the process sandbox confines an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxProfile {
    /// The agent works as you would in a terminal: the whole filesystem to read
    /// and write, the machine's own network, shared temporary directories. What it
    /// cannot reach is HQ itself (the host's tokens, `~/.hq`, other processes'
    /// environments), other accounts' logins (other Claude profiles, other coding
    /// agents), your credential stores unless `hide_credentials` is off, and the few
    /// files your own tools run later (shell startup files, git's global config,
    /// Claude's settings and hooks).
    #[default]
    Open,
    /// Reads under your home limited to a list, writes limited to the project,
    /// caches and the agent's own state, a private `/tmp`, and a network that is a
    /// proxy with a domain allowlist (`allow_domains`). For agents you do not
    /// watch and machines that hold more than you want them to see.
    Strict,
}

/// Sandbox settings for sessions on the built-in host (local or remote).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxConfig {
    #[serde(default)]
    pub mode: SandboxMode,

    /// How tightly `mode: process` confines an agent. `open` (the default) keeps
    /// only HQ's own control plane out of reach; `strict` is the narrow policy
    /// that `allow_domains`, `writable`, `readable` and `loopback_ports` below
    /// shape. An older host that does not know profiles applies `strict`.
    #[serde(default)]
    pub profile: SandboxProfile,

    /// Keep your saved logins out of the agent's reach: `~/.ssh`, `~/.gnupg`, the cloud and
    /// code-host tools' (`~/.aws`, `~/.azure`, `~/.config/gcloud`, `~/.config/gh`, `~/.kube`,
    /// `~/.docker` and the like) and the files package tools keep a token in (`~/.netrc`,
    /// `~/.npmrc`, `~/.git-credentials`, `~/.pypirc`, `~/.cargo/credentials.toml`). A helper that
    /// needs a cloud login asks for that one on a card.
    /// Default true. Only the `open` profile reads this: `strict` always hides them.
    /// Turn it off when agents should push over ssh, use `gh`, `aws` or `kubectl`
    /// as you do; anything a prompt-injected agent can read it can send anywhere.
    #[serde(default = "default_hide_credentials")]
    pub hide_credentials: bool,

    /// Hosts an agent may reach besides `api.anthropic.com` and the HQ MCP
    /// endpoint, as `name` or `name:port` (`*.example.com` allows subdomains).
    /// Denied requests are logged with the host, so add what you see there.
    /// Only the `strict` profile has a proxy to apply this to.
    #[serde(default)]
    pub allow_domains: Vec<String>,

    /// Directories agents may write under besides their project, `~/.claude`
    /// and the temporary directories. Only the `strict` profile limits writes.
    #[serde(default)]
    pub writable: Vec<String>,

    /// Paths under your home directory agents may read besides the built-in
    /// tool and shell configuration locations (a directory such as `~/.nvm`).
    /// Everything else under home is unreadable to them. Only the `strict`
    /// profile limits reads.
    #[serde(default)]
    pub readable: Vec<String>,

    /// Paths one kind of agent may read, keyed by agent (`claude`, `codex`,
    /// `hermes`, ...). Naming a credential directory such as `~/.config/gh`
    /// here lifts its hiding for that agent only, read-only.
    #[serde(default)]
    pub agent_readable: BTreeMap<String, Vec<String>>,

    /// Folders whose code is confidential, as paths or globs (`~/clients/*`). A session whose
    /// working directory lies under one runs under the `strict` profile whatever `profile` says,
    /// so it reaches only `allow_domains` and sees no credentials. Empty by default.
    #[serde(default)]
    pub strict_paths: Vec<String>,

    /// Ports on the agent's own machine it may connect to, such as a local
    /// model server or the adb server. HTTP through the proxy works on every
    /// platform; a direct connection (any protocol) only under macOS.
    #[serde(default)]
    pub loopback_ports: Vec<u16>,
}

/// Longest host name DNS allows.
const MAX_HOST_LEN: usize = 253;

/// Whether `entry` is a usable `allow_domains` entry: a host name or IP address, optionally
/// `*.`-prefixed for subdomains, optionally `:port` (1 to 65535). No scheme, path or spaces.
pub fn valid_allow_domain(entry: &str) -> bool {
    let (host, port) = match entry.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (entry, None),
    };
    if port.is_some_and(|p| !matches!(p.parse::<u16>(), Ok(n) if n > 0)) {
        return false;
    }
    let bare = host.strip_prefix("*.").unwrap_or(host);
    !bare.is_empty()
        && bare.len() <= MAX_HOST_LEN
        && !bare.starts_with(['.', '-'])
        && !bare.ends_with(['.', '-'])
        && !bare.contains("..")
        && bare
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn default_hide_credentials() -> bool {
    true
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            mode: SandboxMode::default(),
            profile: SandboxProfile::default(),
            hide_credentials: default_hide_credentials(),
            allow_domains: Vec::new(),
            writable: Vec::new(),
            readable: Vec::new(),
            agent_readable: BTreeMap::new(),
            strict_paths: Vec::new(),
            loopback_ports: Vec::new(),
        }
    }
}

/// A launcher built on a built-in harness. It inherits that harness's resume,
/// trust and token behaviour and changes only how the CLI is started.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HarnessProfileConfig {
    /// Built-in harness this profile behaves like (`claude-code`, `cursor`, ...).
    pub base: String,

    /// Executable typed into the pane's shell instead of the base CLI, such as a
    /// wrapper script. It has to end up running the base CLI so the host can
    /// recognize the agent. Unset launches the base CLI through the host directly.
    #[serde(default)]
    pub command: Option<String>,

    /// Replaces the base harness's arguments on a fresh spawn. A resume uses the
    /// base harness's resume arguments.
    #[serde(default)]
    pub args: Option<Vec<String>>,

    /// Replaces the base harness's one-shot arguments (a stack specialist's run
    /// for one brief), with `{brief}` standing for the text.
    #[serde(default)]
    pub one_shot_args: Option<Vec<String>>,

    /// `acp` runs the agent over the Agent Client Protocol instead of in a terminal: the host reads
    /// its state from the protocol, and nothing is typed into it. Unset or `pty` keeps the terminal.
    /// Only for bases that have an ACP command (or when `acp_args` names one), and not together
    /// with `command`.
    #[serde(default)]
    pub transport: Option<String>,

    /// Replaces the arguments that start the base CLI's ACP server (`acp`, or `--acp --stdio`).
    #[serde(default)]
    pub acp_args: Option<Vec<String>>,

    /// Gives an ACP agent HQ's MCP connection, with a token of its own for the session, so it can
    /// use HQ's tools (tasks, vault, handing work on). Off unless true. Only with `transport: acp`.
    #[serde(default)]
    pub hq_mcp: Option<bool>,

    /// The model sessions of this profile start on when the caller names none: passed with the
    /// CLI's model flag in a terminal, chosen in the session over ACP. A caller's own `model` wins.
    #[serde(default)]
    pub model: Option<String>,

    /// Lanes to try, in order, when a start of this one fails because the lane is unavailable (a
    /// login that ran out, a quota or rate limit, the agent cap). Each is a profile or built-in
    /// harness name. The reply of the spawn that fell back says which lane failed and why.
    #[serde(default)]
    pub fallback: Vec<String>,

    /// Environment for the pane's shell, and so for the launched CLI.
    #[serde(default)]
    pub env: BTreeMap<String, String>,

    /// How HQ reads this lane's remaining allowance when no built-in reader fits (a private
    /// gateway, say). Optional.
    #[serde(default)]
    pub quota: Option<QuotaCommandConfig>,

    /// Stack tags this lane is good at (`rust`, `ts`, `kotlin`, `python`, `sql`, `docs`). A review
    /// of a diff in those stacks prefers it among lanes with about the same allowance left. Empty
    /// means no opinion; HQ ships no guesses here, the owner's own record (`review_outcomes`) fills
    /// the gap over time. A profile named like a built-in (`codex`) sets it for that agent.
    #[serde(default)]
    pub strengths: Vec<String>,

    /// Whether HQ picks this profile itself, right after its base agent, when it chooses a lane.
    /// Only a profile that runs on a login of its own can be (a Codex profile with `CODEX_HOME`, a
    /// Claude profile with `CLAUDE_CONFIG_DIR`, one with a `quota` command); one that shares its
    /// base's login never is. Unset is `true` for a Codex seat, so a new subscription is used with no
    /// routing list to edit, and `false` for the others, which may be accounts you set up only to
    /// be named. `true` or `false` here overrides that.
    pub auto_route: Option<bool>,

    /// The heaviest work HQ trusts this profile with: `light`, `standard` or `heavy`. It only
    /// orders lanes: light work goes to the lowest ceiling first so the strong subscriptions are
    /// kept for work that needs them, and heavy work puts lanes below its weight last. Unset takes
    /// the built-in guess for the agent the profile is built on (`claude-code` and `codex` heavy,
    /// `pi`, `qwen` and `kimi` light, the rest standard).
    #[serde(default)]
    pub weight: Option<String>,

    /// Whether this lane is paid by the call (an API key, a gateway that bills tokens) instead of a
    /// plan with an allowance. Routing keeps a metered lane behind every lane that costs nothing
    /// extra, so it takes work only when no plan lane can. Unset is `true` when the profile's `env`
    /// carries a non-empty `*_API_KEY`, and `false` otherwise; `true` or `false` here overrides that.
    #[serde(default)]
    pub metered: Option<bool>,
}

/// A command that prints one `LaneQuota` JSON object on stdout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaCommandConfig {
    /// The program and its arguments. Run without a shell.
    pub command: Vec<String>,
    #[serde(default = "default_quota_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_quota_timeout_secs() -> u64 {
    10
}

/// How HQ reaches a remote host: through `ssh` (the default) or the signed TCP gate on a tunnel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostTransport {
    #[default]
    Ssh,
    Tcp,
}

/// One remote machine running HQ's built-in host, reached with `ssh` or the TCP gate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteHostConfig {
    /// `ssh` (default) or `tcp`.
    #[serde(default)]
    pub transport: HostTransport,

    /// `user@address` for ssh, usually a Tailscale address or MagicDNS name. Required for the
    /// `ssh` transport.
    #[serde(default)]
    pub ssh: String,

    /// `address:port` of the host's gate on the tunnel. Required for the `tcp` transport.
    #[serde(default)]
    pub addr: Option<String>,

    /// The `tcp` transport's key for this host. Default: `~/.hq/gate/<name>.key`.
    #[serde(default)]
    pub gate_key_file: Option<String>,

    /// ssh port when the server does not listen on 22.
    #[serde(default)]
    pub port: Option<u16>,

    /// Private key HQ presents. Unset lets ssh choose its defaults.
    #[serde(default)]
    pub identity_file: Option<String>,

    /// Command run after login: `hq host gate`, which gets a method and its
    /// params. A forced-command `authorized_keys` entry ignores this value.
    #[serde(default = "default_gate_command")]
    pub gate_command: String,
}

fn default_idle_reap_hours() -> u64 {
    24
}

fn default_unreachable_alert_minutes() -> u64 {
    5
}

fn default_host() -> String {
    NATIVE_HOST.to_string()
}

fn default_ssh_multiplex() -> bool {
    true
}

fn default_gate_command() -> String {
    "hq host gate".to_string()
}

/// Bounds for `AgentHostConfig::launch_bound_secs`.
pub const MIN_LAUNCH_BOUND_SECS: u64 = 5;
pub const MAX_LAUNCH_BOUND_SECS: u64 = 50;

fn default_launch_bound_secs() -> u64 {
    25
}

fn default_command_timeout_secs() -> u64 {
    30
}

fn default_driver_grace_minutes() -> u64 {
    5
}

fn default_stall_minutes() -> u64 {
    10
}

fn default_driver_checkin_minutes() -> u64 {
    30
}

fn default_host_run_unasked_in_work_folders() -> bool {
    true
}

pub const DEFAULT_DRIVER_NUDGE_BUDGET: u32 = 8;
pub const DEFAULT_DRIVER_NO_PROGRESS_LIMIT: u32 = 3;
/// Twenty, the same as the helper ceiling (`DEFAULT_MAX_LIVE_HELPERS`), so every helper a team
/// runs can be driven and the 21st queues. Each driven session is a full agent turn on the chat
/// model per wake; the nudge budget (default 8 per Drive) and the no-progress stop end a
/// session's Drive long before a day's runaway backstop, and a helper whose lane is out of
/// allowance is held (`session_driver::pace`).
pub const DEFAULT_MAX_DRIVEN_SESSIONS: u32 = 20;
/// A driven session that sat idle or done for three hours has stopped being steered in any
/// useful way; longer than a lunch or a review, shorter than a night.
pub const DEFAULT_DRIVER_IDLE_RELEASE_MINUTES: u64 = 180;
const MAX_DRIVER_IDLE_RELEASE_MINUTES: u64 = 7 * 24 * 60;
/// Follows the helper ceiling: an ask-started session is one the owner's own chat started.
pub const DEFAULT_MAX_ASK_SPAWNED_SESSIONS: u32 = 20;
pub const DEFAULT_DRIVER_KEY_ALLOWANCE: u32 = 40;
/// Half the helper ceiling, not all of it: these are the sessions an outside client (a cloud
/// session, a routine) starts, and the ones that read hostile content.
pub const DEFAULT_MAX_MCP_STARTED_SESSIONS: u32 = 10;
pub const DEFAULT_MAX_FULL_ASKS: u32 = 2;

fn default_driver_key_allowance() -> u32 {
    DEFAULT_DRIVER_KEY_ALLOWANCE
}

fn default_max_mcp_started_sessions() -> u32 {
    DEFAULT_MAX_MCP_STARTED_SESSIONS
}

fn default_max_full_asks() -> u32 {
    DEFAULT_MAX_FULL_ASKS
}

fn default_driver_nudge_budget() -> u32 {
    DEFAULT_DRIVER_NUDGE_BUDGET
}

fn default_driver_no_progress_limit() -> u32 {
    DEFAULT_DRIVER_NO_PROGRESS_LIMIT
}

fn default_settle_pings() -> u32 {
    3
}

fn default_settle_ping_secs() -> u64 {
    30
}

fn default_settle_close_minutes() -> u64 {
    10
}

fn default_driver_idle_release_minutes() -> u64 {
    DEFAULT_DRIVER_IDLE_RELEASE_MINUTES
}

/// Default for `max_live_helpers`, and for `spawn_limits.max_live_sessions` so the two agree.
pub const DEFAULT_MAX_LIVE_HELPERS: u32 = 20;

fn default_max_live_helpers() -> u32 {
    DEFAULT_MAX_LIVE_HELPERS
}

fn default_max_driven_sessions() -> u32 {
    DEFAULT_MAX_DRIVEN_SESSIONS
}

fn default_max_ask_spawned_sessions() -> u32 {
    DEFAULT_MAX_ASK_SPAWNED_SESSIONS
}

impl AgentHostConfig {
    pub fn nudge_budget(&self) -> i64 {
        i64::from(self.driver_nudge_budget.clamp(1, 100))
    }

    pub fn key_allowance(&self) -> i64 {
        i64::from(self.driver_key_allowance.clamp(1, 500))
    }

    pub fn mcp_started_session_cap(&self) -> i64 {
        i64::from(
            self.max_mcp_started_sessions
                .clamp(1, CEILING_MCP_STARTED_SESSIONS),
        )
    }

    /// The shared ceiling of helpers running at once, clamped.
    pub fn live_helper_ceiling(&self) -> i64 {
        i64::from(self.max_live_helpers.clamp(1, CEILING_LIVE_HELPERS))
    }

    pub fn full_ask_cap(&self) -> i64 {
        i64::from(self.max_full_asks.clamp(1, 10))
    }

    pub fn no_progress_limit(&self) -> i64 {
        i64::from(self.driver_no_progress_limit.clamp(2, 20))
    }

    pub fn driven_session_cap(&self) -> i64 {
        i64::from(self.max_driven_sessions.clamp(1, CEILING_DRIVEN_SESSIONS))
    }

    /// How long a driven session may sit idle before it gives up its slot, or `None` when off.
    pub fn driver_idle_release(&self) -> Option<std::time::Duration> {
        (self.driver_idle_release_minutes > 0).then(|| {
            std::time::Duration::from_secs(
                self.driver_idle_release_minutes
                    .min(MAX_DRIVER_IDLE_RELEASE_MINUTES)
                    * 60,
            )
        })
    }

    pub fn ask_spawned_session_cap(&self) -> i64 {
        i64::from(
            self.max_ask_spawned_sessions
                .min(CEILING_ASK_SPAWNED_SESSIONS),
        )
    }

    /// The settle limits for a finished helper: asks in all, seconds between them, and seconds
    /// until the automatic close (0 never).
    pub fn settle(&self) -> (i64, i64, i64) {
        (
            i64::from(self.settle_pings.min(10)),
            self.settle_ping_secs.clamp(10, 600) as i64,
            (self.settle_close_minutes.min(1440) * 60) as i64,
        )
    }

    /// How long a driving chat gets to clear a helper's prompt before the owner is told.
    pub fn driver_grace(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.driver_grace_minutes.min(120) * 60)
    }

    /// How long a helper's screen may stand still before it counts as stuck, or `None` when off.
    pub fn stall_after(&self) -> Option<std::time::Duration> {
        (self.stall_minutes > 0)
            .then(|| std::time::Duration::from_secs(self.stall_minutes.min(1440) * 60))
    }

    /// How long a host may stay silent before the alert, or `None` when the alert is off.
    pub fn unreachable_alert_after(&self) -> Option<std::time::Duration> {
        (self.unreachable_alert_minutes > 0).then(|| {
            std::time::Duration::from_secs(self.unreachable_alert_minutes.clamp(1, 1440) * 60)
        })
    }
}

impl Default for AgentHostConfig {
    fn default() -> Self {
        Self {
            agent_mcp_url: None,
            default_host: default_host(),
            hosts: BTreeMap::new(),
            gate_listen: None,
            gate_allowed_sources: Vec::new(),
            gate_authorized_keys: None,
            ssh_multiplex: default_ssh_multiplex(),
            launch_bound_secs: default_launch_bound_secs(),
            command_timeout_secs: default_command_timeout_secs(),
            harness_profiles: BTreeMap::new(),
            driver_checkin_minutes: default_driver_checkin_minutes(),
            driver_grace_minutes: default_driver_grace_minutes(),
            stall_minutes: default_stall_minutes(),
            unsandboxed: Default::default(),
            autonomy: Default::default(),
            update: Default::default(),
            host_run_unasked_in_work_folders: default_host_run_unasked_in_work_folders(),
            host_run_work_roots: Vec::new(),
            open_hosts: Vec::new(),
            driver_nudge_budget: default_driver_nudge_budget(),
            driver_no_progress_limit: default_driver_no_progress_limit(),
            driver_key_allowance: default_driver_key_allowance(),
            max_mcp_started_sessions: default_max_mcp_started_sessions(),
            max_full_asks: default_max_full_asks(),
            max_driven_sessions: default_max_driven_sessions(),
            driver_idle_release_minutes: default_driver_idle_release_minutes(),
            settle_pings: default_settle_pings(),
            settle_ping_secs: default_settle_ping_secs(),
            settle_close_minutes: default_settle_close_minutes(),
            max_ask_spawned_sessions: default_max_ask_spawned_sessions(),
            spawn_cwd_deny: Vec::new(),
            handoff_cwd_allow: Vec::new(),
            sandbox: SandboxConfig::default(),
            grants: Default::default(),
            idle_reap_hours: default_idle_reap_hours(),
            teams: TeamsConfig::default(),
            routing: Default::default(),
            spawn_limits: SpawnLimitsConfig::default(),
            placement: Default::default(),
            max_live_helpers: default_max_live_helpers(),
            unreachable_alert_minutes: default_unreachable_alert_minutes(),
            keep_awake: KeepAwake::Off,
            hold_for_jobs: true,
            command_policies: BTreeMap::new(),
            publish: PublishConfig::default(),
            failover: FailoverConfig::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pre_pr_review_is_off_with_the_documented_limits() {
        let cfg: PublishConfig = serde_yaml::from_str("{}").unwrap();
        let r = &cfg.pre_pr_review;
        assert!(!r.enabled);
        assert_eq!((r.tier0_max_lines, r.max_fix_rounds), (25, 2));
        assert!(r.block_on_changes_needed);
        let set: PublishConfig =
            serde_yaml::from_str("pre_pr_review:\n  enabled: true\n  tier0_max_lines: 5\n  max_fix_rounds: 1\n  block_on_changes_needed: false\n")
                .unwrap();
        assert!(set.pre_pr_review.enabled && !set.pre_pr_review.block_on_changes_needed);
        assert_eq!(set.pre_pr_review.tier0_max_lines, 5);
    }

    #[test]
    fn an_allow_domain_is_a_host_with_an_optional_wildcard_and_port() {
        for good in [
            "pub.dev",
            "*.example.com",
            "example.com:8443",
            "10.0.0.2:3000",
        ] {
            assert!(valid_allow_domain(good), "{good}");
        }
        for bad in [
            "",
            "https://example.com",
            "example.com/path",
            "exa mple.com",
            "example.com:0",
            "example.com:99999",
            "example.com:",
            "*.",
            "*",
            ".example.com",
            "example..com",
            "a.*.example.com",
            "example.com\nevil.com",
        ] {
            assert!(!valid_allow_domain(bad), "{bad}");
        }
    }

    #[test]
    fn merging_is_off_by_default_and_falls_back_to_the_publish_repos() {
        let cfg: AgentHostConfig = serde_yaml::from_str("{}").unwrap();
        assert!(!cfg.publish.merge.enabled);
        let on: PublishConfig = serde_yaml::from_str(
            "repos: [Acme/Widgets]\nnever_merge: [acme/client]\nmerge: {enabled: true}",
        )
        .unwrap();
        assert!(on.merge_lists("acme/widgets") && !on.merge_lists("acme/other"));
        assert!(on.never_merges("ACME/client"));
        let own: PublishConfig = serde_yaml::from_str(
            "repos: [acme/widgets]\nmerge: {enabled: true, repos: [acme/api]}",
        )
        .unwrap();
        assert!(own.merge_lists("acme/api") && !own.merge_lists("acme/widgets"));
    }

    #[test]
    fn empty_config_runs_everything_on_this_machines_built_in_host() {
        let cfg: AgentHostConfig = serde_yaml::from_str("{}").unwrap();
        assert_eq!(cfg.default_host, NATIVE_HOST);
        assert!(cfg.hosts.is_empty());
        // Drive is HQ's, not a setting: a config that still carries the retired keys loads.
        let _old: AgentHostConfig = serde_yaml::from_str(
            "drive_new_watches: false\ndrive_after_untrusted_reads: false\ndrive_team_workers: false",
        )
        .unwrap();
        assert!(
            cfg.spawn_cwd_deny.is_empty(),
            "nothing is denied unless configured"
        );
        let deny: AgentHostConfig = serde_yaml::from_str("spawn_cwd_deny: [/secret]").unwrap();
        assert_eq!(deny.spawn_cwd_deny, ["/secret"]);
    }

    #[test]
    fn the_gate_is_off_unless_configured_and_hosts_default_to_ssh() {
        let cfg: AgentHostConfig = serde_yaml::from_str("{}").unwrap();
        assert!(cfg.gate_listen.is_none() && cfg.gate_allowed_sources.is_empty());
        let yaml =
            "hosts:\n  a:\n    ssh: me@h\n  b:\n    transport: tcp\n    addr: 10.77.0.2:47801\n";
        let cfg: AgentHostConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.hosts["a"].transport, HostTransport::Ssh);
        assert_eq!(cfg.hosts["b"].transport, HostTransport::Tcp);
        assert_eq!(cfg.hosts["b"].addr.as_deref(), Some("10.77.0.2:47801"));
        assert!(cfg.hosts["b"].ssh.is_empty());
    }

    #[test]
    fn team_limits_have_defaults_and_clamp() {
        let cfg: AgentHostConfig = serde_yaml::from_str("{}").unwrap();
        let t = &cfg.teams;
        assert_eq!(
            (
                t.depth_limit(),
                t.live_per_tree(),
                t.live_children(),
                t.spawns_per_hour()
            ),
            (3, 20, 20, 30)
        );
        assert!(
            t.harnesses.is_empty(),
            "workers run as their delegator by default"
        );
        let wild: AgentHostConfig = serde_yaml::from_str(
            "teams:\n  max_depth: 0\n  max_live_per_tree: 999\n  max_live_children: 999\n  max_spawns_per_hour: 0\n  harnesses: [pi, copilot-lean]",
        )
        .unwrap();
        let t = &wild.teams;
        assert_eq!(
            (
                t.depth_limit(),
                t.live_per_tree(),
                t.live_children(),
                t.spawns_per_hour()
            ),
            (
                1,
                CEILING_TEAM_LIVE_PER_TREE as usize,
                TEAM_MAX_LIVE_CHILDREN_CEILING as usize,
                1
            )
        );
        assert_eq!(t.harnesses, ["pi", "copilot-lean"]);
    }

    #[test]
    fn ssh_multiplex_defaults_on_and_can_be_disabled() {
        let cfg: AgentHostConfig = serde_yaml::from_str("{}").unwrap();
        assert!(cfg.ssh_multiplex);
        let off: AgentHostConfig = serde_yaml::from_str("ssh_multiplex: false").unwrap();
        assert!(!off.ssh_multiplex);
    }

    #[test]
    fn drive_limits_have_defaults_and_clamp() {
        let cfg: AgentHostConfig = serde_yaml::from_str("{}").unwrap();
        assert_eq!(
            (
                cfg.nudge_budget(),
                cfg.no_progress_limit(),
                cfg.driven_session_cap(),
                cfg.ask_spawned_session_cap()
            ),
            (8, 3, 20, 20)
        );
        let wild: AgentHostConfig = serde_yaml::from_str(
            "driver_nudge_budget: 0\ndriver_no_progress_limit: 1\nmax_driven_sessions: 0\nmax_ask_spawned_sessions: 999",
        )
        .unwrap();
        assert_eq!(
            (
                wild.nudge_budget(),
                wild.no_progress_limit(),
                wild.driven_session_cap(),
                wild.ask_spawned_session_cap()
            ),
            (1, 2, 1, CEILING_ASK_SPAWNED_SESSIONS as i64)
        );
        assert_eq!(
            (
                cfg.key_allowance(),
                cfg.mcp_started_session_cap(),
                cfg.full_ask_cap()
            ),
            (40, 10, 2)
        );
        let wild2: AgentHostConfig = serde_yaml::from_str(
            "driver_key_allowance: 0\nmax_mcp_started_sessions: 0\nmax_full_asks: 99",
        )
        .unwrap();
        assert_eq!(
            (
                wild2.key_allowance(),
                wild2.mcp_started_session_cap(),
                wild2.full_ask_cap()
            ),
            (1, 1, 10)
        );
        let huge: AgentHostConfig = serde_yaml::from_str("driver_nudge_budget: 5000").unwrap();
        assert_eq!(huge.nudge_budget(), 100);
    }

    #[test]
    fn spawn_limits_default_and_clamp() {
        let d = AgentHostConfig::default().spawn_limits;
        assert_eq!((d.live_sessions(), d.spawns_per_hour()), (20, 60));
        assert!(!d.count_harness_in_global);
        let wild: AgentHostConfig = serde_yaml::from_str(
            "spawn_limits:\n  max_live_sessions: 0\n  max_spawns_per_hour: 99999",
        )
        .unwrap();
        let l = &wild.spawn_limits;
        assert_eq!(
            (l.live_sessions(), l.spawns_per_hour()),
            (1, CEILING_SPAWN_PER_HOUR as i64)
        );
    }

    #[test]
    fn the_live_session_cap_is_never_below_the_helper_ceiling_by_default() {
        let d = AgentHostConfig::default();
        assert_eq!(
            d.spawn_limits.live_sessions() as i64,
            d.live_helper_ceiling()
        );
        // A config that names only some keys keeps the aligned default.
        let partial: AgentHostConfig =
            serde_yaml::from_str("spawn_limits:\n  max_spawns_per_hour: 30").unwrap();
        assert_eq!(partial.spawn_limits.live_sessions(), 20);
    }

    #[test]
    fn live_helper_ceiling_defaults_to_twenty_and_clamps() {
        assert_eq!(AgentHostConfig::default().live_helper_ceiling(), 20);
        let low: AgentHostConfig = serde_yaml::from_str("max_live_helpers: 0").unwrap();
        let high: AgentHostConfig = serde_yaml::from_str("max_live_helpers: 99999").unwrap();
        assert_eq!(
            (low.live_helper_ceiling(), high.live_helper_ceiling()),
            (1, i64::from(CEILING_LIVE_HELPERS))
        );
    }

    #[test]
    fn remote_host_takes_gate_default() {
        let cfg: AgentHostConfig =
            serde_yaml::from_str("hosts:\n  laptop:\n    ssh: me@100.64.0.1\n").unwrap();
        let laptop = &cfg.hosts["laptop"];
        assert_eq!(laptop.ssh, "me@100.64.0.1");
        assert_eq!(laptop.gate_command, "hq host gate");
        assert!(laptop.identity_file.is_none());
    }

    #[test]
    fn keys_from_the_retired_setup_are_ignored() {
        let cfg: AgentHostConfig = serde_yaml::from_str(
            "binary: old\nsession: hq\nhosts:\n  laptop:\n    kind: old\n    ssh: me@100.64.0.1\n    session: x\n",
        )
        .unwrap();
        assert_eq!(cfg.hosts["laptop"].ssh, "me@100.64.0.1");
        assert_eq!(cfg.hosts["laptop"].gate_command, "hq host gate");
    }

    #[test]
    fn the_desktop_terminals_host_is_never_taken_for_the_machines() {
        let hq = std::path::Path::new("/home/user/.hq");
        let from = |set: &str| host_dir_from(Some(set.into()), hq);
        let machine = hq.join("run").join("host");
        assert_eq!(from("/home/user/.hq/desktop/terminals"), machine);
        assert_eq!(from("/home/user/.hq/desktop/terminals/"), machine);
        assert_eq!(from(""), machine);
        assert_eq!(host_dir_from(None, hq), machine);
        assert_eq!(
            from("/elsewhere/host"),
            std::path::Path::new("/elsewhere/host")
        );
    }

    #[test]
    fn a_profile_needs_only_its_base() {
        let cfg: AgentHostConfig = serde_yaml::from_str(
            "harness_profiles:\n  wrapped:\n    base: claude-code\n    command: my-wrapper\n    env:\n      A: b\n",
        )
        .unwrap();
        let profile = &cfg.harness_profiles["wrapped"];
        assert_eq!(profile.base, "claude-code");
        assert_eq!(profile.command.as_deref(), Some("my-wrapper"));
        assert!(profile.args.is_none());
        assert_eq!(profile.env["A"], "b");
    }
}
