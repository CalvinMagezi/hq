//! Built-in host for long-lived coding agents: it runs each agent in a
//! pseudo-terminal, keeps an emulated screen and scrollback for reading, and
//! accepts typed input. See docs/provenance/herdr.md for how work adapted from
//! herdr is recorded.

// The host runs coding agents in terminals and talks over Unix sockets, so it exists on Unix
// only. On other platforms (HQ Lite on Windows) the crate keeps just the small pure helpers other
// crates call, and the rest is a plain "not available" at their call sites.
pub mod browser_approval;
pub mod browser_policy;
pub mod chrome_bridge;
mod file_facts;
mod names;
pub mod presence;
pub mod space_claims;
pub mod space_events;
#[cfg(unix)]
mod spawn_params;
mod turn_record;
pub use file_facts::{FileFact, FileState, MAX_HASHED_BYTES, MAX_PATHS as MAX_FILE_FACT_PATHS};
pub use names::{DESK_OPENED_PREFIX, TERMINAL_PREFIX, check_folder_name, is_terminal_name};
pub use session_mcp::{
    OPENCODE_CONFIG_ENV, SESSION_FILE_ENV, SESSION_MCP_SERVER, SESSION_TOKEN_ENV, SESSION_URL_ENV,
    SessionMcp, codex_flags, endpoint_in, opencode_config, session_mcp, supports_session_mcp,
};
pub use turn_record::{ChangedFile, MAX_FILES as MAX_CHANGED_FILES, PlanProgress, TurnChanges};

