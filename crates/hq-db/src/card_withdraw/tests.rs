use super::*;
use crate::value_items::{self, RequestState};
use hq_core::types::{ValueItem, ValueKind};

const MINE: &str = "owner-approval:web:t1:";

fn prefixes() -> Vec<String> {
    vec![MINE.to_string()]
}

fn card(db: &Database, key: &str) -> String {
    let item = ValueItem::new("owner-approval", ValueKind::ActionNeeded, "A card", "body")
        .with_dedup_key(key)
        .owner_only(true);
    value_items::insert(db, &item).unwrap();
    item.id
}

fn park(db: &Database, key: &str) {
    let later = Utc::now().timestamp() + 3600;
    crate::parked_calls::park(db, "web:t1", key, "bash", "{}", false, later).unwrap();
}

fn state_of(db: &Database, key: &str) -> RequestState {
    let latest = value_items::latest_engagement_by_dedup(db, key).unwrap();
    RequestState::from_latest(latest, Utc::now())
}

#[test]
fn a_withdrawn_card_is_not_a_decline_and_its_parked_call_ends() {
    let db = Database::open_memory().unwrap();
    let key = format!("{MINE}bash:abc");
    let id = card(&db, &key);
    park(&db, &key);
    assert_eq!(open(&db, &prefixes()).unwrap()[0].tool, "bash");

    let gone = withdraw(&db, &prefixes(), &id, "found it\nin the vault").unwrap();
    assert_eq!(gone.unwrap().id, id);
    assert!(open(&db, &prefixes()).unwrap().is_empty());
    assert!(crate::parked_calls::list_parked(&db).unwrap().is_empty());
    assert!(was_withdrawn(&db, &id).unwrap());
    // Asked again, it asks again; nothing is left to spend.
    assert_eq!(state_of(&db, &key), RequestState::Ask);
    assert!(!value_items::consume_approval(&db, &key).unwrap());
    let reason: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT expired_reason FROM value_items WHERE id = ?1",
                [&id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(reason, "hq_cleared:withdrawn: found it in the vault");
}

#[test]
fn only_the_callers_own_waiting_cards_can_be_closed() {
    let db = Database::open_memory().unwrap();
    let other = card(&db, "owner-approval:web:t2:bash:abc");
    let sign_in = card(&db, "device-sign-in:phone");
    // `_` in a prefix is a letter, not a wildcard.
    let lookalike = card(&db, "owner-approval:web:tX:bash:abc");
    for id in [&other, &sign_in, &lookalike] {
        assert!(withdraw(&db, &prefixes(), id, "no").unwrap().is_none());
    }
    assert!(
        withdraw(
            &db,
            &["owner-approval:web:t_:".to_string()],
            &lookalike,
            "no"
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn an_answer_the_owner_gave_first_stands() {
    let db = Database::open_memory().unwrap();
    let key = format!("{MINE}bash:abc");
    let id = card(&db, &key);
    value_items::answer_by_id(&db, &id, "approved").unwrap();
    assert!(withdraw(&db, &prefixes(), &id, "late").unwrap().is_none());
    assert_eq!(withdraw_key(&db, &key, "late").unwrap(), 0);
    assert!(!was_withdrawn(&db, &id).unwrap());
}

#[test]
fn a_restored_card_parks_its_call_again() {
    let db = Database::open_memory().unwrap();
    let key = format!("{MINE}bash:abc");
    let id = card(&db, &key);
    park(&db, &key);
    assert_eq!(withdraw_key(&db, &key, "it ran").unwrap(), 1);
    assert!(crate::inbox_tidy::restore_expired_item(&db, &id).unwrap());
    assert_eq!(open(&db, &prefixes()).unwrap().len(), 1);
    assert_eq!(crate::parked_calls::list_parked(&db).unwrap().len(), 1);
}
