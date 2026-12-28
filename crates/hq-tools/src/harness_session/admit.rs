//! One admission gate for every helper start.
//!
//! HQ starts helpers in several ways: terminal sessions (a chat's spawn, a handoff, a handover, a
//! delegation, a review, a stack job, a resume, a failover), the native edge coder, and in-process
//! sub-agents. Each had its own count, so no number said how many helpers were running. This module
//! holds the two checks that every start shares:
//!
//! 1. **The ceiling.** `agent_host.max_live_helpers` (default 20) is the most helpers of every kind
//!    that run at once. A start past it fails with [`WAIT_WORDS`] in its message, which the
//!    pipeline's refill queue already treats as "try again later" (`choose::is_lane_wait`), and
//!    in-process sub-agents wait in line for a slot ([`start_in_process`]).
//! 2. **The lane.** A delegation used to skip the lane quota plan and the per-lane caps that a plain
//!    spawn goes through, so a team could drain a lane the owner had rested ([`delegation_lane`]).
//!
//! The ceiling is checked in `launch_session`, the one function every terminal start passes (a test
//! in `tests/spawn_choke_point.rs` fails when that stops being true), in the edge coder's start, and
//! in the in-process runner. The caps of `spawn_limits` and `teams` still apply first and below it.

use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use chrono::Utc;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use serde_json::{Value, json};

/// Words every start refused for want of a helper slot carries, so a caller that queues starts can
/// tell "wait" from "no". `choose::is_lane_wait` matches them.
pub const WAIT_WORDS: &str = "no helper slot is free";

/// Starts that passed the ceiling and have not yet written their row (or settled, for an
/// in-process run). Held under the same lock as the count, so two starts cannot both take the last
/// slot.
///
/// Counted per database (HQ has one; a test has its own), so unrelated databases never share a slot.
static PENDING: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn key(db: &Database) -> usize {
    std::ptr::from_ref(db) as usize
}

fn pending_for(db: &Database) -> i64 {
    let k = key(db);
    PENDING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|p| **p == k)
        .count() as i64
}

/// A slot claimed by a start that passed the ceiling. It is given back when dropped: by then the
/// session's own row (or the run's `running` mark) is what counts.
#[derive(Debug)]
#[must_use = "dropping the slot gives it back"]
pub struct Slot(usize);

impl Drop for Slot {
    fn drop(&mut self) {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = pending.iter().position(|p| *p == self.0) {
            pending.swap_remove(at);
        }
    }
}

/// The shared ceiling as configured now.
pub fn ceiling() -> i64 {
    super::brain_guard::current_config()
        .agent_host
        .live_helper_ceiling()
}

fn refusal(live: i64, ceiling: i64) -> anyhow::Error {
    anyhow::anyhow!(
        "{WAIT_WORDS}: {live} helpers are running and the most HQ runs at once is {ceiling} (agent_host.max_live_helpers). Nothing was started; it can start as soon as one finishes."
    )
}

/// Claims one slot under the ceiling, or says the start must wait. `except` is a session that is
/// itself being started or resumed and so already counts as running.
pub fn claim(db: &Database, ceiling: i64, except: Option<&str>) -> Result<Slot> {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let k = key(db);
    let in_flight = pending.iter().filter(|p| **p == k).count() as i64;
    let live = db
        .with_conn(|c| hq_db::teams::live_helpers(c, except))?
        .total()
        + in_flight;
    if live >= ceiling {
        return Err(refusal(live, ceiling));
    }
    pending.push(k);
    Ok(Slot(k))
}

/// Helpers of every kind running now, plus starts already claimed, for a cap that is not the
/// ceiling (a charter's `helpers_at_once`). `None` when the count cannot be read.
pub(super) fn running_now(db: &Database) -> Option<i64> {
    let live = db
        .with_conn(|c| hq_db::teams::live_helpers(c, None))
        .ok()?
        .total();
    Some(live + pending_for(db))
}

/// A check with no claim, for a start that would otherwise spend a worktree before `launch_session`
/// can refuse it.
pub fn check(db: &Database, except: Option<&str>) -> Result<()> {
    let ceiling = ceiling();
    let live = db
        .with_conn(|c| hq_db::teams::live_helpers(c, except))?
        .total()
        + pending_for(db);
    match live >= ceiling {
        true => Err(refusal(live, ceiling)),
        false => Ok(()),
    }
}

/// An in-process sub-agent asks for its slot: when there is room, `mark_running` runs while the
/// count is still locked (it writes the run's `running` status, which is what counts from then
/// on) and this returns `true`. Otherwise `false`, and the caller waits and asks again.
pub fn start_in_process(db: &Database, ceiling: i64, mark_running: impl FnOnce()) -> bool {
    // Held across the count and the mark, so two runs cannot both take the last slot.
    let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let k = key(db);
    let live = db
        .with_conn(|c| hq_db::teams::live_helpers(c, None))
        .map(|l| l.total())
        .unwrap_or(0)
        + pending.iter().filter(|p| **p == k).count() as i64;
    if live >= ceiling {
        return false;
    }
    mark_running();
    true
}

