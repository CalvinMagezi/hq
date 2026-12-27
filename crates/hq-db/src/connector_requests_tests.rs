use super::*;
use chrono::Duration;
use hq_core::types::{ValueItem, ValueKind};

const GRANT: &str = "grant-aaaa";

fn card(db: &Database, grant: &str, digest: &str, ttl_minutes: i64) -> String {
    let mut item = ValueItem::new(
        "mcp-connector",
        ValueKind::ActionNeeded,
        "Example wants to run some_send",
        "body",
    )
    .with_dedup_key(format!("{}some_send:{digest}", key_prefix(grant)))
    .owner_only(true);
    item.expires_at = Some(Utc::now() + Duration::minutes(ttl_minutes));
    crate::approval_requests::file(db, &item).unwrap();
    item.id
}

fn state(db: &Database, id: &str) -> State {
    get(db, GRANT, id).unwrap().unwrap().state
}

#[test]
fn a_grant_sees_and_takes_back_only_its_own_requests() {
    let db = Database::open_memory().unwrap();
    let mine = card(&db, GRANT, "one", 60);
    let theirs = card(&db, "grant-bbbb", "one", 60);
    let listed = list(&db, GRANT, 10).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, mine);
    assert_eq!(listed[0].tool, "some_send");
    assert_eq!(listed[0].state, State::Waiting);
    assert!(get(&db, GRANT, &theirs).unwrap().is_none());
    assert!(held_call(&db, GRANT, &theirs).unwrap().is_none());
    assert!(withdraw(&db, GRANT, &theirs, "no").unwrap().is_none());
    assert_eq!(
        get(&db, "grant-bbbb", &theirs).unwrap().unwrap().state,
        State::Waiting
    );
}

#[test]
fn a_withdrawn_request_reads_so_and_counts_against_the_cap() {
    let db = Database::open_memory().unwrap();
    let id = card(&db, GRANT, "one", 60);
    let since = Utc::now() - Duration::minutes(10);
    assert_eq!(withdrawn_since(&db, GRANT, since).unwrap(), 0);
    assert!(withdraw(&db, GRANT, &id, "not needed").unwrap().is_some());
    assert_eq!(state(&db, &id), State::Withdrawn);
    assert_eq!(withdrawn_since(&db, GRANT, since).unwrap(), 1);
    assert!(
        withdraw(&db, GRANT, &id, "again").unwrap().is_none(),
        "once"
    );
}

#[test]
fn an_answer_stands_and_the_run_is_recorded_once() {
    let db = Database::open_memory().unwrap();
    let id = card(&db, GRANT, "one", 60);
    let key = format!("{}some_send:one", key_prefix(GRANT));
    crate::value_items::answer_by_id(&db, &id, "approved").unwrap();
    assert_eq!(state(&db, &id), State::Approved);
    assert!(
        withdraw(&db, GRANT, &id, "too late").unwrap().is_none(),
        "an approved request is not taken back"
    );
    // Nothing is recorded before the approval is spent.
    record_run(&db, &key, Run::Ok, None).unwrap();
    assert_eq!(state(&db, &id), State::Approved);
    assert!(crate::value_items::consume_approval(&db, &key).unwrap());
    assert_eq!(state(&db, &id), State::Started);
    record_run(&db, &key, Run::Error, Some("the server said no")).unwrap();
    record_run(&db, &key, Run::Ok, None).unwrap();
    let request = get(&db, GRANT, &id).unwrap().unwrap();
    assert_eq!(request.state, State::Failed);
    assert_eq!(request.detail.as_deref(), Some("the server said no"));
}

#[test]
fn a_no_carries_the_owners_note_and_a_late_card_reads_lapsed() {
    let db = Database::open_memory().unwrap();
    let id = card(&db, GRANT, "one", 60);
    assert!(set_owner_note(&db, &id, "  wrong\naddress ").unwrap());
    assert_eq!(
        get(&db, GRANT, &id).unwrap().unwrap().owner_note,
        None,
        "a note is not read until the no is in"
    );
    crate::value_items::answer_by_id(&db, &id, "dismissed").unwrap();
    let request = get(&db, GRANT, &id).unwrap().unwrap();
    assert_eq!(request.state, State::Declined);
    assert_eq!(request.owner_note.as_deref(), Some("wrong address"));

    let late = card(&db, GRANT, "two", -1);
    assert_eq!(state(&db, &late), State::Lapsed);
}
