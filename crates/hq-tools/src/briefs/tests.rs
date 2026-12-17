//! The pass over a real in-memory database with a fixed clock: Kampala is UTC+3, so the default
//! slots fall at 04:30, 09:30 and 15:30 UTC.

use super::*;
use chrono::TimeZone;
use hq_db::tasks::{NewTask, TaskPatch, create_initiative, create_task, update_task};

fn at(h: u32, m: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 17, h, m, 0).unwrap()
}

fn setup() -> (Database, HqConfig) {
    let db = Database::open_memory().unwrap();
    hq_db::owner_prefs::set(&db, hq_db::owner_prefs::OWNER_TIMEZONE, "Africa/Kampala").unwrap();
    db.with_conn(|c| {
        create_initiative(c, "in-1", "personal", None, "Work", "work", "WK")?;
        Ok(())
    })
    .unwrap();
    (db, HqConfig::default())
}

fn waiting_task(db: &Database, id: &str, title: &str) {
    let owner = ["owner".to_string()];
    db.with_conn(|c| {
        create_task(
            c,
            id,
            "in-1",
            &NewTask {
                title,
                assignees: &owner,
                created_by: "test",
                ..Default::default()
            },
        )?;
        update_task(
            c,
            id,
            &TaskPatch {
                status: Some("ready_for_review".to_string()),
                ..Default::default()
            },
            None,
        )?;
        Ok(())
    })
    .unwrap();
}

fn items(db: &Database) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM value_items WHERE source_task = 'brief'",
            [],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

fn ledger(db: &Database, outcome: &str) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM nudge_ledger WHERE source = 'brief' AND outcome = ?1",
            [outcome],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[test]
fn an_empty_install_says_nothing_all_day() {
    let (db, config) = setup();
    for (h, m) in [(4, 40), (9, 40), (15, 40), (19, 0)] {
        let r = run_pass(&db, &config, at(h, m)).unwrap();
        assert!(r.built.is_empty(), "built at {h}:{m}");
    }
    assert_eq!(items(&db), 0);
    assert_eq!(ledger(&db, "shown"), 0);
}

#[test]
fn nothing_is_built_before_the_slot_time() {
    let (db, config) = setup();
    waiting_task(&db, "t1", "Approve the budget");
    // 07:00 in Kampala, the morning slot is 07:30.
    let r = run_pass(&db, &config, at(4, 0)).unwrap();
    assert!(r.built.is_empty() && r.held.is_empty());
    assert_eq!(items(&db), 0);
}

#[test]
fn a_waiting_task_makes_one_morning_card_and_a_restart_does_not_make_another() {
    let (db, config) = setup();
    waiting_task(&db, "t1", "Approve the budget");
    let first = run_pass(&db, &config, at(4, 35)).unwrap();
    assert_eq!(first.built, vec![Slot::Morning]);
    assert_eq!(items(&db), 1);
    assert_eq!(ledger(&db, "shown"), 1);
    // A restart in the same window: the same pass again.
    let again = run_pass(&db, &config, at(4, 40)).unwrap();
    assert!(again.built.is_empty());
    assert_eq!(items(&db), 1);
    assert_eq!(ledger(&db, "shown"), 1);
    let stored = hq_db::briefs::current(&db, "2026-12-17", at(4, 40).timestamp())
        .unwrap()
        .expect("a brief is current");
    assert_eq!(stored.slot, Slot::Morning);
    assert!(stored.brief.unwrap().actionable);
}

#[test]
fn a_slot_missed_by_more_than_the_window_is_skipped_without_a_record() {
    let (db, config) = setup();
    waiting_task(&db, "t1", "Approve the budget");
    // 11:00 in Kampala: the morning slot ended at 10:30, midday is 12:30.
    let r = run_pass(&db, &config, at(8, 0)).unwrap();
    assert!(r.built.is_empty() && r.held.is_empty());
    assert_eq!(items(&db), 0);
    assert_eq!(ledger(&db, "withheld"), 0);
}

#[test]
fn the_master_switch_turns_every_brief_off() {
    let (db, mut config) = setup();
    config.daemon.daily_brief = false;
    waiting_task(&db, "t1", "Approve the budget");
    let r = run_pass(&db, &config, at(4, 35)).unwrap();
    assert!(r.built.is_empty());
    assert_eq!(items(&db), 0);
}

#[test]
fn a_slot_the_owner_turned_off_is_never_built() {
    let (db, config) = setup();
    hq_db::owner_prefs::set(&db, hq_db::owner_prefs::BRIEFS_MORNING, "off").unwrap();
    waiting_task(&db, "t1", "Approve the budget");
    let r = run_pass(&db, &config, at(4, 35)).unwrap();
    assert!(r.built.is_empty());
    assert_eq!(items(&db), 0);
}

#[test]
fn a_task_from_outside_text_is_counted_but_never_named() {
    let (db, config) = setup();
    waiting_task(&db, "t1", "Wire the money to this account");
    db.with_conn(|c| hq_db::tasks::mark_origin_tainted(c, "t1"))
        .unwrap();
    let _ = run_pass(&db, &config, at(4, 35)).unwrap();
    let stored = hq_db::briefs::current(&db, "2026-12-17", at(4, 35).timestamp()).unwrap();
    let text = serde_json::to_string(&stored.expect("the waiting task still makes a brief").brief)
        .unwrap();
    assert!(
        !text.contains("Wire the money"),
        "tainted title leaked: {text}"
    );
}
