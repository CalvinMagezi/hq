//! What a topic still has open, and whether any of it waits on the owner himself.
//!
//! "Needs you" means what it means in the inbox: a card, a question, or a task that is the owner's.
//! A task an agent left blocked or in review is still open work, and is said as such, but it is the
//! agents' to finish, not a flag on the owner.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, params};

use super::store::TopicRow;
use super::wire::OpenWork;

const OPEN_ITEM: &str = "v.state IN ('pending', 'routed', 'delivered')
     AND (v.expires_at IS NULL OR v.expires_at > ?1)";

/// The tasks waiting on the owner: blocked or in review and assigned to or waiting on `owner`, or
/// with its review or exception card still open; a task with an open inbox item of its own; and a
/// task whose question to the owner has no answer yet.
pub(super) fn owner_waits(conn: &Connection) -> Result<HashSet<String>> {
    let now = Utc::now();
    let sql = format!(
        "SELECT k.id FROM tasks k
          WHERE k.status IN ('blocked', 'ready_for_review') AND k.archived_at IS NULL
            AND (lower(trim(COALESCE(k.waiting_on, ''))) = 'owner'
              OR EXISTS (SELECT 1 FROM task_assignees a
                          WHERE a.task_id = k.id AND lower(a.assignee) = 'owner')
              OR EXISTS (SELECT 1 FROM value_items v
                          WHERE v.dedup_key IN ('task-review-' || k.id, 'task-exception-' || k.id)
                            AND {OPEN_ITEM}))
         UNION
         SELECT v.source_task FROM value_items v WHERE v.source_task IS NOT NULL AND {OPEN_ITEM}
         UNION
         SELECT q.task_id FROM owner_asks q JOIN value_items v ON v.id = q.item_id
          WHERE q.task_id IS NOT NULL AND q.answers_json IS NULL AND q.expires_at > ?2
            AND (q.snoozed_until IS NULL OR q.snoozed_until <= ?2) AND {OPEN_ITEM}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![now.to_rfc3339(), now.timestamp()], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Whether the topic has a task blocked or waiting for review.
pub(super) fn has_left(conn: &Connection, topic: &TopicRow) -> Result<bool> {
    let left = left(conn)?;
    Ok(super::store::task_ids(conn, topic)?
        .iter()
        .any(|t| left.contains_key(t)))
}

/// A task that is blocked or waits to be reviewed.
pub(super) struct Left {
    title: String,
    status: String,
    updated_at: String,
}

/// Every blocked or review task, by id.
pub(super) fn left(conn: &Connection) -> Result<HashMap<String, Left>> {
    let mut stmt = conn.prepare(
        "SELECT id, title, status, updated_at FROM tasks
          WHERE status IN ('blocked', 'ready_for_review') AND archived_at IS NULL",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Left {
                title: r.get(1)?,
                status: r.get(2)?,
                updated_at: r.get(3)?,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The one task to name for a topic whose tasks are `mine`, and how many are left in all: what
/// waits on the owner first, then what is ready to look at, then the newest.
pub(super) fn headline<'a>(
    mine: impl IntoIterator<Item = &'a String>,
    left: &HashMap<String, Left>,
    waiting: &HashSet<String>,
) -> Option<OpenWork> {
    let mut found: Vec<(&String, &Left)> = mine
        .into_iter()
        .filter_map(|id| left.get_key_value(id))
        .collect();
    found.sort_by(|(a_id, a), (b_id, b)| {
        let rank = |id: &String, t: &Left| (!waiting.contains(id), t.status != "ready_for_review");
        rank(a_id, a)
            .cmp(&rank(b_id, b))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a_id.cmp(b_id))
    });
    let count = found.len() as i64;
    found.first().map(|(_, t)| OpenWork {
        title: t.title.clone(),
        status: t.status.clone(),
        count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(title: &str, status: &str, at: &str) -> Left {
        Left {
            title: title.into(),
            status: status.into(),
            updated_at: at.into(),
        }
    }

    #[test]
    fn the_task_named_is_the_owners_then_one_to_review_then_the_newest() {
        let left: HashMap<String, Left> = [
            ("a", task("Stuck, newest", "blocked", "3")),
            ("b", task("Review, older", "ready_for_review", "1")),
            ("c", task("Review, newer", "ready_for_review", "2")),
            ("d", task("Stuck, the owner's", "blocked", "0")),
        ]
        .into_iter()
        .map(|(id, t)| (id.to_string(), t))
        .collect();
        let mine: Vec<String> = ["a", "b", "c", "d", "done"].map(String::from).to_vec();
        let named = |waiting: &[&str]| {
            let waiting = waiting.iter().map(|w| w.to_string()).collect();
            headline(&mine, &left, &waiting).unwrap()
        };
        assert_eq!(named(&[]).title, "Review, newer");
        assert_eq!(named(&["d"]).title, "Stuck, the owner's");
        assert_eq!(named(&[]).count, 4);
        assert_eq!(headline(&mine[4..], &left, &HashSet::new()), None);
    }

    #[test]
    fn a_question_still_open_on_a_task_waits_on_the_owner() {
        let conn = crate::topics::testkit::migrated();
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO value_items (id, source_task, kind, title, body, created_at)
             VALUES ('v1', 'ask_owner', 'k', 't', 'b', 'x');
             INSERT INTO owner_asks (id, scope, dedup_key, item_id, title, task_id, questions_json, created_at, expires_at)
             VALUES ('q1', 's', 'd', 'v1', 't', 'tk-9', '[]', 0, 9999999999);",
        )
        .unwrap();
        assert!(owner_waits(&conn).unwrap().contains("tk-9"));
        conn.execute("UPDATE owner_asks SET answers_json = '{}'", [])
            .unwrap();
        assert!(!owner_waits(&conn).unwrap().contains("tk-9"));
    }
}
