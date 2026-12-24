//! One fixture per kind, read through the same list the clients read.

use super::*;
use crate::WsState;
use crate::notifications_api::scan_value_rows;
use hq_agent::governance::{AskOwnerTool, OwnerApproval, TaintTracker};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::dialog_alerts::{self, DialogOption, NewDialogAlert};
use std::sync::Arc;

fn state() -> (tempfile::TempDir, Arc<WsState>) {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(WsState::new(dir.path().to_path_buf(), None));
    (dir, state)
}

fn put(state: &WsState, item: ValueItem) -> String {
    hq_db::value_items::insert(&state.db, &item).unwrap();
    format!("val_{}", item.id)
}

fn asking(source: &str) -> ValueItem {
    ValueItem::new(source, ValueKind::ActionNeeded, "A title", "A body")
}

fn waiting_of(state: &WsState, id: &str) -> Option<Waiting> {
    scan_value_rows(&state.db, None)
        .unwrap()
        .into_iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("{id} is listed"))
        .waiting
}

/// `label call` for each button, in order, which is what a screen draws and does.
fn drawn(w: &Waiting) -> Vec<String> {
    w.buttons
        .iter()
        .map(|b| {
            let call = match &b.call {
                Call::Action { action } => format!("action:{action}"),
                Call::Dialog { choice } => format!("dialog:{choice}"),
                Call::Ask { answers, .. } => format!("ask:{answers}"),
                Call::SignOut { device_id } => format!("sign_out:{device_id}"),
                Call::Open => "open".to_string(),
            };
            format!("{} = {call}", b.label)
        })
        .collect()
}

fn approval(state: &WsState, tool: &str, args: Value) -> String {
    let item = asking("owner-approval");
    hq_db::owner_approvals::record(&state.db, &item.id, tool, &args).unwrap();
    put(state, item)
}

#[test]
fn every_button_word_is_in_the_catalogue() {
    for key in [
        "notice_action_allow_once",
        "notice_action_decline",
        "notice_action_open",
        "notice_action_done",
        "approval_allow_verb",
        "approval_review_allow",
        "reminders_snooze",
        "it_was_me",
        "sign_it_out",
        "tasks_check_it",
        "desk_cap_stop",
        "desk_cap_raise",
        "paused_helper_stop",
        "paused_helper_resume",
        "inbox_open_helper",
        "waiting_answer",
        "waiting_not_now",
    ] {
        assert!(WORDS.contains_key(key), "en.yaml has no line for {key}");
    }
}

#[test]
fn an_approval_that_says_everything_is_allowed_from_its_closed_card() {
    let (_dir, state) = state();
    let w = waiting_of(
        &state,
        &approval(&state, "calendar_list_events", json!({"calendar": "a"})),
    )
    .unwrap();
    assert_eq!(w.kind, Kind::Approval);
    assert!(w.quick);
    assert_eq!(
        drawn(&w),
        ["Decline = action:reject", "Allow once = action:approve"]
    );
    assert_eq!(w.quote, None);
    assert_eq!(w.topic_id, None);
}

#[test]
fn an_approval_that_loses_something_names_it_in_red() {
    let (_dir, state) = state();
    let w = waiting_of(
        &state,
        &approval(&state, "task_delete", json!({"id": "tk-1"})),
    )
    .unwrap();
    let yes = w.buttons.last().unwrap();
    assert_eq!(yes.tone, Tone::Danger);
    assert_eq!(yes.label, "Allow delete");
}

#[test]
fn a_request_too_long_for_a_card_is_read_before_it_is_allowed() {
    let (_dir, state) = state();
    let long = "word ".repeat(4_000);
    let w = waiting_of(&state, &approval(&state, "bash", json!({"command": long}))).unwrap();
    assert!(!w.quick);
    assert_eq!(
        drawn(&w),
        ["Decline = action:reject", "Review, then allow = open"]
    );
}

