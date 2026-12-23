use super::*;
use crate::owner_approvals;
use crate::value_items::{
    Answered, answer_by_id, approve_by_id, consume_approval, gc_expired, insert,
    latest_state_by_dedup, record_engagement_by_token, reopen_answer, set_delivered,
};
use chrono::Duration;
use hq_core::types::{ValueKind, ValueState};

fn db() -> Database {
    Database::open_memory().unwrap()
}

fn card(source: &str, key: &str, hours_left: i64) -> ValueItem {
    let mut item = ValueItem::new(source, ValueKind::ActionNeeded, "t", "b").with_dedup_key(key);
    item.expires_at = Some(Utc::now() + Duration::hours(hours_left));
    item
}

fn count(db: &Database) -> i64 {
    db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM value_items", [], |r| r.get(0))?))
        .unwrap()
}

#[test]
fn the_same_request_asked_from_many_threads_at_once_makes_one_card() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("t.db")).unwrap();
    let gate = std::sync::Barrier::new(8);
    let new = std::thread::scope(|s| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                s.spawn(|| {
                    gate.wait();
                    file(&db, &card("mcp-connector", "connector:g:tool:x", 24)).unwrap()
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().unwrap())
            .filter(|f| *f == Filed::New)
            .count()
    });
    assert_eq!((new, count(&db)), (1, 1));
}

#[test]
fn a_request_is_filed_again_only_once_the_last_one_is_over() {
    let db = db();
    let first = card("session-merge", "merge:1", 24);
    assert_eq!(file(&db, &first).unwrap(), Filed::New);
    assert_eq!(
        file(&db, &card("session-merge", "merge:1", 24)).unwrap(),
        Filed::AlreadyThere
    );
    // A yes nobody has spent yet is still the live one: a second card would bury it.
    assert!(approve_by_id(&db, &first.id).unwrap());
    assert_eq!(
        file(&db, &card("session-merge", "merge:1", 24)).unwrap(),
        Filed::AlreadyThere
    );
    assert!(consume_approval(&db, "merge:1").unwrap());
    let second = card("session-merge", "merge:1", 24);
    assert_eq!(file(&db, &second).unwrap(), Filed::New);
    answer_by_id(&db, &second.id, "dismissed").unwrap();
    assert_eq!(
        file(&db, &card("session-merge", "merge:1", 24)).unwrap(),
        Filed::AlreadyThere,
        "a no lasts as long as its request"
    );
}

#[test]
fn a_held_call_and_its_card_are_written_together() {
    let db = db();
    let args = serde_json::json!({"command": "ls"});
    let call = HeldCall {
        tool: "bash",
        args: &args,
        why: Why::Taint,
        tainted: true,
        taint_source: Some("web_fetch"),
    };
    let item = card(owner_approvals::SOURCE, "owner-approval:web:t:bash:d", 24);
    assert_eq!(file_call(&db, &item, &call).unwrap(), Filed::New);
    let (tool, held, _) = owner_approvals::call_of(&db, &item.id).unwrap().unwrap();
    assert_eq!((tool.as_str(), &held), ("bash", &args));

    let twin = card(owner_approvals::SOURCE, "owner-approval:web:t:bash:d", 24);
    assert_eq!(file_call(&db, &twin, &call).unwrap(), Filed::AlreadyThere);
    let rows: i64 = db
        .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM owner_approvals", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(rows, 1, "no call is kept without a card");
}

#[test]
fn a_late_yes_is_never_recorded_as_a_yes_and_a_late_no_is_taken() {
    let db = db();
    for (key, answer) in [("k:id", 0), ("k:cli", 1), ("k:token", 2)] {
        let item = card("session-command", key, -1);
        insert(&db, &item).unwrap();
        set_delivered(&db, &item.id).unwrap();
        match answer {
            0 => assert_eq!(
                answer_by_id(&db, &item.id, "approved").unwrap(),
                Answered::Settled(ValueState::Expired)
            ),
            1 => assert!(!approve_by_id(&db, &item.id).unwrap()),
            _ => assert!(!record_engagement_by_token(&db, &item.id, "approved").unwrap()),
        }
        assert_eq!(
            latest_state_by_dedup(&db, key).unwrap(),
            Some(ValueState::Expired)
        );
    }
    let no = card("session-command", "k:no", -1);
    insert(&db, &no).unwrap();
    assert_eq!(
        answer_by_id(&db, &no.id, "dismissed").unwrap(),
        Answered::Recorded
    );
}