#[cfg(unix)]
mod acp_pane;
#[cfg(unix)]
pub mod attach;
#[cfg(unix)]
mod attached;
#[cfg(unix)]
mod awake;
#[cfg(unix)]
mod browser;
#[cfg(unix)]
pub mod browser_link;
#[cfg(unix)]
mod chrome_install;
#[cfg(unix)]
mod chrome_profiles;
#[cfg(unix)]
mod coder_jobs;
#[cfg(unix)]
pub use chrome_profiles::{
    ChromeProfile, ProfileExtension, chrome_data_dir, chrome_profile_of, chrome_profiles,
    default_user_data_dir,
};
#[cfg(unix)]
mod meet_journal;
#[cfg(unix)]
pub use chrome_install::{
    InstallPlan, InstallReport, default_hosts_dir, embedded_version as chrome_extension_version,
    extension_id as chrome_extension_id, install as install_chrome_host,
    refresh_extension as refresh_chrome_extension,
};
#[cfg(unix)]
mod claude_trust;
#[cfg(unix)]
mod client;
#[cfg(unix)]
mod cloud_login;
#[cfg(unix)]
mod desk;
#[cfg(unix)]
mod desk_mods;
#[cfg(unix)]
mod desk_term;
#[cfg(unix)]
mod detect;
#[cfg(unix)]
mod e2e_lanes;
#[cfg(unix)]
pub use e2e_lanes::Lanes;
#[cfg(unix)]
pub use e2e_lanes::call as lanes_in_this_program;
#[cfg(unix)]
mod egress;
#[cfg(unix)]
mod emu;
#[cfg(unix)]
mod env;
#[cfg(unix)]
mod error;
#[cfg(unix)]
mod events;
#[cfg(unix)]
mod exe_stamp;
#[cfg(unix)]
mod exec;
#[cfg(unix)]
mod files;
#[cfg(unix)]
mod gate;
#[cfg(unix)]
mod git_includes;
#[cfg(unix)]
mod git_wall;
#[cfg(unix)]
mod guarded_files;
#[cfg(unix)]
pub mod handoff;
#[cfg(unix)]
mod hooks;
#[cfg(unix)]
mod host;
#[cfg(unix)]
mod host_git;
#[cfg(unix)]
mod specs;
#[cfg(unix)]
mod tool_run;
#[cfg(unix)]
mod tty;
/// Git with every program a repository can name pinned off, for code outside any sandbox.
#[cfg(unix)]
pub use git_wall::{Guarded, guard_git};
#[cfg(unix)]
pub use host_git::{for_push as hardened_git_for_push, gh_in, hardened as hardened_git};
#[cfg(unix)]
pub mod browser_logins;
#[cfg(unix)]
mod clean;
#[cfg(unix)]
mod credential_intake;
#[cfg(unix)]
mod facts;
/// This machine's own facts now (cached a few seconds), with no host account attached. A phone hub
/// reads its own disk, memory, load and uptime this way: it runs no terminal host to ask.
#[cfg(unix)]
pub fn own_facts() -> hq_core::machine_facts::MachineFacts {
    facts::read(None)
}
#[cfg(unix)]
mod integrate;
pub mod isolation;
#[cfg(unix)]
mod keys;
#[cfg(unix)]
mod linked_git;
#[cfg(unix)]
mod load;
#[cfg(unix)]
mod lockdown;
#[cfg(unix)]
mod merge;
#[cfg(unix)]
mod ops;
#[cfg(unix)]
mod owner_files;
#[cfg(unix)]
mod pane;
#[cfg(unix)]
mod phone_adb;
pub mod phone_allow;
#[cfg(unix)]
mod planted;
#[cfg(unix)]
mod programs;
mod proto;
#[cfg(unix)]
mod proxy_env;
#[cfg(unix)]
mod publish;
#[cfg(unix)]
mod screen_phone;
#[cfg(unix)]
mod screen_phone_pair;
#[cfg(unix)]
mod screen_phone_unlock;
#[cfg(unix)]
mod screen_state;
#[cfg(unix)]
pub use publish::check_outgoing;
#[cfg(unix)]
mod quota;
#[cfg(unix)]
mod relay;
#[cfg(unix)]
mod report;
#[cfg(unix)]
mod restore;
#[cfg(unix)]
mod sandbox;
#[cfg(unix)]
mod sandbox_accounts;
#[cfg(unix)]
pub use screen_phone_unlock::{forget_phone_pin, store_phone_pin};
#[cfg(unix)]
pub mod secret_targets;
#[cfg(unix)]
pub mod secrets;
#[cfg(unix)]
mod server;
mod session_mcp;
#[cfg(unix)]
mod state;
#[cfg(unix)]
mod term_fence;
#[cfg(unix)]
pub mod terminal;
#[cfg(unix)]
mod token;
#[cfg(unix)]
mod trust;
#[cfg(unix)]
pub mod turn_changes;
#[cfg(unix)]
pub mod update;
pub mod usage;
#[cfg(unix)]
mod workspace;
#[cfg(unix)]
mod worktree;
#[cfg(unix)]
mod worktree_copy;
#[cfg(unix)]
mod worktree_leftovers;