#[test]
fn a_message_to_be_sent_is_quoted_with_who_it_goes_to() {
    let (_dir, state) = state();
    let args = json!({"to": "a@example.com", "body": "Hello\n\nSee you at 3.\nBring the file."});
    let w = waiting_of(&state, &approval(&state, "gmail_send", args)).unwrap();
    assert_eq!(
        w.quote.unwrap(),
        Quote {
            to: Some("a@example.com".into()),
            lines: vec!["Hello".into(), "See you at 3.".into()],
            more: true,
        }
    );
}

#[test]
fn only_a_send_or_a_prompt_is_quoted() {
    assert_eq!(quote_of("vault_note", &json!({"content": "a page"})), None);
    assert_eq!(
        quote_of("gmail_send", &json!({"subject": "no words"})),
        None
    );
    let prompt = quote_of("harness_session", &json!({"prompt": "Fix it", "to": "x"})).unwrap();
    assert_eq!(prompt.lines, ["Fix it"]);
    assert_eq!(prompt.to, None);
    let wrapped = quote_of(
        "kola_send",
        &json!({"args": {"recipients": ["a", "b"], "text": "Hi"}}),
    )
    .unwrap();
    assert_eq!(wrapped.to.as_deref(), Some("a, b"));
    assert!(!wrapped.more);
}

async fn asked(state: &Arc<WsState>, multi: bool) -> String {
    let approval = OwnerApproval::new(Arc::new(state.db.clone()), "web:t1".to_string());
    let tool = AskOwnerTool::new(approval, TaintTracker::new());
    let said = tool
        .call(&json!({
            "title": "Next for the launcher",
            "wait_seconds": 0,
            "questions": [{
                "id": "next",
                "header": "Next step",
                "question": "What should HQ do next?",
                "multi": multi,
                "options": [
                    {"id": "a", "label": "Review 019 first"},
                    {"id": "b", "label": "Start 023 and 024", "recommended": true}
                ]
            }]
        }))
        .await
        .unwrap();
    let ask_id = said["ask_id"].as_str().unwrap().to_string();
    let item = hq_db::owner_asks::get(&state.db, &ask_id)
        .unwrap()
        .unwrap()
        .item_id
        .unwrap();
    format!("val_{item}")
}

#[tokio::test]
async fn a_single_low_risk_question_is_answered_by_its_own_options() {
    let (_dir, state) = state();
    let w = waiting_of(&state, &asked(&state, false).await).unwrap();
    assert_eq!(w.kind, Kind::Ask);
    assert!(w.quick);
    assert_eq!(
        drawn(&w),
        [
            r#"Start 023 and 024 = ask:{"next":{"options":["b"]}}"#,
            r#"Review 019 first = ask:{"next":{"options":["a"]}}"#,
        ]
    );
}

#[tokio::test]
async fn a_question_one_tap_cannot_answer_is_opened() {
    let (_dir, state) = state();
    let w = waiting_of(&state, &asked(&state, true).await).unwrap();
    assert!(!w.quick);
    assert_eq!(drawn(&w), ["Answer = open"]);
}

fn helper_prompt(state: &WsState, kind: &str, command: &str, labels: &[&str]) -> String {
    let item = asking("session-supervisor");
    let options: Vec<DialogOption> = labels
        .iter()
        .enumerate()
        .map(|(i, l)| DialogOption {
            id: i as u32 + 1,
            label: (*l).to_string(),
            remember: false,
            typed: false,
        })
        .collect();
    dialog_alerts::record(
        &state.db,
        &NewDialogAlert {
            item_id: &item.id,
            session_id: "s1",
            pending_seq: 1,
            kind,
            question: Some("May I?"),
            command: Some(command),
            options: &options,
        },
    )
    .unwrap();
    put(state, item)
}

#[test]
fn a_helper_prompt_is_answered_on_its_dialog() {
    let (_dir, state) = state();
    let id = helper_prompt(&state, "command", "ls", &["Yes", "No"]);
    let w = waiting_of(&state, &id).unwrap();
    assert_eq!(w.kind, Kind::HelperPrompt);
    assert_eq!(
        drawn(&w),
        ["Decline = dialog:decline", "Allow once = dialog:approve"]
    );
    let choice = helper_prompt(&state, "question", "ls", &["Red", "Blue"]);
    let w = waiting_of(&state, &choice).unwrap();
    assert!(!w.quick);
    assert_eq!(drawn(&w), ["Open helper = open"]);
}