#[test]
fn only_a_permission_has_to_be_answered_in_time() {
    let db = db();
    let note = card("handoff", "handoff:1", -1);
    insert(&db, &note).unwrap();
    assert_eq!(
        answer_by_id(&db, &note.id, "approved").unwrap(),
        Answered::Recorded
    );
}

#[test]
fn a_lapsed_request_leaves_needs_you_at_the_next_pass_and_other_items_stay() {
    let db = db();
    let late = card("mcp-connector", "connector:g:x", -1);
    let live = card("mcp-connector", "connector:g:y", 1);
    let other = card("handoff", "handoff:1", -1);
    for item in [&late, &live, &other] {
        insert(&db, item).unwrap();
        set_delivered(&db, &item.id).unwrap();
    }
    assert_eq!(gc_expired(&db).unwrap(), 1);
    assert_eq!(waiting(&db).unwrap(), vec![live.id.clone()]);
    assert_eq!(
        latest_state_by_dedup(&db, "handoff:1").unwrap(),
        Some(ValueState::Delivered)
    );
}

#[test]
fn every_kind_of_permission_is_listed_while_it_waits_and_voided_while_unspent() {
    let db = db();
    for source in SOURCES {
        insert(&db, &card(source, &format!("{source}:yes"), 24)).unwrap();
        insert(&db, &card(source, &format!("{source}:open"), 24)).unwrap();
        // Something a producer says, not something it asks.
        let mut said = card(source, &format!("{source}:said"), 24);
        said.kind = ValueKind::Fyi;
        insert(&db, &said).unwrap();
        answer_by_id(&db, &said.id, "approved").unwrap();
        let yes = value_items::latest_item_by_dedup(&db, &format!("{source}:yes"))
            .unwrap()
            .unwrap()
            .0;
        assert!(approve_by_id(&db, &yes).unwrap());
    }
    assert_eq!(waiting(&db).unwrap().len(), SOURCES.len());
    assert_eq!(revoke_unspent(&db).unwrap(), SOURCES.len());
    for source in SOURCES {
        assert!(!consume_approval(&db, &format!("{source}:yes")).unwrap());
    }
    assert_eq!(revoke_unspent(&db).unwrap(), 0);
    assert_eq!(decline_waiting(&db).unwrap(), SOURCES.len());
    assert!(waiting(&db).unwrap().is_empty());
    // A standing yes that was taken back is asked for again; every other request is answered.
    for source in SOURCES {
        for card in ["yes", "open"] {
            let latest =
                value_items::latest_engagement_by_dedup(&db, &format!("{source}:{card}")).unwrap();
            let want = if *source == STANDING_SOURCE {
                RequestState::Ask
            } else {
                RequestState::Declined
            };
            assert_eq!(RequestState::from_latest(latest, Utc::now()), want);
        }
    }
}

#[test]
fn the_condition_names_exactly_the_listed_sources() {
    let named: Vec<&str> = PERMISSION
        .split("IN\n")
        .last()
        .unwrap()
        .split('\'')
        .skip(1)
        .step_by(2)
        .collect();
    let mut listed = SOURCES.to_vec();
    let mut named = named;
    listed.sort_unstable();
    named.sort_unstable();
    assert_eq!(named, listed);
}

#[test]
fn an_answer_can_be_put_back_but_never_a_permission() {
    let db = db();
    let ping = card("reminder", "r:1", 24);
    insert(&db, &ping).unwrap();
    answer_by_id(&db, &ping.id, "approved").unwrap();
    assert!(reopen_answer(&db, &ping.id).unwrap());
    assert_eq!(
        answer_by_id(&db, &ping.id, "approved").unwrap(),
        Answered::Recorded
    );
    let ask = card("session-merge", "merge:1", 24);
    insert(&db, &ask).unwrap();
    answer_by_id(&db, &ask.id, "approved").unwrap();
    assert!(!reopen_answer(&db, &ask.id).unwrap());
}
