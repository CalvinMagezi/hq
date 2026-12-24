//! The processes HQ started that are still running here, and stopping them.
//!
//! HQ started a process when it runs under a helper's pane, or when it still carries the mark
//! the host puts in the environment of everything it starts (a server a helper left running after
//! it ended). Nothing else is listed, so nothing else can be stopped: not the owner's own
//! programs, not HQ's services, not this host, and not the helper itself (ending a helper is
//! `agent.kill`'s job).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use hq_core::machine_ops::{
    FROM_A_COMMAND, OpResult, Outcome, Proc, id_name, parse_proc_id, proc_id,
};

use super::services::Found;
use super::{Env, Machine, result};

/// Programs that only wrap a helper: under a live pane they are the helper, not its work.
const WRAPPERS: &[&str] = &["bwrap", "sandbox-exec", "hq"];
const MAX_DEPTH: usize = 64;
/// How long a process gets to end by itself before it is forced.
const TERM_WAIT: Duration = Duration::from_secs(3);
const KILL_WAIT: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(100);

/// One process as the machine lists it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Raw {
    pub pid: u32,
    pub ppid: u32,
    pub uid: u32,
    /// Tells two processes that had the same number apart.
    pub start: u64,
    /// The program name.
    pub name: String,
    pub memory_bytes: u64,
    pub cpu_percent: f32,
    pub age_secs: u64,
    /// Its environment says HQ started it.
    pub marked: bool,
    pub cwd: Option<PathBuf>,
}

enum Owner<'a> {
    /// Running under this helper's pane.
    Pane(&'a str),
    /// A command this host is running now (an approved `host.exec`).
    Command,
    /// Marked, and under nothing HQ still runs.
    LeftOver,
}

fn owner_of<'a>(
    env: &'a Env,
    raw: &Raw,
    by_pid: &HashMap<u32, &Raw>,
    services: &HashSet<u32>,
) -> Option<Owner<'a>> {
    let mut at = raw.ppid;
    // Whether everything above it up to the pane's root only wraps a helper.
    let mut wrapped = true;
    for _ in 0..MAX_DEPTH {
        let pane = env.panes.iter().find(|p| p.pid == at);
        let parent = by_pid.get(&at);
        wrapped &= parent.is_some_and(|p| WRAPPERS.contains(&p.name.as_str()));
        if let Some(pane) = pane {
            // A wrapper, or what a wrapper runs directly, is the helper itself.
            let itself = wrapped || WRAPPERS.contains(&raw.name.as_str());
            return (!itself).then_some(Owner::Pane(&pane.name));
        }
        if at == env.self_pid {
            return raw.marked.then_some(Owner::Command);
        }
        // What one of HQ's services runs for itself is that service's business.
        if services.contains(&at) {
            return None;
        }
        match parent {
            Some(parent) if at > 1 => at = parent.ppid,
            _ => break,
        }
    }
    raw.marked.then_some(Owner::LeftOver)
}

/// `<repo>/<session>` when `cwd` is inside a checkout HQ made.
fn checkout_of(env: &Env, cwd: Option<&PathBuf>) -> String {
    let Some(rest) = cwd.and_then(|c| c.strip_prefix(&env.worktrees).ok()) else {
        return String::new();
    };
    rest.components()
        .take(2)
        .filter_map(|c| c.as_os_str().to_str())
        .map(id_name)
        .collect::<Vec<_>>()
        .join("/")
}

/// Every process HQ started that may be stopped: left-over ones first, then the busiest.
pub(super) fn mine(env: &Env, found: &[Found], raws: Vec<Raw>) -> Vec<Proc> {
    let by_pid: HashMap<u32, &Raw> = raws.iter().map(|r| (r.pid, r)).collect();
    let services: HashSet<u32> = found.iter().filter_map(|f| f.pid).collect();
    let mut never: HashSet<u32> = services.clone();
    never.extend(env.panes.iter().map(|p| p.pid));
    // This host and whatever started it.
    let mut at = env.self_pid;
    let mut above = HashSet::new();
    while at > 1 && above.insert(at) {
        at = by_pid.get(&at).map_or(0, |r| r.ppid);
    }
    never.extend(above);
    let mut out: Vec<Proc> = raws
        .iter()
        .filter(|r| r.uid == env.uid && r.pid > 1 && !never.contains(&r.pid))
        .filter_map(|r| {
            let (left_over, from) = match owner_of(env, r, &by_pid, &services)? {
                Owner::Pane(name) => (false, name.to_string()),
                Owner::Command => (false, FROM_A_COMMAND.to_string()),
                Owner::LeftOver => (true, checkout_of(env, r.cwd.as_ref())),
            };
            let name = id_name(&r.name);
            Some(Proc {
                id: proc_id(&name, r.pid, r.start),
                name,
                cpu_percent: r.cpu_percent,
                memory_bytes: r.memory_bytes,
                age_secs: r.age_secs,
                left_over,
                from,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.left_over
            .cmp(&a.left_over)
            .then(b.cpu_percent.total_cmp(&a.cpu_percent))
            .then(b.memory_bytes.cmp(&a.memory_bytes))
    });
    out
}

fn gone(machine: &dyn Machine, pid: u32, start: u64, within: Duration) -> bool {
    let until = Instant::now() + within;
    loop {
        if !machine.alive(pid, start) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

fn stop_one(machine: &dyn Machine, pid: u32, start: u64) -> Result<(), String> {
    if !machine.alive(pid, start) {
        return Ok(());
    }
    machine.signal(pid, false)?;
    if gone(machine, pid, start, TERM_WAIT) {
        return Ok(());
    }
    machine.signal(pid, true)?;
    if gone(machine, pid, start, KILL_WAIT) {
        return Ok(());
    }
    Err("it did not end".into())
}

/// Stops the listed processes: asks each to end, and forces one that does not.
pub(super) fn stop(
    env: &Env,
    machine: &dyn Machine,
    found: &[Found],
    ids: &[String],
) -> Vec<OpResult> {
    let listed = mine(env, found, machine.processes());
    ids.iter()
        .map(|id| {
            let parsed = parse_proc_id(id).filter(|_| listed.iter().any(|p| &p.id == id));
            let Some(p) = parsed else {
                return result(
                    id,
                    Outcome::Skipped,
                    "it is not running any more, or HQ did not start it",
                );
            };
            match stop_one(machine, p.pid, p.start) {
                Ok(()) => result(id, Outcome::Done, ""),
                Err(why) => result(id, Outcome::Failed, why),
            }
        })
        .collect()
}