#[test]
fn a_helper_prompt_hq_did_not_read_is_left_to_the_screen() {
    let (_dir, state) = state();
    let id = put(&state, asking("session-supervisor"));
    assert_eq!(waiting_of(&state, &id), None);
}

#[test]
fn each_other_kind_says_its_own_buttons() {
    let (_dir, state) = state();
    let cases = [
        (
            put(&state, asking("sandbox-grants")),
            Kind::SandboxGrant,
            vec!["Decline = action:dismiss", "Allow once = action:approve"],
            true,
        ),
        (
            put(&state, asking(hq_core::handoff::SOURCE)),
            Kind::Handoff,
            vec!["Decline = action:reject", "Review, then allow = open"],
            false,
        ),
        (
            put(&state, asking(hq_tools::desk_cap::DESK_CAP_SOURCE)),
            Kind::DeskCap,
            vec![
                "Stop the helper = action:stop_desk",
                "Raise the cap = action:raise_cap",
            ],
            true,
        ),
        (
            put(&state, asking(hq_tools::harness_session::envelope::SOURCE)),
            Kind::PausedHelper,
            vec![
                "Stop the helper = action:stop_helper",
                "Resume = action:resume_helper",
            ],
            true,
        ),
        (
            put(&state, asking(hq_tools::tasks::TASK_REVIEW_SOURCE)),
            Kind::TaskReview,
            vec!["Not now = action:reject", "Check it = open"],
            false,
        ),
        (
            put(
                &state,
                asking(hq_tools::secret_intake::SECRET_REQUEST_SOURCE),
            ),
            Kind::Secret,
            vec!["Open = open"],
            false,
        ),
        (
            put(
                &state,
                asking(crate::device_auth::DEVICE_SIGN_IN_SOURCE)
                    .with_dedup_key(format!("{}dev-1", crate::device_auth::SIGN_IN_ITEM_PREFIX)),
            ),
            Kind::SignIn,
            vec!["It was me = action:approve", "Sign it out = sign_out:dev-1"],
            true,
        ),
        (
            put(
                &state,
                ValueItem::new(
                    crate::pairing_pending::PAIRING_SOURCE,
                    ValueKind::Fyi,
                    "A device wants to pair",
                    "b",
                ),
            ),
            Kind::Pairing,
            vec!["Open = open"],
            false,
        ),
        (
            put(
                &state,
                ValueItem::new(
                    hq_core::types::REMINDER_SOURCE,
                    ValueKind::Fyi,
                    "Call the vet",
                    "b",
                ),
            ),
            Kind::Reminder,
            vec!["Snooze = action:snooze", "Done = action:done"],
            true,
        ),
    ];
    for (id, kind, buttons, quick) in cases {
        let w = waiting_of(&state, &id).unwrap_or_else(|| panic!("{kind:?} waits"));
        assert_eq!(w.kind, kind);
        assert_eq!(drawn(&w), buttons, "{kind:?}");
        assert_eq!(w.quick, quick, "{kind:?}");
    }
}

