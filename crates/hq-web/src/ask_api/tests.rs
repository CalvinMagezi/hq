use super::*;
use hq_agent::governance::{AskOwnerTool, OwnerApproval, TaintTracker};
use hq_core::ask::AskSpec;
use hq_core::types::ValueState;

fn private_key_dir() {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    // SAFETY: set once to one value before any approval is signed.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", dir.path().join("config.yaml")) };
}

fn new_state() -> Arc<WsState> {
    private_key_dir();
    Arc::new(WsState::new(
        std::env::temp_dir().join(format!("hq-ask-test-{}", uuid::Uuid::new_v4())),
        None,
    ))
}

/// A question that is parked at once: the tool's usual minute of waiting for the owner is no part
/// of what these tests check.
fn args() -> Value {
    json!({
        "wait_seconds": 0,
        "title": "Next for the launcher",
        "context": "Two tasks are free.",
        "questions": [{
            "id": "next",
            "header": "Next step",
            "question": "What should HQ do next?",
            "options": [
                {"id": "a", "label": "Start 023 and 024", "recommended": true},
                {"id": "b", "label": "Review 019 first"}
            ]
        }]
    })
}

/// Asks through the real tool, as a turn in the chat `thread` would, and returns the ask id.
async fn ask(state: &Arc<WsState>, thread: &str, args: &Value) -> String {
    let approval = OwnerApproval::new(Arc::new(state.db.clone()), format!("web:{thread}"));
    let tool = AskOwnerTool::new(approval, TaintTracker::new());
    let said = tool.call(args).await.unwrap();
    said["ask_id"].as_str().unwrap().to_string()
}

fn item_of(state: &Arc<WsState>, ask_id: &str) -> String {
    owner_asks::get(&state.db, ask_id)
        .unwrap()
        .unwrap()
        .item_id
        .unwrap()
}

fn listed(state: &Arc<WsState>, ask_id: &str) -> crate::notifications_api::NotificationItem {
    let item = item_of(state, ask_id);
    crate::notifications_api::aggregate_notifications(&state.db, None, None, 50, true)
        .unwrap()
        .notifications
        .into_iter()
        .find(|n| n.id == format!("val_{item}"))
        .expect("the ask is listed")
}

#[tokio::test]
async fn a_waiting_ask_is_listed_with_its_card_and_no_approval() {
    let state = new_state();
    let id = ask(&state, "t1", &args()).await;
    let n = listed(&state, &id);
    assert!(n.metadata.approval.is_none(), "never an approval card");
    assert_eq!(n.actions, ["ask_answer", "snooze", "dismiss"]);
    assert!(n.owner_only);
    assert_eq!(n.chat.as_deref(), Some("t1"));
    let card = n.metadata.ask.unwrap();
    assert_eq!(card["ask_id"], id.as_str());
    assert_eq!(card["status"], "parked");
    assert_eq!(card["risk"], "R1");
    assert_eq!(card["urgency"], "today");
    assert_eq!(card["questions"][0]["options"][0]["recommended"], true);
    assert_eq!(card["quick"]["question_id"], "next");
    assert_eq!(card["quick"]["options"][0]["id"], "a");
    assert!(card.get("answers").is_none());
    assert_eq!(n.notice_words.unwrap()["label"], "HQ has a question");
}

#[tokio::test]
async fn the_answer_is_checked_stored_and_signs_the_card() {
    let state = new_state();
    let id = ask(&state, "t1", &args()).await;
    for bad in [
        json!({}),
        json!({"next": {"options": ["zzz"]}}),
        json!({"next": {"options": ["a", "b"]}}),
        json!("a"),
    ] {
        let err = answer(&state, &id, &bad).await.unwrap_err();
        assert_eq!(err.status(), axum::http::StatusCode::BAD_REQUEST, "{bad}");
    }
    assert!(
        owner_asks::get(&state.db, &id)
            .unwrap()
            .unwrap()
            .answers_json
            .is_none(),
        "a refused answer stores nothing"
    );
    answer(&state, &id, &json!({"next": {"options": ["b"]}}))
        .await
        .unwrap();
    let n = listed(&state, &id);
    assert!(n.actions.is_empty());
    let card = n.metadata.ask.unwrap();
    assert_eq!(card["status"], "answered");
    assert_eq!(card["answers"]["next"]["options"][0], "b");
    // A second answer is a conflict and does not change the first.
    let err = answer(&state, &id, &json!({"next": {"options": ["a"]}}))
        .await
        .unwrap_err();
    assert_eq!(err.status(), axum::http::StatusCode::CONFLICT);
    let again = listed(&state, &id).metadata.ask.unwrap();
    assert_eq!(again["answers"]["next"]["options"][0], "b");
}

