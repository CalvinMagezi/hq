//! What the "Now" suggestions read from the tasks: the ones due or overdue that are the owner's,
//! and the ones that wait on the owner. Reads only; nothing here changes a task.
//!
//! "The owner's" means made in HQ's own chat (the same origin link the due reminders use) or
//! assigned to `owner`. Tasks agents file for each other never come up. Shelved and removed tasks
//! are left out.

use anyhow::Result;
use chrono::NaiveDate;
use rusqlite::{Connection, params};

use super::{
    DIRECTION_ORIGIN, LINK_CHAT_THREAD, STATUS_BLOCKED, STATUS_COMPLETE, STATUS_READY_FOR_REVIEW,
};

/// The assignee name for the person using HQ.
const OWNER: &str = "owner";

/// A due task as a suggestion names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowTask {
    pub id: String,
    pub display_id: String,
    pub title: String,
    pub due: NaiveDate,
}

/// A task that waits for the owner to decide or review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingTask {
    pub id: String,
    pub display_id: String,
    pub title: String,
}

const IS_OWNERS: &str = "(EXISTS (SELECT 1 FROM task_assignees a
                                  WHERE a.task_id = t.id AND a.assignee = 'owner' COLLATE NOCASE)
                         OR EXISTS (SELECT 1 FROM task_links l
                                     WHERE l.task_id = t.id AND l.kind = ?4 AND l.direction = ?5))";

/// Open tasks of the owner's due in `[from, until]`, soonest first, at most `limit`.
pub fn owner_due(
    conn: &Connection,
    from: NaiveDate,
    until: NaiveDate,
    limit: usize,
) -> Result<Vec<NowTask>> {
    let sql = format!(
        "SELECT t.id, t.display_id, t.title, substr(t.due_date, 1, 10) AS due FROM tasks t
          WHERE t.due_date IS NOT NULL AND t.status <> ?1
            AND t.archived_at IS NULL AND t.shelved_at IS NULL
            AND substr(t.due_date, 1, 10) BETWEEN ?2 AND ?3
            AND {IS_OWNERS}
          ORDER BY due ASC, t.display_id ASC LIMIT ?6"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![
            STATUS_COMPLETE,
            from.to_string(),
            until.to_string(),
            LINK_CHAT_THREAD,
            DIRECTION_ORIGIN,
            i64::try_from(limit).unwrap_or(i64::MAX)
        ],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        },
    )?;
    let mut out = Vec::new();
    for row in rows {
        let (id, display_id, title, due) = row?;
        // A malformed date is skipped rather than failing the whole list.
        if let Ok(due) = NaiveDate::parse_from_str(&due, "%Y-%m-%d") {
            out.push(NowTask {
                id,
                display_id,
                title,
                due,
            });
        }
    }
    Ok(out)
}

/// Blocked or ready-for-review tasks that wait on the owner, most recently changed first, at most
/// `limit`.
pub fn waiting_on_owner(conn: &Connection, limit: usize) -> Result<Vec<WaitingTask>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.display_id, t.title FROM tasks t
          WHERE t.status IN (?1, ?2) AND t.archived_at IS NULL AND t.shelved_at IS NULL
            AND (lower(COALESCE(t.waiting_on, '')) = ?3
                 OR EXISTS (SELECT 1 FROM task_assignees a
                             WHERE a.task_id = t.id AND a.assignee = ?3 COLLATE NOCASE))
          ORDER BY t.updated_at DESC, t.display_id ASC LIMIT ?4",
    )?;
    let rows = stmt.query_map(
        params![
            STATUS_BLOCKED,
            STATUS_READY_FOR_REVIEW,
            OWNER,
            i64::try_from(limit).unwrap_or(i64::MAX)
        ],
        |r| {
            Ok(WaitingTask {
                id: r.get(0)?,
                display_id: r.get(1)?,
                title: r.get(2)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

#[cfg(test)]
mod tests {
    use super::super::tests::setup;
    use super::super::*;
    use super::*;

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn make_task(
        db: &crate::pool::Database,
        id: &str,
        initiative: &str,
        title: &str,
        due: Option<&str>,
        assignees: &[String],
    ) {
        db.with_conn(|c| {
            create_task(
                c,
                id,
                initiative,
                &NewTask {
                    title,
                    due_date: due,
                    assignees,
                    created_by: "test",
                    ..Default::default()
                },
            )
        })
        .unwrap();
    }

    #[test]
    fn only_the_owners_open_unshelved_tasks_in_the_window_come_up() {
        let (db, ini) = setup();
        let owner = ["owner".to_string()];
        let agent = ["claude".to_string()];
        make_task(&db, "a", &ini, "Pay rent", Some("2026-12-02"), &owner);
        make_task(&db, "b", &ini, "Agent chore", Some("2026-12-02"), &agent);
        make_task(&db, "c", &ini, "Later", Some("2026-12-20"), &owner);
        make_task(&db, "d", &ini, "No date", None, &owner);
        make_task(&db, "e", &ini, "Done one", Some("2026-12-01"), &owner);
        make_task(&db, "f", &ini, "Shelved", Some("2026-12-01"), &owner);
        db.with_conn(|c| {
            update_task(
                c,
                "e",
                &TaskPatch {
                    status: Some(STATUS_COMPLETE.to_string()),
                    ..Default::default()
                },
                None,
            )?;
            c.execute(
                "UPDATE tasks SET shelved_at = '2026-12-01' WHERE id = 'f'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let got = db
            .with_conn(|c| owner_due(c, day("2026-11-20"), day("2026-12-03"), 10))
            .unwrap();
        let titles: Vec<&str> = got.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Pay rent"]);
        assert_eq!(got[0].due, day("2026-12-02"));
    }

    #[test]
    fn what_waits_on_the_owner_is_blocked_or_in_review_and_theirs() {
        let (db, ini) = setup();
        let owner = ["owner".to_string()];
        let agent = ["claude".to_string()];
        make_task(&db, "a", &ini, "Approve the budget", None, &owner);
        make_task(&db, "b", &ini, "Agent review", None, &agent);
        make_task(&db, "c", &ini, "Not yet", None, &owner);
        for id in ["a", "b"] {
            db.with_conn(|c| {
                update_task(
                    c,
                    id,
                    &TaskPatch {
                        status: Some(STATUS_READY_FOR_REVIEW.to_string()),
                        ..Default::default()
                    },
                    None,
                )
            })
            .unwrap();
        }
        let got = db.with_conn(|c| waiting_on_owner(c, 5)).unwrap();
        let titles: Vec<&str> = got.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Approve the budget"]);
    }
}