#[test]
fn news_and_answered_items_wait_for_nothing() {
    let (_dir, state) = state();
    let news = put(
        &state,
        ValueItem::new("email_triage", ValueKind::Fyi, "News", "b"),
    );
    assert_eq!(waiting_of(&state, &news), None);
    let id = put(&state, asking(hq_core::handoff::SOURCE));
    state
        .db
        .with_conn(|c| {
            c.execute("UPDATE value_items SET state = 'dismissed'", [])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(waiting_of(&state, &id), None);
}

#[test]
fn the_wire_form_is_what_the_clients_parse() {
    let (_dir, state) = state();
    let w = waiting_of(&state, &put(&state, asking(hq_core::handoff::SOURCE))).unwrap();
    let mut wire = serde_json::to_value(&w).unwrap();
    // The item's own lapse time, whatever it is today.
    assert!(wire.as_object_mut().unwrap().remove("expires_at").is_some());
    assert_eq!(
        wire,
        json!({
            "kind": "handoff",
            "buttons": [
                {"label": "Decline", "tone": "secondary", "call": {"type": "action", "action": "reject"}},
                {"label": "Review, then allow", "tone": "primary", "call": {"type": "open"}},
            ],
            "quick": false,
            "blocks": false,
            "topic_id": null,
        })
    );
}

/// The items the web app's and the phone's own tests read, exactly as this HQ sends them, so the
/// three cannot drift. After a change on purpose: `HQ_UPDATE_FIXTURES=1 cargo test -p hq-web --lib waiting::`.
const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/waiting_items.json"
);

#[tokio::test]
async fn the_shared_fixtures_are_what_hq_sends() {
    let (_dir, state) = state();
    let send = json!({"to": "a@example.com", "body": "Hello\n\nSee you at 3.\nBring the file."});
    let sign_in = asking(crate::device_auth::DEVICE_SIGN_IN_SOURCE)
        .with_dedup_key(format!("{}dev-1", crate::device_auth::SIGN_IN_ITEM_PREFIX));
    let cases = [
        (
            "approval",
            approval(
                &state,
                "calendar_list_events",
                json!({"calendar": "primary"}),
            ),
        ),
        ("approval_send", approval(&state, "gmail_send", send)),
        (
            "approval_loses",
            approval(&state, "task_delete", json!({"id": "tk-1"})),
        ),
        (
            "approval_read_first",
            approval(&state, "bash", json!({"command": "echo word ".repeat(600)})),
        ),
        ("ask", asked(&state, false).await),
        (
            "helper_prompt",
            helper_prompt(&state, "command", "ls", &["Yes", "No"]),
        ),
        ("sandbox_grant", put(&state, asking("sandbox-grants"))),
        ("handoff", put(&state, asking(hq_core::handoff::SOURCE))),
        (
            "desk_cap",
            put(&state, asking(hq_tools::desk_cap::DESK_CAP_SOURCE)),
        ),
        (
            "paused_helper",
            put(&state, asking(hq_tools::harness_session::envelope::SOURCE)),
        ),
        (
            "task_review",
            put(&state, asking(hq_tools::tasks::TASK_REVIEW_SOURCE)),
        ),
        (
            "secret",
            put(
                &state,
                asking(hq_tools::secret_intake::SECRET_REQUEST_SOURCE),
            ),
        ),
        ("sign_in", put(&state, sign_in)),
    ];
    let listed = scan_value_rows(&state.db, None).unwrap();
    let mut sent = serde_json::Map::new();
    for (name, id) in cases {
        let item = listed.iter().find(|n| n.id == id).unwrap();
        sent.insert(name.to_string(), pinned(name, item));
    }
    let sent = Value::Object(sent);
    if std::env::var_os("HQ_UPDATE_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&sent).unwrap() + "\n";
        std::fs::write(FIXTURES, text).unwrap();
    }
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(FIXTURES).unwrap()).unwrap();
    assert_eq!(sent, kept, "see the note on FIXTURES");
}

/// `item` with every value that differs from run to run replaced by a fixed one.
fn pinned(name: &str, item: &NotificationItem) -> Value {
    const WHEN: &str = "2026-01-02T03:04:05Z";
    let mut v = serde_json::to_value(item).unwrap();
    v["id"] = format!("val_{name}").into();
    v["created_at"] = WHEN.into();
    v["waiting"]["expires_at"] = WHEN.into();
    if v["metadata"]["ask"].is_object() {
        v["metadata"]["ask"]["ask_id"] = "ask_1".into();
        for button in v["waiting"]["buttons"].as_array_mut().unwrap() {
            button["call"]["ask_id"] = "ask_1".into();
        }
    }
    v
}