#[tokio::test]
async fn typed_words_are_kept_as_typed() {
    let state = new_state();
    let id = ask(&state, "t1", &args()).await;
    answer(
        &state,
        &id,
        &json!({"next": {"options": [], "other": "Start 025 instead"}}),
    )
    .await
    .unwrap();
    let card = listed(&state, &id).metadata.ask.unwrap();
    assert_eq!(card["answers"]["next"]["other"], "Start 025 instead");
}

#[tokio::test]
async fn a_dismissed_or_unknown_ask_is_a_conflict_or_not_found() {
    let state = new_state();
    let id = ask(&state, "t1", &args()).await;
    value_items::answer_by_id(&state.db, &item_of(&state, &id), "dismissed").unwrap();
    let err = answer(&state, &id, &json!({"next": {"options": ["a"]}}))
        .await
        .unwrap_err();
    assert_eq!(err.status(), axum::http::StatusCode::CONFLICT);
    let card = listed(&state, &id).metadata.ask.unwrap();
    assert_eq!(card["status"], "declined");
    let err = answer(&state, "nope", &json!({})).await.unwrap_err();
    assert_eq!(err.status(), axum::http::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn snoozing_sets_it_aside_and_keeps_it_open() {
    let state = new_state();
    let id = ask(&state, "t1", &args()).await;
    let now = chrono::Utc::now().timestamp();
    let resp = snooze_handler(
        State(state.clone()),
        AxumPath(id.clone()),
        Some(Json(SnoozeBody { minutes: Some(30) })),
    )
    .await;
    assert_eq!(resp.status(), axum::http::StatusCode::OK);
    let card = listed(&state, &id).metadata.ask.unwrap();
    assert_eq!(card["status"], "snoozed");
    let until = card["snoozed_until"].as_i64().unwrap();
    assert!((now + 29 * 60..=now + 31 * 60).contains(&until), "{until}");
    // Still answerable; answering clears the snooze.
    answer(&state, &id, &json!({"next": {"options": ["a"]}}))
        .await
        .unwrap();
    assert_eq!(
        listed(&state, &id).metadata.ask.unwrap()["status"],
        "answered"
    );
    let resp = snooze_handler(State(state), AxumPath(id), None).await;
    assert_eq!(resp.status(), axum::http::StatusCode::CONFLICT);
}

#[tokio::test]
async fn a_plain_approve_of_an_ask_is_refused_and_a_dismiss_is_not() {
    let state = new_state();
    let id = ask(&state, "t1", &args()).await;
    let item = item_of(&state, &id);
    for action in ["approve", "engage", "approve_folder"] {
        assert!(guard(&state.db, &item, action).is_err(), "{action}");
    }
    for action in ["dismiss", "reject"] {
        assert!(guard(&state.db, &item, action).is_ok(), "{action}");
    }
    // Any other item is left to the other guards.
    let other = hq_core::types::ValueItem::new(
        "owner-approval",
        hq_core::types::ValueKind::ActionNeeded,
        "t",
        "b",
    );
    value_items::insert(&state.db, &other).unwrap();
    assert!(guard(&state.db, &other.id, "approve").is_ok());
}

#[tokio::test]
async fn a_sensitive_ask_has_no_lock_screen_button_and_a_higher_tier() {
    let state = new_state();
    let mut a = args();
    a["questions"][0]["options"][0]["label"] = json!("Delete the old branch");
    let id = ask(&state, "t1", &a).await;
    let n = listed(&state, &id);
    let card = n.metadata.ask.unwrap();
    assert_eq!(card["risk"], "R2");
    assert!(card.get("quick").is_none());
    assert_eq!(n.notice_words.unwrap()["tier"], "R2");
}

#[tokio::test]
async fn the_resume_text_names_the_answers_and_marks_typed_words_as_the_owners() {
    let state = new_state();
    let id = ask(&state, "t1", &args()).await;
    let key = owner_asks::get(&state.db, &id).unwrap().unwrap().dedup_key;
    let declined = resume_text(&state.db, &key, true).unwrap();
    assert!(
        declined.contains("dismissed without an answer"),
        "{declined}"
    );
    answer(
        &state,
        &id,
        &json!({"next": {"options": [], "other": "do 025"}}),
    )
    .await
    .unwrap();
    let text = resume_text(&state.db, &key, true).unwrap();
    assert!(text.contains("was answered"), "{text}");
    assert!(text.contains("the owner's own words: \"do 025\""), "{text}");
    assert!(resume_text(&state.db, "owner-approval:web:t1:ask_owner:gone", true).is_none());
    let _ = ValueState::Pending;
}

#[tokio::test]
async fn only_an_urgent_sensitive_question_may_buzz_in_quiet_hours() {
    use hq_core::types::{ValueItem, ValueKind};
    let state = new_state();
    let card = |id: &str| {
        let mut item = ValueItem::new("owner-ask", ValueKind::ActionNeeded, "t", "b");
        item.id = item_of(&state, id);
        item
    };
    let rings = |id: &str| crate::web_push::rings_in_sleep(&state.db, &card(id));

    let mut sensitive = args();
    sensitive["questions"][0]["options"][0]["label"] = json!("Delete the old branch");
    sensitive["urgency"] = json!("now");
    let urgent = ask(&state, "t1", &sensitive).await;
    assert!(rings(&urgent));

    // Urgent but harmless, sensitive but not urgent: both wait for the morning.
    let mut harmless = args();
    harmless["urgency"] = json!("now");
    assert!(!rings(&ask(&state, "t1", &harmless).await));
    sensitive["urgency"] = json!("today");
    assert!(!rings(&ask(&state, "t1", &sensitive).await));
    // A card that is not an ask never rings in sleep.
    let other = ValueItem::new("tip", ValueKind::ActionNeeded, "t", "b");
    assert!(!crate::web_push::rings_in_sleep(&state.db, &other));
}

fn held_at(state: &Arc<WsState>, ask_id: &str, window: Option<&str>, hour: u32) -> bool {
    use chrono::TimeZone;
    let mut n = listed(state, ask_id);
    let now = chrono::Utc
        .with_ymd_and_hms(2030, 1, 1, hour, 0, 0)
        .unwrap();
    crate::quiet_hold::mark(&state.db, window, now, std::slice::from_mut(&mut n));
    n.held
}

#[tokio::test]
async fn an_ask_is_held_back_from_the_phone_only_in_quiet_hours() {
    let state = new_state();
    let id = ask(&state, "t1", &args()).await;
    assert!(held_at(&state, &id, Some("21:00-07:00"), 23), "asleep");
    assert!(!held_at(&state, &id, Some("21:00-07:00"), 12), "awake");
    assert!(!held_at(&state, &id, None, 23), "no quiet hours");
}

#[tokio::test]
async fn an_urgent_ask_with_a_serious_risk_still_gets_through_at_night() {
    let state = new_state();
    let mut urgent = args();
    urgent["urgency"] = json!("now");
    urgent["questions"][0]["options"][0]["label"] = json!("Delete the old branch");
    let id = ask(&state, "t1", &urgent).await;
    assert!(!held_at(&state, &id, Some("21:00-07:00"), 23));
    // Urgent but harmless waits for the morning like the rest.
    let mut mild = args();
    mild["urgency"] = json!("now");
    let id = ask(&state, "t2", &mild).await;
    assert!(held_at(&state, &id, Some("21:00-07:00"), 23));
}

#[tokio::test]
async fn a_sign_in_number_is_on_the_card_and_nowhere_else() {
    let state = new_state();
    let approval = OwnerApproval::new(Arc::new(state.db.clone()), "web:t1".to_string());
    let spec = AskSpec::sign_in_waiting("Microsoft", Some("42"), "Azure login.");
    let (ask, _, _) = AskOwnerTool::new(approval, TaintTracker::new())
        .ask(&spec, Some(0))
        .await
        .unwrap();
    let n = listed(&state, &ask.id);
    assert!(!format!("{} {:?}", n.title, n.notice_words).contains("42"));
    let card = n.metadata.ask.unwrap();
    assert_eq!(card["sign_in"]["number"], "42");
    assert_eq!(card["sign_in"]["site"], "Microsoft");
    assert!(card["questions"][0].get("sign_in").is_none());
    assert_eq!(card["quick"]["options"][0]["id"], "again");
    assert!(!ask.title.contains("42") && !ask.context.contains("42"));
}
