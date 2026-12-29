//! The session driver reading the chat's charter (`docs/security/CHARTERS.md`, row 5 and 9 of 6.1).
//!
//! A charter replaces three of the driver's own boundaries inside its scope, and nothing else:
//!
//! - the **chain depth cap** (`chain::MAX_CHAIN_DEPTH`): the chain keeps waking the chat after each
//!   clean close, and what stops it is the charter's no-progress rule, not a count;
//! - the **settle pings** for a helper that is plainly finished: when its `report_done` lists no
//!   unsure choice and its task is at review or complete, the driver closes it itself instead of
//!   asking HQ three times (`close_clean`);
//! - **the next freed task**: the wake prompt says the charter already covers starting it.
//!
//! Nothing here merges, spends, or widens scope: the floor and the gate are `hq_core::charter` and
//! `OwnerApproval::charter_cover`, and are untouched. A charter that is over (time, no progress,
//! Stop, Stop everything) is no charter here, so every cap is back at once.

use hq_core::charter::Class;
use hq_db::charters::Row;

use super::*;

/// The chat's own scope string, as the approval layer keys charters.
pub(super) fn scope(thread: &str) -> String {
    format!("web:{thread}")
}

/// The chat's charter in force when it includes `class`, or `None`.
pub(super) fn covering(db: &hq_db::Database, thread: &str, class: Class) -> Option<Row> {
    let now = chrono::Utc::now().timestamp();
    let row = hq_db::charters::active_for_scope(db, &scope(thread), now)
        .ok()
        .flatten()?;
    let charter = row.charter().ok()?;
    charter.includes(class).then_some(row)
}

/// What the owner is told, and what the model reads, about a chain wake inside a charter.
pub(crate) fn section(row: &Row, now: i64) -> String {
    let left = (row.ends_at - now).max(0);
    let hours = left / 3600;
    let minutes = (left % 3600) / 60;
    let time = if hours > 0 {
        format!("{hours} h {minutes} min")
    } else {
        format!("{minutes} min")
    };
    let tasks = if row.tasks.is_empty() {
        String::new()
    } else {
        format!(" Its tasks: {}.", row.tasks.join(", "))
    };
    format!(
        "A charter is in force for this chat ({time} left): the owner said yes once to a piece of work, so there is no turn cap and no need to ask before the next step inside it. Goal: {goal}.{tasks} Start the next freed task of the charter yourself, open its pull request when a slice is ready, and keep going until the done lines are met. Merging, spending, sending as the owner and anything outside the charter's folders and repositories still ask. If three turns in a row leave the work unchanged the charter ends by itself.\n",
        goal = row.goal.trim_end_matches('.'),
    )
}

/// What changed for the chat's work, as one hash: helper states, task states and each checkout's
/// head commit (`hq_db::pulse::gather`). Unchanged between two chain turns counts against the
/// charter's no-progress rule.
fn progress_hash(state: &WsState, thread: &str) -> Option<String> {
    let now = chrono::Utc::now().timestamp();
    state
        .db
        .with_conn(|c| hq_db::pulse::gather(c, thread, now, 0))
        .ok()
        .map(|g| g.progress_hash)
}

/// Whether the charter just ended for lack of progress. Called as a chain wake is about to start:
/// the turn it would start is the unit the rule counts.
pub(super) fn no_progress_ends(state: &WsState, thread: &str, row: &Row) -> bool {
    let Some(hash) = progress_hash(state, thread) else {
        return false;
    };
    let now = chrono::Utc::now().timestamp();
    match hq_db::charters::note_progress(&state.db, &row.id, &hash, now) {
        Ok((_, over)) => over,
        Err(e) => {
            tracing::warn!(error = %e, "session-driver: charter progress was not recorded");
            false
        }
    }
}

