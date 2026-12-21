//! Task status hygiene (sql 243): a stray status is repaired and refused, and the lease
//! expiry that runs inside reads does not take the write lock when nothing is stale.

use super::tests::{new_task, setup};
use super::*;
use crate::pool::Database;

#[test]
fn a_status_outside_the_five_is_refused_on_insert_and_update() {
    let (db, initiative) = setup();
    db.with_conn(|c| {
        let insert = c.execute(
            "INSERT INTO tasks (id, initiative_id, display_id, title, status) \
             VALUES ('x', ?1, 'AGENT-HQ-900', 'x', 'done')",
            params![initiative],
        );
        assert!(insert.is_err(), "an unknown status must not be inserted");
        let task = create_task(c, "tk-real", &initiative, &new_task("real", &[]))?;
        let update = c.execute(
            "UPDATE tasks SET status = 'done' WHERE id = ?1",
            params![task.id],
        );
        assert!(update.is_err(), "an unknown status must not be set");
        for status in STATUSES {
            c.execute(
                "UPDATE tasks SET status = ?1 WHERE id = ?2",
                params![status, task.id],
            )?;
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_new_indexes_serve_the_default_list_and_the_claim_rate_limit() {
    let (db, _) = setup();
    db.with_conn(|c| {
        let plan = |sql: &str| -> String {
            let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            rows.join(" | ")
        };
        let by_updated = plan("SELECT id FROM tasks ORDER BY updated_at DESC LIMIT 20");
        assert!(by_updated.contains("idx_tasks_updated"), "{by_updated}");
        let by_actor = plan(
            "SELECT COUNT(*) FROM task_work_sessions WHERE actor = 'a' AND started_at >= '2026-01-01'",
        );
        assert!(
            by_actor.contains("idx_task_work_sessions_actor"),
            "{by_actor}"
        );
        let by_creator = plan("SELECT id FROM tasks WHERE created_by = 'a'");
        assert!(by_creator.contains("idx_tasks_created_by"), "{by_creator}");
        Ok(())
    })
    .unwrap();
}

#[test]
fn expiring_nothing_does_not_wait_for_a_writer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let db = Database::open_unshared(&path).unwrap();
    // Another connection holds the write lock, as a busy helper's transaction would.
    let writer = rusqlite::Connection::open(&path).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = std::time::Instant::now();
    let closed = db.with_conn(|c| expire_stale_leases(c, 1800)).unwrap();
    assert_eq!(closed, 0);
    assert!(
        started.elapsed() < std::time::Duration::from_millis(500),
        "a read waited {:?} behind a writer",
        started.elapsed()
    );
    writer.execute_batch("ROLLBACK").unwrap();
}

#[test]
fn a_silent_lease_is_still_closed() {
    let (db, initiative) = setup();
    db.with_conn(|c| {
        let task = create_task(c, "tk-held", &initiative, &new_task("held", &[]))?;
        c.execute(
            "INSERT INTO task_work_sessions (id, task_id, actor, token_hash, last_heartbeat_at) \
             VALUES ('ws-old', ?1, 'agent', 'h', datetime('now', '-3 hours'))",
            params![task.id],
        )?;
        assert_eq!(expire_stale_leases(c, 1800)?, 1);
        assert_eq!(expire_stale_leases(c, 1800)?, 0);
        Ok(())
    })
    .unwrap();
}
