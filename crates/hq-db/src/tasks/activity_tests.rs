//! `last_activity_at` moves for real work and nothing else.

use super::tests::{make, setup};
use super::*;
use crate::pool::Database;

const OLD: &str = "2026-01-05 09:00:00";

fn age(db: &Database, id: &str) {
    db.with_conn(|c| {
        c.execute(
            "UPDATE task_last_activity SET at = ?1 WHERE task_id = ?2",
            params![OLD, id],
        )?;
        Ok(())
    })
    .unwrap();
}

fn get(db: &Database, id: &str) -> Task {
    db.with_conn(|c| get_task(c, id)).unwrap().unwrap()
}

fn moved(db: &Database, id: &str) -> bool {
    get(db, id).last_activity_at != OLD
}

fn run(db: &Database, sql: &str) {
    db.with_conn(|c| {
        c.execute_batch(sql)?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn housekeeping_leaves_it_and_real_work_moves_it() {
    let (db, init) = setup();
    make(&db, "tk-1", &init, None).unwrap();
    assert_eq!(
        get(&db, "tk-1").last_activity_at,
        get(&db, "tk-1").created_at
    );

    age(&db, "tk-1");
    // A bulk rewrite, a shelf, a watch's note and a sweep's status move are not work.
    run(
        &db,
        "UPDATE tasks SET updated_at = datetime('now') WHERE id = 'tk-1'",
    );
    run(
        &db,
        "UPDATE tasks SET shelved_at = datetime('now') WHERE id = 'tk-1'",
    );
    db.with_conn(|c| add_comment(c, "tk-1", "watch-ci", "still red", None))
        .unwrap();
    let sweep = WriteCtx {
        actor: Some(STALE_PASS_ACTOR),
        ..Default::default()
    };
    let to = |status: &str| TaskPatch {
        status: Some(status.to_string()),
        ..Default::default()
    };
    db.with_conn(|c| update_task_as(c, "tk-1", &to(STATUS_IN_PROGRESS), None, &sweep))
        .unwrap();
    assert!(!moved(&db, "tk-1"));

    // A comment is, and it does not make another writer's `if_version` stale.
    let version = get(&db, "tk-1").version;
    db.with_conn(|c| add_comment(c, "tk-1", "ana", "tried it", None))
        .unwrap();
    assert!(moved(&db, "tk-1"));
    assert_eq!(get(&db, "tk-1").version, version);

    age(&db, "tk-1");
    db.with_conn(|c| update_task(c, "tk-1", &to(STATUS_TO_DO), None))
        .unwrap();
    assert!(moved(&db, "tk-1"), "a status move by someone");

    age(&db, "tk-1");
    let title = TaskPatch {
        title: Some("Another title".into()),
        ..Default::default()
    };
    db.with_conn(|c| update_task(c, "tk-1", &title, None))
        .unwrap();
    assert!(moved(&db, "tk-1"), "an edit");

    age(&db, "tk-1");
    db.with_conn(|c| {
        add_checkpoint(
            c,
            "tk-1",
            None,
            "ana",
            &Checkpoint {
                summary: "halfway".into(),
                ..Default::default()
            },
        )
    })
    .unwrap();
    assert!(moved(&db, "tk-1"), "a checkpoint");
}

#[test]
fn activity_sorts_by_work_not_by_the_last_write() {
    let (db, init) = setup();
    make(&db, "tk-old", &init, None).unwrap();
    make(&db, "tk-new", &init, None).unwrap();
    age(&db, "tk-old");
    run(
        &db,
        "UPDATE tasks SET updated_at = datetime('now', '+1 day') WHERE id = 'tk-old'",
    );
    let first = |sort| {
        let filter = TaskFilter {
            sort,
            ..Default::default()
        };
        db.with_conn(|c| list_tasks(c, &filter)).unwrap()[0]
            .id
            .clone()
    };
    assert_eq!(first(TaskSort::Updated), "tk-old");
    assert_eq!(first(TaskSort::Activity), "tk-new");
}

#[test]
fn the_backfill_distrusts_a_minute_that_a_bulk_write_touched() {
    let (db, init) = setup();
    for n in 0..11 {
        make(&db, &format!("tk-{n}"), &init, None).unwrap();
    }
    // Ten rows rewritten in one minute, one edited on its own.
    run(&db, "UPDATE tasks SET created_at = '2026-01-01 00:00:00'");
    run(&db, "UPDATE tasks SET updated_at = '2026-10-11 13:10:00'");
    run(
        &db,
        "UPDATE tasks SET updated_at = '2026-03-02 08:00:00' WHERE id = 'tk-10'",
    );
    run(&db, "DELETE FROM task_last_activity");
    run(&db, include_str!("../../sql/251_task_last_activity.sql"));
    assert_eq!(get(&db, "tk-0").last_activity_at, "2026-01-01 00:00:00");
    assert_eq!(get(&db, "tk-10").last_activity_at, "2026-03-02 08:00:00");
}

#[test]
fn open_work_is_counted_by_age_for_every_initiative() {
    let (db, init) = setup();
    for n in 0..3 {
        make(&db, &format!("tk-{n}"), &init, None).unwrap();
    }
    run(&db, "UPDATE tasks SET created_at = '2026-01-01 00:00:00'");
    run(
        &db,
        "UPDATE task_last_activity SET at = '2026-01-01 00:00:00' WHERE task_id = 'tk-0'",
    );
    run(
        &db,
        "UPDATE task_last_activity SET at = datetime('now', '-10 days') WHERE task_id = 'tk-1'",
    );

    let view = db.with_conn(overview).unwrap();
    assert_eq!(
        view["open_by_age"]["to_do"],
        serde_json::json!([1, 1, 0, 1])
    );
    assert_eq!(view["open_by_age"]["never_touched"], 1);
    let rows = db.with_conn(initiative_ages).unwrap();
    assert_eq!(
        rows,
        [serde_json::json!([
            "Agent HQ", "AGENT-HQ", "to_do", 1, 1, 0, 1, 1
        ])]
    );
}
