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
    let run = Run {
        actor: text(args, ACTOR_ARG).unwrap_or(actor_name),
        agent_session: text(args, SESSION_ARG),
        client: text(args, CLIENT_ARG),
        trace_id: text(args, TRACE_ARG),
        batch_id: text(args, "batch_id"),
        tool: "task_update",
    };
    if let Err(e) = ledger::append_field_changes(conn, &run, &task.display_id, &changes) {
        debug!(task = %task.display_id, error = %e, "ledger: field changes not recorded");
    }
}
