//! Short rows for reading many tasks at once: `task_list` with `compact`, and the
//! per-initiative age table of `task_overview`.
//!
//! A full task row is about 250 tokens, and the MCP gateway cuts the middle out of any reply over
//! its cap, so a long list used to arrive with tasks silently missing. These name each column
//! once, give each task one array, and end a page before the cap, saying where to go on.

use std::collections::HashMap;

use hq_db::tasks as t;
use serde_json::{Value, json};

/// Room left under the page budget for the reply's own fields.
const WRAPPER_BYTES: usize = 1_000;
/// Longest title shown.
const TITLE_CHARS: usize = 90;

/// The columns of a compact task row. `id` is the display id, which every task tool accepts.
pub(super) const COLUMNS: [&str; 9] = [
    "id",
    "initiative",
    "status",
    "priority",
    "assignees",
    "created",
    "last_activity",
    "mark",
    "title",
];

/// As many rows from the front of `rows` as fit one reply, at least one.
pub(super) fn fit(mut rows: Vec<Value>) -> Vec<Value> {
    let budget = hq_core::microcompact::PAGE_BUDGET_BYTES - WRAPPER_BYTES;
    let mut used = 0;
    let keep = rows
        .iter()
        .take_while(|row| {
            used += row.to_string().len() + 1;
            used <= budget
        })
        .count();
    rows.truncate(keep.max(1));
    rows
}

fn day(stamp: &str) -> &str {
    stamp.get(..10).unwrap_or(stamp)
}

fn row(task: &t::Task, initiatives: &HashMap<String, String>) -> Value {
    let title: String = task.title.chars().take(TITLE_CHARS).collect();
    let mark = match (&task.hold, &task.shelved_at) {
        (Some(hold), _) => hold.as_str(),
        (None, Some(_)) => "shelved",
        (None, None) => "",
    };
    json!([
        task.display_id,
        initiatives.get(&task.initiative_id),
        task.status,
        task.priority,
        task.assignees.join(","),
        day(&task.created_at),
        day(&task.last_activity_at),
        mark,
        title,
    ])
}

/// One compact row per task, as many as fit a reply.
pub(super) fn rows(conn: &rusqlite::Connection, tasks: &[t::Task]) -> anyhow::Result<Vec<Value>> {
    let initiatives: HashMap<String, String> = t::list_initiatives(conn, None, None)?
        .into_iter()
        .map(|i| (i.id, i.name))
        .collect();
    Ok(fit(tasks
        .iter()
        .map(|task| row(task, &initiatives))
        .collect()))
}