/// The lane a delegation starts on, and why it is not the one asked for when it is not.
#[derive(Debug, Clone, PartialEq)]
pub struct Lane {
    pub harness: String,
    /// Set when the lane asked for was passed over: what was wrong with it.
    pub moved_from: Option<(String, String)>,
    /// The `quota_warning` a plain spawn would carry for the lane it starts on.
    pub warning: Option<Value>,
}

impl Lane {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "harness": self.harness });
        if let Some((from, why)) = &self.moved_from {
            out["fell_back"] = json!({ "from": from, "to": self.harness, "reason": why });
        }
        if let Some(w) = &self.warning {
            out["quota_warning"] = w.clone();
        }
        out
    }
}

/// How many sessions of `lane` are active now, team members included, counting both names of a
/// lane as one.
fn active_in_lane(db: &Database, lane: &str) -> Result<i64> {
    let canon = hq_core::harness_alias::canonical_name(lane);
    Ok(db
        .with_conn(registry::count_active_by_harness)?
        .iter()
        .filter(|(name, _)| hq_core::harness_alias::canonical_name(name) == canon)
        .map(|(_, n)| n)
        .sum())
}

/// Why `lane` cannot take one more helper under `agent_host.spawn_limits.max_live_per_harness`.
fn lane_full(db: &Database, cfg: &HqConfig, lane: &str) -> Result<Option<String>> {
    let Some(cap) = cfg.agent_host.spawn_limits.live_for_harness(lane) else {
        return Ok(None);
    };
    let live = active_in_lane(db, lane)?;
    Ok((live >= cap as i64).then(|| {
        format!(
            "lane {lane} is full: {live} sessions active (at most {cap}, agent_host.spawn_limits.max_live_per_harness)"
        )
    }))
}

/// The lane a delegation to `requested` starts on: the same quota plan and per-lane caps a plain
/// spawn goes through. A lane at its quota block line, or full, is passed over for the next lane
/// of its fallback list that the delegator may use (`allowed`: its own agent and the ones the
/// owner opened to teams). When every lane is at the line the start goes ahead on the one asked
/// for with a warning, as a plain spawn does; when every lane is full it waits.
pub fn delegation_lane(
    db: &Database,
    cfg: &HqConfig,
    host: &str,
    requested: &str,
    allowed: &[String],
) -> Result<Lane> {
    let plan = super::quota_gate::Plan::new(db, cfg, host, requested, Utc::now());
    let usable = |lane: &str| {
        lane == requested
            || allowed.iter().any(|a| {
                hq_core::harness_alias::canonical_name(a)
                    == hq_core::harness_alias::canonical_name(lane)
            })
    };
    let mut passed: Vec<String> = Vec::new();
    if let Some(why) = plan.skipped_reason() {
        passed.push(format!("{requested}: {why}"));
    }
    let mut full: Vec<String> = Vec::new();
    for lane in plan.chain.iter().skip(plan.begin).filter(|l| usable(l)) {
        if let Some(why) = lane_full(db, cfg, lane)? {
            full.push(why.clone());
            passed.push(why);
            continue;
        }
        let moved_from = (lane != requested && !passed.is_empty())
            .then(|| (requested.to_string(), passed.join("; ")));
        return Ok(Lane {
            warning: plan.warning(lane),
            harness: lane.clone(),
            moved_from,
        });
    }
    if !full.is_empty() {
        bail!(
            "{WAIT_WORDS} on a lane this team may use: {}. A delegation waits for one to finish, or name another agent.",
            full.join("; ")
        );
    }
    // Every usable lane is at its quota line: the vendor is the one to refuse, as for a plain spawn.
    Ok(Lane {
        warning: plan.warning(requested),
        harness: requested.to_string(),
        moved_from: None,
    })
}

/// Assigns a started session to its parent's team, making the team on the way. Best effort: the
/// session is already running, so a store that cannot be written only means it has no team row.
pub fn join_team(db: &Arc<Database>, root: &str, session: &str) -> Option<String> {
    let (root, session) = (root.to_string(), session.to_string());
    db.with_conn(move |c| {
        let team = hq_db::teams::ensure_for_root(c, &root, Utc::now().timestamp())?;
        hq_db::teams::assign_session(c, &session, &team)?;
        Ok(team)
    })
    .map_err(|e| tracing::warn!(error = %e, "admit: a started helper could not join its team"))
    .ok()
}

#[cfg(test)]
#[path = "admit_tests.rs"]
mod tests;
