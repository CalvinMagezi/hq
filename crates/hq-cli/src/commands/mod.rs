pub mod adoption;
pub mod agents;
pub mod approvals;
pub mod audit;
pub mod browser_login;
pub mod chat;
pub mod chatgpt;
pub mod chrome;
pub mod chrome_bridge;
pub mod clean;
pub mod code_worker;
pub mod config;
pub mod content;
pub mod copilot;
pub mod copilot_signin;
pub mod cursor_mcp_config;
pub mod daemon;
pub mod decide;
pub mod decisions;
pub mod doctor;
#[cfg(unix)]
pub mod doctor_screen;
pub mod e2e_worker;
pub mod edge;
pub mod egress;
pub mod env;
pub mod focus;
pub mod health;
#[cfg(unix)]
pub mod host;
#[cfg(unix)]
pub mod host_hello;
#[cfg(unix)]
pub mod host_install;
#[cfg(unix)]
pub mod host_update;
#[cfg(unix)]
mod host_windows_screen;
pub mod inbox;
pub mod machines;
pub mod model_probe;
pub mod reminders;
/// Off Unix there is no coding-agent host; the command exists so `hq host` can say so.
#[cfg(not(unix))]
pub mod host {
    use anyhow::{Result, bail};
    use std::path::PathBuf;

    pub struct HostArgs {
        pub sub: String,
        pub arg: Option<String>,
        pub addr: Option<String>,
        pub dir: Option<PathBuf>,
        pub allow_unsandboxed: bool,
        pub max_agents: Option<usize>,
        pub max_starts: Option<usize>,
        pub key: Option<String>,
        pub gate_key: Option<String>,
        pub from: Option<String>,
        pub port: Option<u16>,
        pub unix: Option<PathBuf>,
        pub rest: Vec<String>,
    }

    pub async fn run(_args: HostArgs) -> Result<()> {
        bail!(
            "the coding-agent host runs on Linux, macOS and WSL2, not in native Windows (HQ Lite). \
             Use Full HQ in WSL2 for coding agents."
        )
    }
}
pub mod backup;
pub mod backup_circle;
pub mod backup_pull;
#[cfg(all(unix, feature = "bridge"))]
pub mod bridge;
mod bridge_carried;
#[cfg(all(unix, feature = "bridge"))]
pub mod bridge_control;
#[cfg(all(unix, feature = "bridge"))]
pub mod bridge_doctor;
#[cfg(all(unix, feature = "bridge"))]
mod bridge_edge_apps;
#[cfg(all(unix, feature = "bridge"))]
mod bridge_input;
#[cfg(all(unix, feature = "bridge"))]
mod bridge_port;
#[cfg(all(unix, feature = "bridge"))]
pub mod bridge_setup;
#[cfg(all(unix, feature = "bridge"))]
pub mod bridge_standby;
#[cfg(all(unix, feature = "bridge"))]
mod bridge_windows;
#[cfg(all(unix, feature = "bridge"))]
pub mod claude;
pub mod connector;
pub mod github;
pub mod install;
#[cfg(all(unix, feature = "bridge"))]
pub mod join;
pub mod kill;
pub mod lite;
pub mod logs;
pub mod mailbox;
pub mod mcp;
pub mod mcp_relay;
pub mod mcp_serve;
pub mod memory;
pub mod models;
pub mod net;
#[cfg(all(unix, feature = "tunnel"))]
pub mod net_tunnel;
pub mod notify_restart;
pub mod onboard;
pub mod onboard_import;
pub mod pair;
#[cfg(all(unix, feature = "bridge"))]
pub mod phone;
pub mod principal;
pub mod processes;
pub mod profile;
#[cfg(all(unix, feature = "bridge"))]
pub mod provision;
pub mod ps;
pub mod queue;
pub mod restart;
pub mod search;
#[cfg(unix)]
pub mod self_apply;
pub mod send;
pub mod space;
pub mod storage_doctor;
pub mod web;
#[cfg(not(unix))]
pub mod self_apply {
    use anyhow::{Result, bail};
    use hq_core::config::HqConfig;

    pub async fn run(_config: &HqConfig, _run_id: i64) -> Result<()> {
        bail!("self-apply is not available on Windows")
    }
}
pub mod agent_skill;
pub mod finance;
pub mod grants;
pub mod lock;
pub mod lockbox;
#[cfg(unix)]
pub mod lockbox_run;
pub mod quota;
pub mod rules;
pub mod scorecard;
pub mod service;
pub mod sessions;
pub mod sessions_watch;
pub mod shortcuts;
pub mod skills;
pub mod skills_evidence;
pub mod stack;
pub mod start;
pub mod status;
pub mod stop;
pub mod stop_everything;
pub mod suite;
pub mod task;
pub mod task_job;
pub mod tasks;
pub mod tiny;
pub mod tools;
pub mod trust;
pub mod update;
pub mod usage;
pub mod vault;
pub mod vault_freshness;
pub mod vault_health;
pub mod vault_import;
pub mod vault_score;
pub mod verify;

/// A moment on this machine's own clock, the way every command prints one.
pub(crate) fn own_clock<Tz: chrono::TimeZone>(at: &chrono::DateTime<Tz>) -> String {
    at.with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// [`own_clock`] for a stored count of seconds; the bare number when it is no date.
pub(crate) fn own_clock_secs(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map_or_else(|| at.to_string(), |t| own_clock(&t))
}

/// How a command ends after printing its list of words. Asked for (nothing typed, or "help") that
/// is the answer; a word it does not know is a mistake, so a script or a typo does not pass for
/// work done.
pub(crate) fn unknown_unless_help(word: &str) -> anyhow::Result<()> {
    if matches!(word, "" | "help") {
        return Ok(());
    }
    anyhow::bail!("'{word}' is not one of them")
}

#[cfg(test)]
mod tests {
    use super::unknown_unless_help;

    #[test]
    fn only_asking_for_the_list_counts_as_success() {
        assert!(unknown_unless_help("").is_ok());
        assert!(unknown_unless_help("help").is_ok());
        assert!(unknown_unless_help("instal").is_err());
    }
}
