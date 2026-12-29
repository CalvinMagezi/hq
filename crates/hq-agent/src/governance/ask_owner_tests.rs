use super::*;
use hq_core::types::ValueState;
use std::time::Duration;

thread_local! {
    /// Set by a test that answers inside the wait: on a loaded machine a few polls are over before
    /// the answer is written.
    pub(super) static PATIENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn tool_in(scope: &str) -> (AskOwnerTool, Arc<hq_db::Database>) {
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let approval = OwnerApproval::new(db.clone(), scope);
    (AskOwnerTool::new(approval, TaintTracker::new()), db)
}

fn tool() -> (AskOwnerTool, Arc<hq_db::Database>) {
    tool_in("web:t1")
}

fn args() -> Value {
    json!({
        "title": "Next for the launcher",
        "context": "Two tasks are free.",
        "questions": [{
            "id": "next",
            "header": "Next step",
            "question": "What should HQ do next?",
            "options": [
                {"id": "a", "label": "Start 023 and 024", "recommended": true,
                 "consequence": "Starts 2 helpers now"},
                {"id": "b", "label": "Review 019 first"}
            ]
        }]
    })
}

/// What the Inbox's answer route does: store the answers, then sign the card.
fn answer(db: &hq_db::Database, ask_id: &str, answers: Value) {
    let ask = owner_asks::get(db, ask_id).unwrap().unwrap();
    let questions: Vec<AskQuestion> = serde_json::from_str(&ask.questions_json).unwrap();
    let valid = hq_core::ask::validate_answers(&questions, &answers).unwrap();
    assert!(
        owner_asks::record_answers(
            db,
            ask_id,
            &serde_json::to_string(&valid).unwrap(),
            chrono::Utc::now().timestamp()
        )
        .unwrap()
    );
    assert!(matches!(
        value_items::answer_by_id(db, ask.item_id.as_deref().unwrap(), "approved").unwrap(),
        value_items::Answered::Recorded
    ));
    super::super::owner_approval::ring_answer_bell();
}

fn dismiss(db: &hq_db::Database, ask_id: &str) {
    let ask = owner_asks::get(db, ask_id).unwrap().unwrap();
    value_items::answer_by_id(db, ask.item_id.as_deref().unwrap(), "dismissed").unwrap();
}

#[tokio::test]
async fn an_unanswered_ask_parks_with_its_card_row_and_parked_call() {
    let (tool, db) = tool();
    let said = tool.call(&args()).await.unwrap();
    assert_eq!(said["status"], "parked", "{said}");
    let id = said["ask_id"].as_str().unwrap();
    let ask = owner_asks::get(&db, id).unwrap().unwrap();
    assert!(
        ask.dedup_key
            .starts_with("owner-approval:web:t1:ask_owner:"),
        "{}",
        ask.dedup_key
    );
    assert_eq!(ask.title, "Next for the launcher");
    assert_eq!(ask.risk, "R1");
    let parked = hq_db::parked_calls::get(&db, &ask.dedup_key)
        .unwrap()
        .unwrap();
    assert_eq!(parked.status, "parked");
    assert_eq!(parked.tool, ASK_OWNER_TOOL);
    let cards = value_items::list_by_state(&db, ValueState::Pending).unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].title, "Next for the launcher");
    assert!(cards[0].owner_only);
}

#[tokio::test]
async fn an_answer_inside_the_wait_comes_back_at_once_and_parks_nothing() {
    PATIENT.set(true);
    let (tool, db) = tool();
    let db2 = db.clone();
    let answering = tokio::spawn(async move {
        for _ in 0..1000 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let pending = value_items::list_by_state(&db2, ValueState::Pending).unwrap();
            if let Some(card) = pending.first() {
                let ask = owner_asks::get_by_item(&db2, &card.id).unwrap().unwrap();
                answer(&db2, &ask.id, json!({"next": {"options": ["a"]}}));
                return;
            }
        }
        panic!("no card appeared");
    });
    let said = tool.call(&args()).await.unwrap();
    answering.await.unwrap();
    assert_eq!(said["status"], "answered", "{said}");
    assert_eq!(said["answers"]["next"]["options"][0], "a");
    assert!(
        said["summary"]
            .as_str()
            .unwrap()
            .contains("Start 023 and 024")
    );
    assert!(hq_db::parked_calls::list_parked(&db).unwrap().is_empty());
    assert_eq!(hq_db::parked_calls::count_parked(&db, "web:t1").unwrap(), 0);
}

#[tokio::test]
async fn a_late_answer_is_read_with_check_and_stays_the_same() {
    let (tool, db) = tool();
    let id = tool.call(&args()).await.unwrap()["ask_id"]
        .as_str()
        .unwrap()
        .to_string();
    let waiting = tool
        .call(&json!({"action": "check", "ask_id": id}))
        .await
        .unwrap();
    assert_eq!(waiting["status"], "waiting");
    answer(
        &db,
        &id,
        json!({"next": {"options": [], "other": "Do 025 instead"}}),
    );
    for _ in 0..2 {
        let said = tool
            .call(&json!({"action": "check", "ask_id": id}))
            .await
            .unwrap();
        assert_eq!(said["status"], "answered");
        assert_eq!(said["answers"]["next"]["other"], "Do 025 instead");
        assert!(
            said["summary"]
                .as_str()
                .unwrap()
                .contains("the owner's own words: \"Do 025 instead\"")
        );
    }
}

