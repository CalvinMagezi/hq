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

/// The test's own clock: a card raised a second later than `now` would fall outside the walk.
fn at(secs: i64) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp(secs, 0).unwrap()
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
    let mut card = ValueItem::new(
        "owner-approval",
        ValueKind::ActionNeeded,
        "HQ wants to run a command on laptop",
        "b",
    )
    .owner_only(true);
    card.created_at = at(now);
    let args = json!({"argv": ["git", "push", "origin", "main"]});
    let call = hq_db::approval_requests::HeldCall {
        tool: "host_run",
        args: &args,
        why: hq_db::owner_approvals::Why::Policy,
        tainted: false,
        taint_source: None,
    };
    hq_db::approval_requests::file_call(&db, &card, &call).unwrap();
    assert_eq!(status_json(&db, now)["set_aside"], 1);
    let row = hq_db::charters::end_scope(&db, wa::SCOPE, EndWhy::Stopped, now)
        .unwrap()
        .unwrap();
    hq_tools::charter::tell_owner(&db, &row, now);
    let item = hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending)
        .unwrap()
        .into_iter()
        .find(|i| i.title == "Walk-away is over. 1 thing waits for you")
        .expect("the end summary is in the inbox");
    assert!(
        item.body.contains("carried on without asking 1 time"),
        "{}",
        item.body
    );
    // The open card is what waits, not the call the log remembers.
    assert!(
        item.body
            .contains("HQ wants to run a command on laptop: git push"),
        "{}",
        item.body
    );
    assert!(!item.body.contains("pr_merge"), "{}", item.body);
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

#[test]
fn a_question_is_in_no_list_and_no_count_until_the_end_and_never_rings_by_itself() {
    let db = Database::open_memory().unwrap();
    let now = chrono::Utc::now().timestamp();
    begin(&db, &cfg(), &body(60), now - 60).unwrap();
    for (source, title) in [
        ("owner-approval", "HQ wants to run a command on laptop"),
        ("owner-ask", "Which colour?"),
    ] {
        let mut card = ValueItem::new(source, ValueKind::ActionNeeded, title, "b").owner_only(true);
        card.created_at = at(now);
        hq_db::value_items::insert(&db, &card).unwrap();
    }
    let mut broke = ValueItem::new("disk_watchdog", ValueKind::ActionNeeded, "Disk full", "b");
    broke.created_at = at(now);
    hq_db::value_items::insert(&db, &broke).unwrap();
    let list = || {
        let res = crate::notifications_api::aggregate_notifications(
            &db,
            Some("pending"),
            None,
            50,
            false,
        )
        .unwrap();
        crate::quiet_hold::held(res, &db, None)
    };
    let titles = |r: &crate::notifications_api::NotificationsResponse| {
        r.notifications
            .iter()
            .map(|n| n.title.clone())
            .collect::<Vec<_>>()
    };
    let away = list();
    // Something that broke is not a question: it is there to see, and it does not ring.
    assert_eq!(titles(&away), ["Disk full"]);
    assert_eq!((away.set_aside, away.needs_you_owner_only), (2, 1));
    hq_db::charters::end_scope(&db, wa::SCOPE, EndWhy::Stopped, now + 1).unwrap();
    let back = list();
    assert_eq!(back.notifications.len(), 3);
    assert_eq!((back.set_aside, back.needs_you_owner_only), (0, 3));
    assert!(
        back.notifications.iter().all(|n| !n.alert || n.held),
        "the summary speaks for them"
    );
}

#[test]
fn the_summary_at_the_end_is_what_rings() {
    let rings = |source| crate::web_push::alerts_owner(source, true, false, None, false);
    assert!(rings(hq_tools::charter::BRIEF_SOURCE));
    assert!(!rings("task_x"));
}
