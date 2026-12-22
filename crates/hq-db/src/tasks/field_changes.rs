//! What a write changed on a task, field by field, for the agent ledger.
//!
//! `task_events` records only status moves. A title edit, a new assignee or a moved due date
//! left nothing behind. [`diff`] compares a task before and after a write and names each field
//! that moved, with the old and new value; `ledger::append_field_changes` stores them.
//! The three marks a task can carry that `task_update` does not touch (shelved, held, archived)
//! are read by [`marks`] and compared by [`diff_marks`], so shelving, parking and archiving show
//! in the same history. `task_hold_log` still keeps the hold's reason.

use anyhow::Result;
use rusqlite::{Connection, params};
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

/// Whether a task is shelved, held and archived, at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marks {
    /// The task's id as the ledger names it.
    pub display_id: String,
    pub shelved: bool,
    pub hold: Option<String>,
    pub archived: bool,
}

/// The marks of each task named by id or display id; one that does not exist is left out.
pub fn marks(conn: &Connection, ids: &[String]) -> Result<Vec<(String, Marks)>> {
    let mut stmt = conn.prepare(
        "SELECT display_id, shelved_at IS NOT NULL, hold, archived_at IS NOT NULL
           FROM tasks WHERE id = ?1 OR display_id = ?1",
    )?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let found = stmt.query_row(params![id], |r| {
            Ok(Marks {
                display_id: r.get(0)?,
                shelved: r.get::<_, i64>(1)? != 0,
                hold: r.get(2)?,
                archived: r.get::<_, i64>(3)? != 0,
            })
        });
        match found {
            Ok(m) => out.push((id.clone(), m)),
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(out)
}

/// What moved between two readings of one task's marks.
pub fn diff_marks(before: &Marks, after: &Marks) -> Vec<FieldChange> {
    let mut out = Vec::new();
    if before.shelved != after.shelved {
        out.push(FieldChange {
            field: "shelved",
            before: json!(before.shelved),
            after: json!(after.shelved),
        });
    }
    if before.hold != after.hold {
        out.push(FieldChange {
            field: "hold",
            before: text(&before.hold),
            after: text(&after.hold),
        });
    }
    if before.archived != after.archived {
        out.push(FieldChange {
            field: "archived",
            before: json!(before.archived),
            after: json!(after.archived),
        });
    }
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

    #[test]
    fn shelving_parking_and_archiving_show_as_marks() {
        let (db, init) = setup();
        make(&db, "tk-1", &init, None).unwrap();
        let ids = vec!["tk-1".to_string(), "nope".to_string()];
        let before = db.with_conn(|c| marks(c, &ids)).unwrap();
        assert_eq!(before.len(), 1, "an unknown id is left out");
        db.with_conn(|c| {
            crate::tasks::shelve_tasks(c, &["tk-1".to_string()])?;
            Ok(())
        })
        .unwrap();
        let after = db.with_conn(|c| marks(c, &ids)).unwrap();
        let moved = diff_marks(&before[0].1, &after[0].1);
        let names: Vec<_> = moved.iter().map(|m| m.field).collect();
        assert_eq!(names, ["shelved", "hold"], "shelving an open task parks it");
        assert_eq!(moved[1].after, json!("parked"));
        assert!(diff_marks(&after[0].1, &after[0].1).is_empty());
    }
}
