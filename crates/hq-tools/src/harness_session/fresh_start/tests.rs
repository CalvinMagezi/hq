use hq_db::Database;
use hq_db::harness_sessions_registry::settle::{DoneReport, store_done_report};
use hq_db::task_outcomes::{TaskOutcome, insert};
use serde_json::{Value, json};

use super::*;
use crate::harness_session::owner_note::db_with_session;

fn finished(db: &Database) {
    db.with_conn(|c| {
        store_done_report(
            c,
            "hs-1",
            &DoneReport {
                summary: "The monthly report is written.".into(),
                artifacts: vec!["reports/monthly.md".into()],
                ..Default::default()
            },
        )
    })
    .unwrap();
}

/// A call as the ledger holds it: what was read from the cache is inside `input`, what was
/// written to it is not.
fn call(db: &Database, input: i64, cache_write: i64) {
    let mut o = TaskOutcome::now("hs-1", 0, "m", "claude", "harness");
    o.input_tokens = Some(input);
    o.cache_write_tokens = cache_write;
    db.with_conn(|c| insert(c, &o)).unwrap();
}

fn second_task(db: &Database) {
    db.with_conn(|c| {
        hq_db::tasks::create_task(
            c,
            "tk-2",
            "in-1",
            &hq_db::tasks::NewTask {
                title: "Send the reminders",
                created_by: "test",
                ..Default::default()
            },
        )
    })
    .unwrap();
}

fn said(db: &std::sync::Arc<Database>, args: Value, work: Work<'_>) -> Option<String> {
    refusal(db, &args, None, "hs-1", work)
}

#[test]
fn a_helper_still_on_its_work_takes_more_of_it() {
    let db = db_with_session(Some("tk-1"));
    call(&db, 190_000, 5_000);
    assert_eq!(said(&db, json!({}), Work::Prompt), None);
}

#[test]
fn a_finished_heavy_helper_is_passed_over_with_a_note_for_the_next_one() {
    let db = db_with_session(Some("tk-1"));
    finished(&db);
    call(&db, 150_000, 4_000);
    let why = said(&db, json!({}), Work::Prompt).unwrap();
    for part in [
        "about 154k tokens",
        "harness_session_spawn",
        "cwd \"/w\"",
        "keep_context: true",
        "W-001 (Build the report)",
        "The monthly report is written.",
        "reports/monthly.md",
    ] {
        assert!(why.contains(part), "missing {part}: {why}");
    }
    assert_eq!(
        said(&db, json!({ "keep_context": true }), Work::Prompt),
        None
    );
}

#[test]
fn a_finished_small_helper_takes_the_work_and_an_unmeasured_one_does_not() {
    let db = db_with_session(Some("tk-1"));
    finished(&db);
    let why = said(&db, json!({}), Work::Prompt).unwrap();
    assert!(why.contains("all it read for it"), "{why}");

    call(&db, 30_000, 2_000);
    assert_eq!(said(&db, json!({}), Work::Prompt), None);
}

#[test]
fn moving_a_heavy_helper_to_another_task_asks_for_a_fresh_one() {
    let db = db_with_session(Some("tk-1"));
    second_task(&db);
    call(&db, 120_000, 0);
    let why = said(&db, json!({}), Work::Task("tk-2")).unwrap();
    assert!(why.contains("task_id \"tk-2\""), "{why}");
    // The same task by either id is not a move, and neither is a task nobody has.
    assert_eq!(said(&db, json!({}), Work::Task("W-001")), None);
    assert_eq!(said(&db, json!({}), Work::Task("tk-9")), None);
}

#[test]
fn a_caller_with_no_business_with_the_helper_is_told_nothing_about_it() {
    let db = db_with_session(Some("tk-1"));
    finished(&db);
    for mark in [
        super::super::SPAWNED_SESSION_ARG,
        super::super::UNTRUSTED_TURN_ARG,
    ] {
        let value = if mark == super::super::UNTRUSTED_TURN_ARG {
            json!(true)
        } else {
            json!("hs-other")
        };
        let mut args = serde_json::Map::new();
        args.insert(mark.to_string(), value);
        assert_eq!(said(&db, Value::Object(args), Work::Prompt), None, "{mark}");
    }
}
