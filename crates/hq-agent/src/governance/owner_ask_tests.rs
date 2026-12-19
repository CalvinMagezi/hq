use super::*;
use hq_core::types::ValueState;
use hq_db::owner_asks;
use hq_db::value_items;

fn tool() -> (OwnerAskTool, Arc<hq_db::Database>) {
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let approval = OwnerApproval::new(db.clone(), "web:t1");
    (OwnerAskTool::new(approval, TaintTracker::new()), db)
}

fn answer(db: &hq_db::Database, ask_id: &str, option: &str) {
    let ask = owner_asks::get(db, ask_id).unwrap().unwrap();
    let json =
        serde_json::to_string(&json!({"answer": {"options": [option], "other": null}})).unwrap();
    assert!(owner_asks::record_answers(db, ask_id, &json, 1).unwrap());
    value_items::answer_by_id(db, ask.item_id.as_deref().unwrap(), "approved").unwrap();
}

#[tokio::test]
async fn a_question_raises_one_card_in_this_chat_and_parks() {
    let (tool, db) = tool();
    let said = tool
        .call(&json!({"question": "Publish the post?"}))
        .await
        .unwrap();
    assert_eq!(said["answer"], "waiting");
    let cards = value_items::list_by_state(&db, ValueState::Pending).unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].title, "Publish the post?");
    let key = cards[0].dedup_key.clone().unwrap();
    assert_eq!(super::super::approval_scope(&key), Some("web:t1"));
    let ask = owner_asks::get_by_key(&db, &key).unwrap().unwrap();
    assert_eq!(ask.id, said["id"]);
    assert_eq!(
        hq_db::parked_calls::get(&db, &key).unwrap().unwrap().status,
        "parked"
    );
}

#[tokio::test]
async fn yes_and_no_are_read_with_check_and_stay_the_same() {
    let (tool, db) = tool();
    let first = tool
        .call(&json!({"question": "Delete the old branch?"}))
        .await
        .unwrap();
    let id = first["id"].as_str().unwrap().to_string();
    answer(&db, &id, "yes");
    for _ in 0..2 {
        let said = tool
            .call(&json!({"action": "check", "id": id}))
            .await
            .unwrap();
        assert_eq!(said["answer"], "yes");
    }
    let second = tool
        .call(&json!({"question": "Publish it?"}))
        .await
        .unwrap();
    let id = second["id"].as_str().unwrap().to_string();
    let ask = owner_asks::get(&db, &id).unwrap().unwrap();
    value_items::answer_by_id(&db, ask.item_id.as_deref().unwrap(), "dismissed").unwrap();
    let said = tool
        .call(&json!({"action": "check", "id": id}))
        .await
        .unwrap();
    assert_eq!(
        said["answer"], "no",
        "a dismissal reads as no, as it always did"
    );
}

#[tokio::test]
async fn an_unanswered_id_is_expired_not_no() {
    let (tool, _db) = tool();
    let id = "0".repeat(32);
    let said = tool
        .call(&json!({"action": "check", "id": id}))
        .await
        .unwrap();
    assert_eq!(said["answer"], "expired");
}

#[tokio::test]
async fn a_check_needs_a_real_id_and_a_question_is_bounded() {
    let (tool, _db) = tool();
    assert!(
        tool.call(&json!({"action": "check", "id": "../x"}))
            .await
            .is_err()
    );
    assert!(
        tool.call(&json!({"question": "x".repeat(301)}))
            .await
            .is_err()
    );
    assert!(tool.call(&json!({})).await.is_err());
}