#[tokio::test]
async fn a_dismissed_ask_is_declined_and_a_stranger_id_is_expired() {
    let (tool, db) = tool();
    let id = tool.call(&args()).await.unwrap()["ask_id"]
        .as_str()
        .unwrap()
        .to_string();
    dismiss(&db, &id);
    let said = tool
        .call(&json!({"action": "check", "ask_id": id}))
        .await
        .unwrap();
    assert_eq!(said["status"], "declined");
    let said = tool
        .call(&json!({"action": "check", "ask_id": "0".repeat(ID_CHARS)}))
        .await
        .unwrap();
    assert_eq!(said["status"], "expired");
    assert!(
        tool.call(&json!({"action": "check", "ask_id": "../x"}))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn another_chats_ask_is_not_readable() {
    let (tool, db) = tool();
    let id = tool.call(&args()).await.unwrap()["ask_id"]
        .as_str()
        .unwrap()
        .to_string();
    let other = AskOwnerTool::new(
        OwnerApproval::new(db.clone(), "web:t2"),
        TaintTracker::new(),
    );
    let said = other
        .call(&json!({"action": "check", "ask_id": id}))
        .await
        .unwrap();
    assert_eq!(said["status"], "expired");
}

#[tokio::test]
async fn an_unattended_turn_may_ask_and_does_not_wait() {
    let (tool, db) = tool();
    tool.taint.set_unattended();
    let started = std::time::Instant::now();
    let said = tool.call(&args()).await.unwrap();
    assert!(started.elapsed() < Duration::from_millis(100));
    assert_eq!(said["status"], "parked");
    assert_eq!(
        value_items::list_by_state(&db, ValueState::Pending)
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_chat_nothing_can_resume_is_told_waiting_not_parked() {
    let (tool, db) = tool_in("web:new");
    let said = tool.call(&args()).await.unwrap();
    assert_eq!(said["status"], "waiting");
    assert!(hq_db::parked_calls::list_parked(&db).unwrap().is_empty());
}

#[tokio::test]
async fn bad_arguments_are_refused_before_any_card() {
    let (tool, db) = tool();
    for bad in [
        json!({}),
        json!({"title": "t", "questions": []}),
        json!({"title": "t", "questions": [{"question": "q", "options": [{"label": "only"}]}]}),
    ] {
        assert!(tool.call(&bad).await.is_err(), "{bad}");
    }
    assert!(
        value_items::list_by_state(&db, ValueState::Pending)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_chat_with_too_many_parked_asks_gets_no_more_cards() {
    let (tool, db) = tool();
    let bound = hq_db::parked_calls::MAX_PARKED_PER_CHAT;
    for _ in 0..bound {
        let said = tool.call(&args()).await.unwrap();
        assert_eq!(said["status"], "parked");
    }
    let err = tool.call(&args()).await.unwrap_err();
    assert!(err.contains("already parked"), "{err}");
    // The refused ask left no card and no row behind.
    assert_eq!(
        value_items::list_by_state(&db, ValueState::Pending)
            .unwrap()
            .len() as i64,
        bound
    );
}

#[tokio::test]
async fn five_cards_waiting_in_a_chat_that_cannot_park_stop_the_sixth() {
    let (tool, _db) = tool_in("web:new");
    for _ in 0..MAX_WAITING_APPROVALS {
        assert_eq!(tool.call(&args()).await.unwrap()["status"], "waiting");
    }
    let err = tool.call(&args()).await.unwrap_err();
    assert!(err.contains("already wait"), "{err}");
}

#[tokio::test]
async fn an_answer_never_lets_another_call_through() {
    let (tool, db) = tool();
    let id = tool.call(&args()).await.unwrap()["ask_id"]
        .as_str()
        .unwrap()
        .to_string();
    answer(&db, &id, json!({"next": {"options": ["a"]}}));
    let prefix = super::super::owner_approval_prefix("web:t1");
    for tool_name in ["bash", "host_run", "config_edit", ASK_OWNER_TOOL] {
        let key = format!(
            "{prefix}{tool_name}:{}",
            hq_core::approval_key::args_digest(&json!({}))
        );
        assert_eq!(
            value_items::approval_gate(&db, &key).unwrap(),
            value_items::ApprovalGate::Pending(value_items::RequestState::Ask),
            "{tool_name}"
        );
    }
    assert!(!super::super::needs_owner(ASK_OWNER_TOOL, "", &args()));
}

#[tokio::test]
async fn a_sensitive_option_is_shown_but_the_risk_is_raised_and_no_default_allowed() {
    let (tool, db) = tool();
    let mut a = args();
    a["questions"][0]["options"][0]["label"] = json!("Delete the old branch");
    let id = tool.call(&a).await.unwrap()["ask_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(owner_asks::get(&db, &id).unwrap().unwrap().risk, "R2");
    a["default_after"] = json!({"option": "a"});
    assert!(tool.call(&a).await.is_err());
}
