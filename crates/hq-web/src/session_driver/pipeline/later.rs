//! A step that could not start for a reason that passes by itself: no agent had room (a spent
//! allowance, a rest, every helper slot taken) or the computer was out of reach (a laptop asleep).
//! That says nothing about the work, so the task is not parked for it: the step is looked at again
//! every few minutes for a day, the chat reads one line when the wait begins, and only a wait that
//! outlasts the day parks the task.

use super::*;
use hq_tools::harness_session::choose;
use serde::{Deserialize, Serialize};

const POLL_SECS: i64 = 300;
pub(super) const WAIT_SECS: i64 = 24 * 60 * 60;
/// On the session whose step waits (a builder for its review, a reviewer for what follows it).
const EVENT_STEP_DEFERRED: &str = "pipeline_step_deferred";
/// The wake that brings a waiting step back.
pub(super) const WAKE_STEP_RETRY: &str = "step_retry";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Waiting {
    pub since: i64,
    pub next_at: i64,
}

/// Whether an error only says the computer cannot be reached now.
pub(super) fn out_of_reach(error: &str) -> bool {
    error.to_ascii_lowercase().contains("unreachable")
}

/// Why a failed start can pass by itself, in the owner's words. `None` when it cannot.
pub(super) fn passing(error: &str, host: &str) -> Option<String> {
    if out_of_reach(error) {
        Some(format!("{host} is out of reach"))
    } else if choose::is_lane_wait(error) {
        Some("no agent can take it right now".to_string())
    } else {
        None
    }
}

pub(super) fn waiting(db: &hq_db::Database, session: &str) -> Option<Waiting> {
    serde_json::from_str(&event_detail(db, session, EVENT_STEP_DEFERRED)?).ok()
}

/// Whether the wake pending on `row` belongs to a wait that is not due yet. The wake is left where
/// it is, so a wait costs no writes between looks.
pub(in crate::session_driver) fn not_due(db: &hq_db::Database, row: &HarnessSessionRow) -> bool {
    let next_at = match row.pm_wake.as_deref() {
        Some(WAKE_STEP_RETRY) => waiting(db, &row.id).map(|w| w.next_at),
        Some(WAKE_PUBLISH_RETRY) => publish::waiting(db, &row.id).map(|w| w.next_at),
        _ => None,
    };
    next_at.is_some_and(|at| chrono::Utc::now().timestamp() < at)
}

/// Whether the task was finished by someone while a step of it waited: nothing is left to do.
pub(super) fn overtaken(db: &hq_db::Database, session: &str, task: &Task) -> bool {
    task.status == t::STATUS_COMPLETE && waiting(db, session).is_some()
}

/// Puts the step off. `line` is said once, when the wait begins. `None` when the wait has lasted
/// its day, so the caller gives up.
pub(super) fn put_off(ctx: &Ctx<'_>, session: &str, line: &str) -> Option<Outcome> {
    let since = waiting(ctx.db, session).map(|w| w.since);
    if since.is_some_and(|s| ctx.now - s > WAIT_SECS) {
        return None;
    }
    let state = Waiting {
        since: since.unwrap_or(ctx.now),
        next_at: ctx.now + POLL_SECS,
    };
    let _ = ctx.db.with_conn(|c| {
        registry::record_event(
            c,
            session,
            EVENT_STEP_DEFERRED,
            registry::ACTOR_HQ,
            serde_json::to_string(&state).ok().as_deref(),
        )?;
        registry::set_wake(c, session, WAKE_STEP_RETRY)
    });
    Some(Outcome {
        digest: since
            .is_none()
            .then(|| line.to_string())
            .into_iter()
            .collect(),
        deferred: true,
        ..Outcome::default()
    })
}
