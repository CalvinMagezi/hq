//! What a write changed on a task, field by field, for the agent ledger.
//!
//! `task_events` records only status moves. A title edit, a new assignee or a moved due date
//! left nothing behind. [`diff`] compares a task before and after a write and names each field
//! that moved, with the old and new value; `ledger::append_field_changes` stores them.
//! A change to the hold is not here: `task_hold_log` already records who set and lifted it.

use serde_json::{Value, json};

use super::Task;

/// One field that moved.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldChange {
    pub field: &'static str,
    pub before: Value,
    pub after: Value,
}

fn text(v: &Option<String>) -> Value {
    v.as_ref().map_or(Value::Null, |s| json!(s))
}

fn list(v: &[String]) -> Value {
    let mut sorted = v.to_vec();
    sorted.sort();
    json!(sorted)
}

/// Every field of `after` that differs from `before`, in a fixed order.
pub fn diff(before: &Task, after: &Task) -> Vec<FieldChange> {
    let mut out = Vec::new();
    let mut push = |field: &'static str, b: Value, a: Value| {
        if b != a {
            out.push(FieldChange {
                field,
                before: b,
                after: a,
            });
        }
    };
    push("title", json!(before.title), json!(after.title));
    push(
        "description",
        json!(before.description),
        json!(after.description),
    );
    push("status", json!(before.status), json!(after.status));
    push("priority", text(&before.priority), text(&after.priority));
    push("due_date", text(&before.due_date), text(&after.due_date));
    push(
        "start_date",
        text(&before.start_date),
        text(&after.start_date),
    );
    push(
        "estimate_minutes",
        json!(before.estimate_minutes),
        json!(after.estimate_minutes),
    );
    push(
        "blocked_reason",
        text(&before.blocked_reason),
        text(&after.blocked_reason),
    );
    push(
        "waiting_on",
        text(&before.waiting_on),
        text(&after.waiting_on),
    );
    push(
        "long_horizon",
        json!(before.long_horizon),
        json!(after.long_horizon),
    );
    push(
        "parent_task_id",
        text(&before.parent_task_id),
        text(&after.parent_task_id),
    );
    push("tags", list(&before.tags), list(&after.tags));
    push("assignees", list(&before.assignees), list(&after.assignees));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::tests::{make, setup};
    use crate::tasks::{TaskPatch, get_task, update_task};

    #[test]
    fn only_the_fields_a_write_moved_are_named() {
        let (db, init) = setup();
        make(&db, "tk-1", &init, None).unwrap();
        let before = db.with_conn(|c| get_task(c, "tk-1")).unwrap().unwrap();
        let patch = TaskPatch {
            title: Some("Fix the front gate".into()),
            assignees: Some(vec!["pr_codex".into()]),
            ..Default::default()
        };
        let after = db
            .with_conn(|c| update_task(c, "tk-1", &patch, None))
            .unwrap();
        let moved = diff(&before, &after);
        let names: Vec<_> = moved.iter().map(|m| m.field).collect();
        assert_eq!(names, ["title", "assignees"]);
        assert_eq!(moved[0].after, json!("Fix the front gate"));
        assert_eq!(moved[1].before, json!([]));
        assert_eq!(moved[1].after, json!(["pr_codex"]));
        assert!(diff(&after, &after).is_empty());
    }
}
