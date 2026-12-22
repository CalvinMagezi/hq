//! Field-by-field task changes, written to the agent ledger after `task_update`.
//!
//! `task_events` keeps only status moves; this adds a row per field the update moved (title,
//! assignees, priority, tags, dates and so on) with the old and new value, the proved actor and
//! the run's trace id, so "who changed this task, and what was it before" is one query
//! (`task_history`, or `trace(task=...)`). Best-effort: a failed ledger write never fails the
//! update it describes.

use hq_db::actors::{ACTOR_ARG, CLIENT_ARG, SESSION_ARG, TRACE_ARG};
use hq_db::ledger::{self, Run};
use hq_db::tasks as t;
use rusqlite::Connection;
use serde_json::Value;
use tracing::debug;

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn run_of<'a>(
    args: &'a Value,
    actor_name: &'a str,
    tool: &'a str,
    batch: Option<&'a str>,
) -> Run<'a> {
    Run {
        actor: text(args, ACTOR_ARG).unwrap_or(actor_name),
        agent_session: text(args, SESSION_ARG),
        client: text(args, CLIENT_ARG),
        trace_id: text(args, TRACE_ARG),
        batch_id: batch,
        tool,
    }
}

/// Record what `task_update` changed between `previous` and `task`. `args` are the call's, with
/// the gateway's `_hq_*` markers; `actor_name` is who the task layer resolved when the gateway
/// proved nobody (the chat, the web, the CLI).
pub(super) fn record(
    conn: &Connection,
    args: &Value,
    actor_name: &str,
    previous: &t::Task,
    task: &t::Task,
) {
    let changes = t::field_diff(previous, task);
    let run = run_of(args, actor_name, "task_update", text(args, "batch_id"));
    if let Err(e) = ledger::append_field_changes(conn, &run, &task.display_id, &changes) {
        debug!(task = %task.display_id, error = %e, "ledger: field changes not recorded");
    }
}

/// The marks (shelved, held, archived) of these tasks now, to compare after a write that moves
/// them. Empty when they cannot be read: recording is best effort.
pub(super) fn marks_before(conn: &Connection, ids: &[String]) -> Vec<(String, t::Marks)> {
    t::marks(conn, ids).unwrap_or_default()
}

/// Record, for each task whose marks differ from `before`, which of shelved, hold and archived
/// moved. `batch` is the bulk action's id when there is one (a plan id, or the id a `_many` call
/// minted). The actor is the proved one, else the owner: only the owner's own surfaces reach here
/// without a proved actor.
pub(super) fn record_marks(
    conn: &Connection,
    args: &Value,
    tool: &str,
    batch: Option<&str>,
    before: &[(String, t::Marks)],
) {
    let ids: Vec<String> = before.iter().map(|(id, _)| id.clone()).collect();
    let after: std::collections::HashMap<String, t::Marks> =
        marks_before(conn, &ids).into_iter().collect();
    let run = run_of(args, text(args, "actor").unwrap_or("owner"), tool, batch);
    for (id, was) in before {
        let Some(now) = after.get(id) else { continue };
        let changes = t::diff_marks(was, now);
        if let Err(e) = ledger::append_field_changes(conn, &run, &now.display_id, &changes) {
            debug!(task = %now.display_id, error = %e, "ledger: marks not recorded");
        }
    }
}

/// Record one change to a mark on each of these tasks when the call already knows what it did
/// (a sweep that shelves the tasks it returns). `field` is `shelved`, `hold` or `archived`.
pub(super) fn record_change(
    conn: &Connection,
    args: &Value,
    tool: &str,
    batch: Option<&str>,
    ids: &[String],
    change: (&'static str, Value, Value),
) {
    let run = run_of(args, text(args, "actor").unwrap_or("owner"), tool, batch);
    for (_, now) in marks_before(conn, ids) {
        let one = [t::FieldChange {
            field: change.0,
            before: change.1.clone(),
            after: change.2.clone(),
        }];
        if let Err(e) = ledger::append_field_changes(conn, &run, &now.display_id, &one) {
            debug!(task = %now.display_id, error = %e, "ledger: mark change not recorded");
        }
    }
}
