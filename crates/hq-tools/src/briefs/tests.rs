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

fn brief_text(db: &Database, now: DateTime<Utc>) -> String {
    let stored = hq_db::briefs::current(db, "2026-12-17", now.timestamp())
        .unwrap()
        .expect("a brief is current");
    serde_json::to_string(&stored.brief).unwrap()
}

#[test]
fn the_evening_brief_carries_one_night_check_row() {
    let (db, config) = setup();
    waiting_task(&db, "t1", "Approve the budget");
    // 18:45 in Kampala.
    let r = run_pass(&db, &config, at(15, 45)).unwrap();
    assert!(r.built.contains(&Slot::Evening), "{r:?}");
    let text = brief_text(&db, at(15, 45));
    assert!(text.contains("Night check:"), "{text}");
    // A fresh install has no computer and no repository: the row names the first thing.
    assert!(text.contains("No computer is connected"), "{text}");
}

#[test]
fn the_night_check_alone_never_makes_an_evening_brief() {
    let (db, config) = setup();
    let r = run_pass(&db, &config, at(15, 45)).unwrap();
    assert!(r.built.is_empty(), "{r:?}");
    assert_eq!(items(&db), 0);
}

#[test]
fn the_night_check_is_left_off_when_suggestions_are_off() {
    let (db, config) = setup();
    hq_db::owner_prefs::set(&db, hq_db::owner_prefs::BRIEFS_SUGGEST_WORK, "false").unwrap();
    waiting_task(&db, "t1", "Approve the budget");
    let _ = run_pass(&db, &config, at(15, 45)).unwrap();
    assert!(!brief_text(&db, at(15, 45)).contains("Night check:"));
}

#[test]
fn the_morning_brief_says_how_long_a_gate_held_work_overnight() {
    let (db, config) = setup();
    // Raised at 22:30 Kampala the evening before, still waiting at 07:35.
    let raised = at(19, 30) - chrono::Duration::days(1);
    let mut item = hq_core::types::ValueItem::new(
        "session-merge",
        hq_core::types::ValueKind::ActionNeeded,
        "Merge",
        "A merge waits",
    );
    item.created_at = raised;
    item.expires_at = Some(raised + chrono::Duration::days(3));
    hq_db::value_items::insert(&db, &item).unwrap();
    let r = run_pass(&db, &config, at(4, 35)).unwrap();
    assert_eq!(r.built, vec![Slot::Morning]);
    let text = brief_text(&db, at(4, 35));
    assert!(
        text.contains("Held for you overnight: 1 merge (longest 9 h), 1 still waiting"),
        "{text}"
    );
}

#[test]
fn a_gate_that_answered_within_half_an_hour_is_not_a_morning_line() {
    let (db, config) = setup();
    let raised = at(19, 30) - chrono::Duration::days(1);
    let mut item = hq_core::types::ValueItem::new(
        "session-merge",
        hq_core::types::ValueKind::ActionNeeded,
        "Merge",
        "A merge waits",
    );
    item.created_at = raised;
    hq_db::value_items::insert(&db, &item).unwrap();
    db.with_conn(|c| {
        c.execute(
            "UPDATE value_items SET state='engaged', engaged_at=?2 WHERE id=?1",
            rusqlite::params![
                item.id,
                (raised + chrono::Duration::minutes(10)).to_rfc3339()
            ],
        )?;
        Ok(())
    })
    .unwrap();
    waiting_task(&db, "t1", "Approve the budget");
    let _ = run_pass(&db, &config, at(4, 35)).unwrap();
    assert!(!brief_text(&db, at(4, 35)).contains("Held for you overnight"));
}