/// The line the chat gets when the no-progress rule ends the charter.
pub(super) fn ended_line(row: &Row) -> String {
    format!(
        "**The charter ended: {} turns in a row made no progress.** HQ stopped following up on its own. What is done and what is left is in the charter's brief; write a message to let HQ carry on.",
        row.no_progress_turns
    )
}

/// Audit class of the one-time lane-move note (a row of the charter's own log, no migration).
const LANE_MOVED: &str = "lane_moved";

/// The sentence added to the first "work moved to another lane" line of a charter, and `None`
/// when the chat has no charter in force or already read it. Said once per charter: later moves
/// post their plain line alone.
pub(super) fn lane_move_note(db: &hq_db::Database, thread: &str) -> Option<&'static str> {
    let now = chrono::Utc::now().timestamp();
    let row = hq_db::charters::active_for_scope(db, &scope(thread), now)
        .ok()
        .flatten()?;
    let told = hq_db::charters::log(db, &row.id, 200)
        .ok()?
        .iter()
        .any(|e| e.class == LANE_MOVED);
    if told {
        return None;
    }
    hq_db::charters::append(
        db,
        &row.id,
        (LANE_MOVED, "lane_move", &row.goal, "covered", "told once"),
        now,
    )
    .ok()?;
    Some(
        " The charter carries on: while it lasts HQ moves work between agents by what each allowance has left, and tells you this once, not at every move.",
    )
}

/// Whether a finished helper is plainly clean: it reported done with nothing it was unsure of and
/// no change left untried, and its task is waiting for review or complete.
pub(super) fn is_clean_finish(
    done: Option<&registry::settle::DoneReport>,
    task: Option<&Task>,
) -> bool {
    done.is_some_and(|d| d.unsure.is_empty() && !d.untried)
        && task.is_some_and(|t| {
            matches!(
                t.status.as_str(),
                super::t::STATUS_READY_FOR_REVIEW | super::t::STATUS_COMPLETE
            )
        })
}

/// Closes, inside a charter, each driven helper that reported done cleanly. HQ is not pinged for
/// it: the close is recorded as `driver_close_clean`, so the chain's close sweep gives the chat
/// its "what next" turn at once. A helper with unsure choices, no linked task, a task still
/// working, or a charter that does not cover driver limits keeps the ordinary settle.
pub(super) async fn close_clean(state: &Arc<WsState>) {
    let rows = state
        .db
        .with_conn(|c| registry::settle::reported_idle(c, 8))
        .unwrap_or_default();
    for row in rows {
        let Some(thread) = row.owner_thread.clone() else {
            continue;
        };
        if covering(&state.db, &thread, Class::DriverLimits).is_none() {
            continue;
        }
        let purpose_works = hq_tools::harness_session::Purpose::parse(&row.purpose)
            .map_or(true, |p| p.does_the_tasks_work());
        let task = linked_task(state, &row);
        let done = state
            .db
            .with_conn(|c| registry::settle::done_report(c, &row.id))
            .ok()
            .flatten();
        if !purpose_works || !is_clean_finish(done.as_ref(), task.as_ref()) {
            continue;
        }
        let (db, id) = (Arc::new(state.db.clone()), row.id.clone());
        let stopped = tokio::task::spawn_blocking(move || {
            hq_tools::harness_session::stop_with_reason(&db, &id, registry::STOP_DRIVER_CLOSE)
        })
        .await;
        match stopped {
            Ok(Ok(_)) => {
                let _ = state.db.with_conn(|c| {
                    registry::record_event(
                        c,
                        &row.id,
                        "charter_closed",
                        registry::ACTOR_HQ,
                        Some("reported done cleanly inside a charter"),
                    )
                });
                super::announce_changed(state, &row.id);
            }
            // The computer cannot be reached: the ordinary settle still covers this helper.
            Ok(Err(e)) => {
                tracing::debug!(session = %row.id, error = %e, "session-driver: charter close not done yet");
            }
            Err(e) => {
                tracing::warn!(session = %row.id, error = %e, "session-driver: charter close task failed");
            }
        }
    }
}
