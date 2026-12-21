use super::*;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;

fn cfg() -> hq_core::config::HqConfig {
    let mut cfg = hq_core::config::HqConfig::default();
    cfg.github_write.repos = vec!["acme/app".into(), "not a repo".into()];
    cfg.agent_host.host_run_work_roots = vec!["/work/projects".into(), "relative".into()];
    cfg
}

fn body(minutes: i64) -> StartBody {
    StartBody {
        minutes,
        note: None,
    }
}

#[test]
fn it_starts_only_for_a_stretch_of_between_five_minutes_and_a_day() {
    let db = Database::open_memory().unwrap();
    let now = 1_000_000;
    for minutes in [0, 4, 24 * 60 + 1, -5] {
        assert!(
            begin(&db, &cfg(), &body(minutes), now).is_err(),
            "{minutes}"
        );
    }
    assert!(hq_db::charters::walk_away_now(&db, now).unwrap().is_none());
    let row = begin(&db, &cfg(), &body(180), now).unwrap();
    assert_eq!(row.ends_at - row.created_at, 3 * 3600);
    assert_eq!(row.scope, wa::SCOPE);
    // It reaches what the owner already allowed: bad entries are left out, not refused.
    assert_eq!(row.repos, vec!["acme/app".to_string()]);
    assert_eq!(row.folders, vec!["/work/projects".to_string()]);
    let c = row.charter().unwrap();
    assert!(c.is_walk_away());
}

#[test]
fn the_status_says_how_long_is_left_the_note_and_what_still_asks() {
    let db = Database::open_memory().unwrap();
    let now = chrono::Utc::now().timestamp();
    let off = status_json(&db, now);
    assert_eq!(off["active"], false);
    assert_eq!(off["floor"].as_array().unwrap().len(), 7);
    begin(
        &db,
        &cfg(),
        &StartBody {
            minutes: 90,
            note: Some("  finish #1468\nand the inbox ".into()),
        },
        now,
    )
    .unwrap();
    let on = status_json(&db, now);
    assert_eq!(on["active"], true);
    assert_eq!(on["minutes_left"], 90);
    assert_eq!(on["note"], "finish #1468 and the inbox");
    assert!(
        on["summary"]
            .as_str()
            .unwrap()
            .contains("carried on without asking 0 times")
    );
}

#[test]
fn plus_one_hour_adds_an_hour_and_never_passes_a_day_from_now() {
    let db = Database::open_memory().unwrap();
    let now = chrono::Utc::now().timestamp();
    let row = begin(&db, &cfg(), &body(60), now).unwrap();
    let latest = now + wa::MAX_HOURS * 3600;
    let end = hq_db::charters::extend(&db, &row.id, wa::EXTEND_SECS, latest, now)
        .unwrap()
        .unwrap();
    assert_eq!(end, now + 7200);
    // Near the day's end: capped.
    let long = begin(&db, &cfg(), &body(24 * 60 - 10), now).unwrap();
    let end = hq_db::charters::extend(&db, &long.id, wa::EXTEND_SECS, latest, now)
        .unwrap()
        .unwrap();
    assert_eq!(end, latest);
    // The charter's own clock reads the same end, so it covers until then and not past it.
    let row = hq_db::charters::get(&db, &long.id).unwrap().unwrap();
    assert_eq!(row.created_at + row.time_limit_secs, latest);
    // Nothing to extend once it is over.
    hq_db::charters::end(&db, &long.id, EndWhy::Stopped, now).unwrap();
    assert!(
        hq_db::charters::extend(&db, &long.id, wa::EXTEND_SECS, latest, now)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_second_start_replaces_the_first_and_stop_ends_it_with_a_summary() {
    let db = Database::open_memory().unwrap();
    let now = chrono::Utc::now().timestamp();
    let first = begin(&db, &cfg(), &body(60), now).unwrap();
    let second = begin(&db, &cfg(), &body(120), now).unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(
        hq_db::charters::walk_away_now(&db, now)
            .unwrap()
            .unwrap()
            .id,
        second.id
    );
    // A call the floor left to the owner and one HQ ran, as the gate logs them.
    hq_db::charters::append(
        &db,
        &second.id,
        ("host_build", "host_run", "", "covered", ""),
        now,
    )
    .unwrap();
    hq_db::charters::append(
        &db,
        &second.id,
        ("floor:merge", "pr_merge", "", "owner", "merging is yours"),
        now,
    )
    .unwrap();
    let row = hq_db::charters::end_scope(&db, wa::SCOPE, EndWhy::Stopped, now)
        .unwrap()
        .unwrap();
    hq_tools::charter::tell_owner(&db, &row, now);
    let item = hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending)
        .unwrap()
        .into_iter()
        .find(|i| i.title == "Walk-away is over")
        .expect("the end summary is in the inbox");
    assert!(
        item.body.contains("carried on without asking 1 time"),
        "{}",
        item.body
    );
    assert!(item.body.contains("pr_merge (merge)"), "{}", item.body);
    assert!(item.body.contains("you stopped it"), "{}", item.body);
    assert!(!hq_db::charters::walking_away(&db, now));
}

#[test]
fn while_walking_away_what_hq_asks_waits_quietly_and_a_message_it_chose_to_send_rings() {
    let db = Database::open_memory().unwrap();
    let now = chrono::Utc::now().timestamp();
    let ask = ValueItem::new("owner-approval", ValueKind::ActionNeeded, "Allow?", "b");
    let notice = ValueItem::new(
        hq_tools::notify::NOTIFY_SOURCE,
        ValueKind::ActionNeeded,
        "Blocked",
        "b",
    );
    let fyi = ValueItem::new("task_x", ValueKind::Fyi, "Done", "b");
    assert!(
        !crate::web_push::walk_away_holds(&db, &ask),
        "not walking away"
    );
    begin(&db, &cfg(), &body(60), now).unwrap();
    assert!(crate::web_push::walk_away_holds(&db, &ask));
    assert!(
        !crate::web_push::walk_away_holds(&db, &notice),
        "notify_owner rings"
    );
    assert!(
        !crate::web_push::walk_away_holds(&db, &fyi),
        "an update is not an ask"
    );
}
