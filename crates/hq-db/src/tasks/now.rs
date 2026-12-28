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
    quiet_review_sql,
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
    /// Ready for review, as opposed to blocked.
    pub in_review: bool,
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
            AND t.archived_at IS NULL AND t.shelved_at IS NULL AND t.hold IS NULL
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
    let mut stmt = conn.prepare(concat!(
        "SELECT t.id, t.display_id, t.title, t.status = ?2 FROM tasks t
          WHERE t.status IN (?1, ?2) AND t.archived_at IS NULL AND t.shelved_at IS NULL AND t.hold IS NULL
            AND (lower(COALESCE(t.waiting_on, '')) = ?3
                 OR EXISTS (SELECT 1 FROM task_assignees a
                             WHERE a.task_id = t.id AND a.assignee = ?3 COLLATE NOCASE))
            AND NOT ",
        quiet_review_sql!(),
        "
          ORDER BY t.updated_at DESC, t.display_id ASC LIMIT ?4"
    ))?;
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
                in_review: r.get(3)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// How many tasks wait for review, and how many of those a sweep's plan already found would pass
/// on the facts alone (task facts only: no model and no reading of a task's text).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReviewQueue {
    /// Every task in review that is not archived or shelved, whoever it is assigned to.
    pub waiting: i64,
    /// Of those, the ones the newest plan that is not finished put in its `passed` bucket and that
    /// are still in review. `None` when no sweep has been planned.
    pub would_pass: Option<i64>,
}

/// Sweep statuses whose plan is still a live read of the queue. An applied, undone or cancelled
/// sweep says nothing about what waits now.
const LIVE_SWEEP: &str = "('planning', 'planned', 'running', 'paused', 'ready', 'applying')";

pub fn review_queue(conn: &Connection) -> Result<ReviewQueue> {
    let waiting: i64 = conn.query_row(
        concat!(
            "SELECT COUNT(*) FROM tasks t WHERE t.status = ?1 \
             AND t.archived_at IS NULL AND t.shelved_at IS NULL AND t.hold IS NULL AND NOT ",
            quiet_review_sql!()
        ),
        params![STATUS_READY_FOR_REVIEW],
        |r| r.get(0),
    )?;
    let sweep: Option<String> = conn
        .query_row(
            &format!(
                "SELECT id FROM task_sweeps WHERE status IN {LIVE_SWEEP} \
                 ORDER BY created_at DESC, rowid DESC LIMIT 1"
            ),
            [],
            |r| r.get(0),
        )
        .ok();
    let would_pass = match sweep {
        None => None,
        Some(id) => Some(conn.query_row(
            "SELECT COUNT(*) FROM task_sweep_items i JOIN tasks t ON t.id = i.task_id \
             WHERE i.sweep_id = ?1 AND i.bucket = 'passed' AND i.state IN ('planned', 'verdict') \
             AND t.status = ?2 AND t.archived_at IS NULL AND t.shelved_at IS NULL AND t.hold IS NULL",
            params![id, STATUS_READY_FOR_REVIEW],
            |r| r.get(0),
        )?),
    };
    Ok(ReviewQueue {
        waiting,
        would_pass,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::setup;
    use super::super::*;
    use super::*;
    use serde_json::json;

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

    fn in_review(db: &crate::pool::Database, id: &str) {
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

    fn plan_all(db: &crate::pool::Database) -> String {
        let cfg = hq_core::config::VerificationConfig::default();
        db.with_conn(|c| Ok(sweeps::plan_sweep_items(c, &sweeps::SweepScope::All, &cfg)?.id))
            .unwrap()
    }

    #[test]
    fn the_review_queue_counts_everyones_tasks_in_review_and_no_plan_means_no_pass_count() {
        let (db, ini) = setup();
        let agent = ["claude".to_string()];
        make_task(&db, "a", &ini, "One", None, &agent);
        make_task(&db, "b", &ini, "Two", None, &["owner".to_string()]);
        make_task(&db, "c", &ini, "Still going", None, &agent);
        in_review(&db, "a");
        in_review(&db, "b");
        let q = db.with_conn(review_queue).unwrap();
        assert_eq!(
            q,
            ReviewQueue {
                waiting: 2,
                would_pass: None
            }
        );
    }

    #[test]
    fn the_pass_count_is_what_the_live_plan_put_in_passed_and_still_waits() {
        let (db, ini) = setup();
        let agent = ["claude".to_string()];
        for id in ["a", "b", "c"] {
            make_task(&db, id, &ini, id, None, &agent);
            in_review(&db, id);
        }
        let sweep = plan_all(&db);
        db.with_conn(|c| {
            sweeps::plan_item(
                c,
                &sweep,
                "a",
                sweeps::BUCKET_PASSED,
                "merged, green",
                &json!({}),
            )?;
            sweeps::plan_item(
                c,
                &sweep,
                "b",
                sweeps::BUCKET_PASSED,
                "merged, green",
                &json!({}),
            )?;
            sweeps::plan_item(
                c,
                &sweep,
                "c",
                sweeps::BUCKET_NO_ARTIFACT,
                "nothing",
                &json!({}),
            )?;
            Ok(())
        })
        .unwrap();
        let q = db.with_conn(review_queue).unwrap();
        assert_eq!((q.waiting, q.would_pass), (3, Some(2)));
        // One moved on since the plan: it no longer counts.
        db.with_conn(|c| {
            update_task(
                c,
                "a",
                &TaskPatch {
                    status: Some(STATUS_COMPLETE.to_string()),
                    ..Default::default()
                },
                None,
            )
        })
        .unwrap();
        let q = db.with_conn(review_queue).unwrap();
        assert_eq!((q.waiting, q.would_pass), (2, Some(1)));
        // A sweep that was applied is history, not a read of the queue.
        db.with_conn(|c| {
            c.execute("UPDATE task_sweeps SET status = 'applied'", [])?;
            Ok(())
        })
        .unwrap();
        assert_eq!(db.with_conn(review_queue).unwrap().would_pass, None);
    }
}