#[cfg(unix)]
pub use awake::{AwakeBook, HOLD_LEASE_SECS, Hold, KeepAwake, assertion_command};
#[cfg(unix)]
pub use client::{Attach, AttachReader, AttachWriter, Client, ClientError};
#[cfg(unix)]
pub use detect::{
    AgentState, AnswerMethod, Detection, Detector, Dialog, DialogKind, DialogOption,
    ENGINE_VERSION, Input as DetectInput, MAX_DIALOG_BYTES, OverrideReport,
};
#[cfg(unix)]
pub use egress::{Decision, Egress, Rule, Verdict, decide as decide_egress, is_private};
#[cfg(unix)]
pub use emu::{Emulator, Row, VtEmulator};
#[cfg(unix)]
pub use env::pane_env;
#[cfg(unix)]
pub use error::HostError;
#[cfg(unix)]
pub use events::{Event, EventKind, EventLog, Poll};
#[cfg(unix)]
pub use gate::{
    Denied, GATE_DENIED_EXIT, MAX_GATE_INPUT, forward as gate_forward,
    parse_request as gate_parse_request,
};
#[cfg(unix)]
pub use hooks::{
    claude_mcp_config, claude_mcp_config_path, claude_settings, report_params, session_mcp_env,
    session_mcp_flags, write_claude_mcp_config, write_claude_settings, write_mcp_config,
};
#[cfg(unix)]
pub use host::handoff::AdoptReport;
#[cfg(unix)]
pub use host::{
    AcpFacts, Answered, AwaitingInfo, BurstLimit, Host, McpEndpoint, PANE_TOKEN_ENV, PaneInfo,
    PaneStatus, RUN_DIR_ENV, ReadSource, RestoreReport, SpawnSpec, Transport, valid_name,
};
/// See [`hq_screen::hold_reachable`].
#[cfg(unix)]
pub use hq_screen::hold_reachable as hold_screen_reachable;
/// See [`hq_screen::serve_windows_link`] and [`hq_screen::ensure_link_file`].
#[cfg(unix)]
pub use hq_screen::{ensure_link_file, serve_windows_link};
#[cfg(unix)]
pub use keys::encode_key;
#[cfg(unix)]
pub use lockdown::{
    Lockdown, clear as clear_lockdown, engage as engage_lockdown, lockdown_path,
    read as read_lockdown,
};
#[cfg(unix)]
pub use merge::{Report as MergeReport, Request as MergeRequest, merge as merge_pull_request};
// The chat side splits a file into pieces on any system, also one that cannot be a host itself.
pub use proto::{MAX_FILE_BYTES, MAX_PIECE_BYTES};
#[cfg(unix)]
pub use proto::{MAX_LINE_BYTES, PROTOCOL_VERSION, Request, Response};
#[cfg(unix)]
pub use publish::{
    Report as PublishReport, Request as PublishRequest, publish as publish_worktree,
};
#[cfg(unix)]
pub use relay::{run_relay, sandbox_init};
#[cfg(unix)]
pub use report::{STALE_WORKING_AFTER, combine as combine_state, state_for};
#[cfg(unix)]
pub use sandbox::{
    Allow, HqPaths, Mode as SandboxMode, Profile as SandboxProfile, SandboxSpec,
    VAULT_READONLY_DIRS,
};
#[cfg(unix)]
pub use server::{
    Limits, McpUrlFix, Server, StopHandle, agent_socket_path, running_build, set_build_sha,
    set_build_version, socket_path,
};
#[cfg(unix)]
pub use token::{load_or_create as load_or_create_token, token_path};
#[cfg(unix)]
pub use turn_changes::Gauge;
pub use usage::{DEFAULT_USAGE_LIMIT, MAX_USAGE_LIMIT, UsageCursor, UsageDelta, UsageDeltasReply};
#[cfg(unix)]
pub use workspace::{
    describe as describe_workspace, ensure_workspace, list_dirs, make_dir, on_wsl, resolve_inside,
    workspace_root,
};
#[cfg(unix)]
pub use worktree::{
    Base as WorktreeBase, Head, Removed as WorktreeRemoved, Status as WorktreeStatus,
    WORKTREES_DIR, Worktree, WorktreeError, add as add_worktree, head as git_head,
    remove as remove_worktree, status as worktree_status,
};
#[cfg(unix)]
pub use worktree_copy::{
    DEFAULT_INCLUDE_FILE as DEFAULT_WORKTREE_INCLUDE_FILE, INCLUDE_FILE as WORKTREE_INCLUDE_FILE,
};

/// Set to `1` in the environment of `hq host serve` to keep it from opening the TCP gate the
/// config names. The desktop app's own terminal host sets it: the gate belongs to the machine's
/// helper host, and a second host asking for the same port either fails to start or takes the
/// port from the real one. Such a host leaves the bridge to Chrome alone too. An environment variable, so an older `hq` ignores it.
pub const NO_GATE_ENV: &str = "HQ_HOST_NO_GATE";
