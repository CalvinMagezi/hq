use super::*;
use crate::WsState;
use crate::notifications_api::{NotificationActionRequest, notification_action_handler};
use axum::Json;
use axum::extract::{Path as AxumPath, State};
use hq_core::types::{ValueItem, ValueKind};
use serde_json::json;
use std::sync::Arc;

fn state() -> (tempfile::TempDir, Arc<WsState>) {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(WsState::new(dir.path().to_path_buf(), None));
    (dir, state)
}

/// Arguments a real call to `tool` would carry, enough for HQ to word it in plain rows (an ask it
/// cannot put in rows is read first, which is never lock-screen material).
fn args_for(tool: &str) -> serde_json::Value {
    match tool {
        "calendar_list_events" => json!({"calendar": "primary"}),
        "git_commit" => json!({"message": "x"}),
        _ => json!({}),
    }
}

/// Raises an owner approval for `tool` and returns its notification id (`val_...`).
fn ask(state: &WsState, tool: &str, tainted: bool) -> String {
    let args = args_for(tool);
    let item = ValueItem::new(
        "owner-approval",
        ValueKind::ActionNeeded,
        format!("HQ wants to run {tool}"),
        "Approve to let it run once.",
    );
    if tainted {
        hq_db::owner_approvals::record_why(
            &state.db,
            &item.id,
            tool,
            &args,
            hq_db::owner_approvals::Why::Taint,
            true,
        )
        .unwrap();
    } else {
        hq_db::owner_approvals::record(&state.db, &item.id, tool, &args).unwrap();
    }
    hq_db::value_items::insert(&state.db, &item).unwrap();
    format!("val_{}", item.id)
}

fn item_of(state: &WsState, id: &str) -> NotificationItem {
    scan_value_rows(&state.db, None)
        .unwrap()
        .into_iter()
        .find(|n| n.id == id)
        .unwrap()
}

async fn answer(state: &Arc<WsState>, id: &str, action: &str, from: Option<&str>) -> u16 {
    let body = NotificationActionRequest {
        note: None,
        action: action.into(),
        starter: None,
        minutes: None,
        until: None,
        from: from.map(str::to_string),
    };
    notification_action_handler(State(state.clone()), AxumPath(id.into()), Json(body))
        .await
        .status()
        .as_u16()
}

#[test]
fn an_ask_that_cannot_be_put_in_plain_rows_is_not_lock_screen_material() {
    let (_dir, state) = state();
    let item = ValueItem::new(
        "owner-approval",
        ValueKind::ActionNeeded,
        "HQ wants to look",
        "Approve to let it run once.",
    );
    hq_db::owner_approvals::record(&state.db, &item.id, "calendar_list_events", &json!({}))
        .unwrap();
    hq_db::value_items::insert(&state.db, &item).unwrap();
    let it = item_of(&state, &format!("val_{}", item.id));
    assert_eq!(it.notice_words.as_ref().unwrap()["lock"]["allow"], false);
    assert!(!may_allow(&it, Utc::now()));
}

#[test]
fn a_low_risk_approval_may_be_allowed_from_a_locked_phone() {
    let (_dir, state) = state();
    let id = ask(&state, "calendar_list_events", false);
    let item = item_of(&state, &id);
    assert_eq!(item.notice_words.as_ref().unwrap()["lock"]["allow"], true);
    assert!(may_allow(&item, Utc::now()));
}

#[test]
fn nothing_above_r1_may_be_allowed_from_a_locked_phone() {
    let (_dir, state) = state();
    for (tool, tainted) in [
        // R2: merges, an unclassified tool, and a low tool after outside text.
        ("pr_merge", false),
        ("brand_new_tool", false),
        ("git_commit", true),
        // R3: HQ changing its own settings.
        ("config_edit", false),
        ("self_update_install", false),
    ] {
        let id = ask(&state, tool, tainted);
        let item = item_of(&state, &id);
        assert_eq!(
            item.notice_words.as_ref().unwrap()["lock"]["allow"],
            false,
            "{tool} tainted={tainted}"
        );
        assert!(!may_allow(&item, Utc::now()), "{tool}");
    }
}

#[test]
fn an_old_ask_needs_a_look_at_the_phone() {
    let (_dir, state) = state();
    let id = ask(&state, "calendar_list_events", false);
    let item = item_of(&state, &id);
    let now = item.created_at;
    assert!(may_allow(
        &item,
        now + chrono::Duration::seconds(LOCK_ALLOW_MAX_AGE_SECS)
    ));
    assert!(!may_allow(
        &item,
        now + chrono::Duration::seconds(LOCK_ALLOW_MAX_AGE_SECS + 1)
    ));
    // An ask that claims to be from the future by more than a minute is not trusted either.
    assert!(!may_allow(&item, now - chrono::Duration::seconds(120)));
}

#[test]
fn a_helpers_question_is_never_allowed_from_a_locked_phone() {
    // A dialog's notice never carries `lock.allow`, so even one HQ calls R1 shows no button.
    let dialog = json!({"kind": "command", "answered": false, "loses": false, "approve": {"id": 1, "label": "Yes"}});
    let n = crate::notice_words::notice_for(None, Some(&dialog)).unwrap();
    assert_eq!(n["tier"], "R1");
    assert_eq!(n["wrist"]["approve"], true);
    assert_eq!(n["lock"]["allow"], false);
}

#[tokio::test]
async fn the_server_refuses_a_lock_screen_allow_it_would_not_have_offered() {
    let (_dir, state) = state();
    let risky = ask(&state, "pr_merge", false);
    assert_eq!(answer(&state, &risky, "approve", Some("lock")).await, 403);
    assert_eq!(item_of(&state, &risky).state, NotificationState::Pending);
    let unknown = ask(&state, "brand_new_tool", false);
    assert_eq!(answer(&state, &unknown, "approve", Some("lock")).await, 403);
    let low = ask(&state, "calendar_list_events", false);
    assert_eq!(answer(&state, &low, "approve", Some("lock")).await, 200);
    assert_ne!(item_of(&state, &low).state, NotificationState::Pending);
}

#[tokio::test]
async fn declining_from_the_lock_screen_is_never_held_back() {
    let (_dir, state) = state();
    let risky = ask(&state, "pr_merge", false);
    assert_eq!(answer(&state, &risky, "reject", Some("lock")).await, 200);
    assert_ne!(item_of(&state, &risky).state, NotificationState::Pending);
}

#[tokio::test]
async fn the_lock_screen_answers_only_allow_and_decline() {
    let (_dir, state) = state();
    let id = ask(&state, "calendar_list_events", false);
    assert_eq!(
        answer(&state, &id, "allow_starter", Some("lock")).await,
        400
    );
    assert_eq!(answer(&state, &id, "approve", Some("anywhere")).await, 400);
    assert_eq!(item_of(&state, &id).state, NotificationState::Pending);
    // The same answer from the app, with no source, is the ordinary path and still works.
    let tool = ask(&state, "pr_merge", false);
    assert_eq!(answer(&state, &tool, "approve", None).await, 200);
}
