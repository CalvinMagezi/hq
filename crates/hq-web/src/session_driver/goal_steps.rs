//! A helper that works a step of a goal. The goal is the judge of that work (`goals::pass` checks
//! it with a reviewer that did not do it) and the one voice that speaks of it, so the chat gets no
//! report about the session itself once the step is handed in.

use std::sync::Arc;

use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use hq_db::tasks::{self as t, Task};
use hq_tools::goals::report;

use crate::WsState;

/// Whether this is the step of a running goal, handed in and waiting on the goal's check.
pub(super) fn handed_in(state: &WsState, row: &HarnessSessionRow, task: Option<&Task>) -> bool {
    task.is_some_and(|task| {
        matches!(
            task.status.as_str(),
            t::STATUS_READY_FOR_REVIEW | t::STATUS_COMPLETE
        ) && hq_tools::harness_session::Purpose::parse(&row.purpose)
            .map_or(true, |p| p.does_the_tasks_work())
            && report::running_step(&state.db, &task.id).is_ok_and(|s| s.is_some())
    })
}

/// Closes a helper whose goal step is handed in, with no chat turn: the goal says what finished.
/// `false` leaves it to the ordinary driver: the owner keeps it, it has doubts to pass on, or its
/// computer cannot be reached.
pub(super) async fn close(
    state: &Arc<WsState>,
    row: &HarnessSessionRow,
    task: Option<&Task>,
) -> bool {
    let Some(task) = task.filter(|_| handed_in(state, row, task)) else {
        return false;
    };
    let (kept, done) = match state.db.with_conn(|c| {
        Ok((
            registry::settle::is_kept(c, &row.id)?,
            registry::settle::done_report(c, &row.id)?,
        ))
    }) {
        Ok(found) => found,
        Err(_) => return false,
    };
    if kept || done.is_some_and(|d| !d.unsure.is_empty()) {
        return false;
    }
    if row.status == registry::STATUS_RUNNING {
        let (db, id) = (Arc::new(state.db.clone()), row.id.clone());
        let stopped = tokio::task::spawn_blocking(move || {
            hq_tools::harness_session::stop_with_reason(&db, &id, registry::STOP_DRIVER_CLOSE)
        })
        .await;
        if !matches!(stopped, Ok(Ok(_))) {
            return false;
        }
    }
    let noted = state.db.with_conn(|c| {
        if let Some(step) = hq_db::goals::task(c, &task.id)? {
            hq_db::goals::log(
                c,
                &step.goal_id,
                "handed_in",
                &format!("{}: handed in", step.display_id),
                chrono::Utc::now().timestamp(),
            )?;
        }
        registry::record_event(
            c,
            &row.id,
            "goal_closed",
            registry::ACTOR_HQ,
            Some("its goal step is handed in"),
        )
    });
    if let Err(e) = noted {
        tracing::warn!(session = %row.id, "session-driver: goal close not recorded: {e:#}");
    }
    super::announce_changed(state, &row.id);
    crate::goals_runner::report(state);
    true
}

/// `prompt`, with what the reply must say about the goal when the helper works one of its steps.
pub(super) fn brief(state: &WsState, task: Option<&Task>, mut prompt: String) -> String {
    let now = chrono::Utc::now().timestamp();
    if let Some(task) = task
        && let Ok(Some(said)) = report::step_brief(&state.db, &task.id, now)
    {
        prompt.push_str("\n\n");
        prompt.push_str(&said);
    }
    prompt
}
