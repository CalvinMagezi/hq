//! `host.ops_look` and `host.ops_apply`: the fixed things HQ can do to fix this machine.
//!
//! A look says which of HQ's own services run here, which processes HQ started are still running,
//! and whether the machine can sleep or restart and still be reached afterwards. It runs fixed
//! argument lists, reads no caller text and changes nothing, so it needs no approval.
//!
//! An apply does one [`Op`] the owner approved on a card: restart one of HQ's own services, stop
//! processes HQ started, sleep, or restart. The host works the list out again at that moment and
//! acts only on an id that is still on it. Nothing a caller sends becomes a command line, a unit
//! name or a signal target on its own. Program names are the only thing said about a process.

pub(crate) mod follow;
mod power;
mod procs;
mod services;
mod system;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use hq_core::machine_ops::{Op, OpResult, OpsLook, OpsReport, Outcome, SCHEMA};
use serde_json::{Value, json};

use crate::host::Host;
use crate::proto::ErrorBody;

pub(crate) use procs::Raw;
pub(crate) use system::{Real, STARTED_BY_ENV};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Platform {
    Mac,
    Linux,
    Other,
}

impl Platform {
    fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else {
            Self::Other
        }
    }
}

/// What a fixed command answered.
pub(crate) struct Ran {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// The machine, as this module sees it. [`Real`] is this computer; a test supplies its own.
pub(crate) trait Machine {
    fn run(&self, argv: &[&str]) -> Result<Ran, String>;
    /// Runs `argv` a moment from now, after the reply has left: it may cut the connection.
    fn later(&self, argv: Vec<String>);
    /// Has this host become the build on disk, after the reply. One that cannot do that ends, for
    /// its service manager to start again.
    fn restart_host(&self);
    /// Whether this host can become the build on disk without anything starting it again.
    fn host_reloads(&self) -> bool;
    fn processes(&self) -> Vec<Raw>;
    /// Whether the process that started at `start` is still running under `pid`.
    fn alive(&self, pid: u32, start: u64) -> bool;
    fn signal(&self, pid: u32, force: bool) -> Result<(), String>;
}

/// A helper's pane: its name and the process at its root.
pub(crate) struct PaneProc {
    pub name: String,
    pub pid: u32,
}

/// What a look and an apply need to know about the machine right now.
pub(crate) struct Env {
    pub platform: Platform,
    pub home: PathBuf,
    pub user: String,
    pub uid: u32,
    pub self_pid: u32,
    /// The folder that holds HQ's checkouts.
    pub worktrees: PathBuf,
    pub panes: Vec<PaneProc>,
    /// Helpers working or waiting for an answer, and commands running.
    pub busy: u32,
}

fn error(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

impl Env {
    fn of_host(host: &Host, busy: u32) -> Result<Self, ErrorBody> {
        let home = crate::workspace::home_dir()
            .ok_or_else(|| error("no_home", "this machine has no home folder"))?;
        let root = crate::workspace::workspace_root()
            .map_err(|e| error("workspace_unavailable", format!("no HQ folder: {e}")))?;
        let worktrees = root.join(crate::worktree::WORKTREES_DIR);
        Ok(Self {
            platform: Platform::current(),
            home,
            user: std::env::var("USER").unwrap_or_default(),
            uid: nix::unistd::geteuid().as_raw(),
            self_pid: std::process::id(),
            worktrees: worktrees.canonicalize().unwrap_or(worktrees),
            panes: host
                .list()
                .into_iter()
                .filter_map(|p| {
                    Some(PaneProc {
                        name: p.name,
                        pid: p.pid?,
                    })
                })
                .collect(),
            busy,
        })
    }
}

pub(crate) fn look(env: &Env, machine: &dyn Machine) -> OpsLook {
    let found = services::discover(env, machine);
    let services = services::view(env, machine, &found);
    let mut processes = procs::mine(env, &found, machine.processes());
    let left_out = processes
        .len()
        .saturating_sub(hq_core::machine_ops::MAX_PROCESSES);
    processes.truncate(hq_core::machine_ops::MAX_PROCESSES);
    OpsLook {
        schema: SCHEMA,
        taken_at: chrono::Utc::now().timestamp(),
        services,
        processes,
        processes_left_out: u32::try_from(left_out).unwrap_or(u32::MAX),
        power: power::gates(env, &found, machine),
        helpers_busy: env.busy,
    }
}

pub(crate) fn apply(env: &Env, machine: &dyn Machine, op: &Op) -> OpsReport {
    let found = services::discover(env, machine);
    let results = match op {
        Op::RestartService {
            service,
            even_if_busy,
        } => vec![services::restart(
            env,
            machine,
            &found,
            service,
            *even_if_busy,
        )],
        Op::StopProcesses { ids } => procs::stop(env, machine, &found, ids),
        Op::Sleep {} => vec![power::sleep(env, &found, machine)],
        Op::RestartComputer {
            even_if_busy,
            ok_if_it_stays_off,
        } => vec![power::restart(
            env,
            &found,
            machine,
            *even_if_busy,
            *ok_if_it_stays_off,
        )],
    };
    OpsReport {
        schema: SCHEMA,
        results,
    }
}

fn result(id: impl Into<String>, outcome: Outcome, why: impl Into<String>) -> OpResult {
    OpResult {
        id: id.into(),
        outcome,
        why: why.into(),
    }
}

/// Why something that would cut helpers off is refused, or `None`.
fn busy_refusal(env: &Env, even_if_busy: bool) -> Option<String> {
    (env.busy > 0 && !even_if_busy).then(|| {
        format!(
            "{} helper(s) are working or waiting for an answer here and this would cut them off. Wait for them, stop them, or say to do it anyway",
            env.busy
        )
    })
}

/// Brings the other HQ services on this computer onto the host's build ([`follow`]).
pub(crate) fn follow_host(host: &follow::Host<'_>, dir: &Path) {
    let Some(home) = crate::workspace::home_dir() else {
        return;
    };
    let env = Env {
        platform: Platform::current(),
        home,
        user: String::new(),
        uid: nix::unistd::geteuid().as_raw(),
        self_pid: std::process::id(),
        worktrees: PathBuf::new(),
        panes: Vec::new(),
        busy: 0,
    };
    let machine = Real::for_services(&|| {});
    for f in follow::follow(&env, &machine, host, dir) {
        eprintln!(
            "hq host: after the update, {}: {} {}",
            f.service, f.did, f.why
        );
    }
}

/// The two host methods. An apply is refused on a locked-down host, like every act on the machine.
/// `restart_host` is called when this host itself is to be restarted, once the reply has gone.
pub(crate) fn call(
    host: &Host,
    method: &str,
    params: &Value,
    busy: u32,
    reload: Option<&Path>,
    restart_host: &dyn Fn(),
) -> Result<Value, ErrorBody> {
    let encode = |e: serde_json::Error| error("internal", format!("encoding the reply: {e}"));
    match method {
        "host.ops_look" => {
            let env = Env::of_host(host, busy)?;
            let machine = Real::new(host, reload, restart_host);
            serde_json::to_value(look(&env, &machine)).map_err(encode)
        }
        "host.ops_apply" => {
            if let Some(lock) = host.lockdown_status() {
                return Err(error(
                    "locked_down",
                    format!(
                        "this host is locked down ({}); nothing changes until it is unlocked there",
                        lock.reason
                    ),
                ));
            }
            let op: Op = serde_json::from_value(params.clone())
                .map_err(|e| error("invalid_params", e.to_string()))?;
            if let Op::StopProcesses { ids } = &op
                && (ids.is_empty() || ids.len() > hq_core::machine_ops::MAX_STOP)
            {
                return Err(error(
                    "invalid_params",
                    format!("give between 1 and {} ids", hq_core::machine_ops::MAX_STOP),
                ));
            }
            let env = Env::of_host(host, busy)?;
            let machine = Real::new(host, reload, restart_host);
            Ok(json!(apply(&env, &machine, &op)))
        }
        other => Err(error("unknown_method", format!("no method {other:?}"))),
    }
}
