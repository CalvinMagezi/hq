use super::*;
use crate::WsState;
use crate::notifications_api::{NotificationActionRequest, notification_action_handler};
use axum::Json;
use axum::extract::{Path as AxumPath, State};
use hq_core::types::{ValueItem, ValueKind};
use std::sync::Arc;

fn state() -> (tempfile::TempDir, Arc<WsState>) {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(WsState::new(dir.path().to_path_buf(), None));
    (dir, state)
}

fn args_for(tool: &str) -> Value {
    match tool {
        "calendar_list_events" => json!({"calendar": "primary"}),
        "task_delete" => json!({"id": "tk-1"}),
        "git_commit" => json!({"message": "x"}),
        _ => json!({}),
    }
}

fn ask(state: &WsState, tool: &str, tainted: bool) -> String {
    let item = ValueItem::new(
        "owner-approval",
        ValueKind::ActionNeeded,
        format!("HQ wants to run {tool}"),
        "Approve to let it run once.",
    );
    let args = args_for(tool);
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

fn connector_ask(state: &WsState, args: &Value) -> String {
    let shown = serde_json::to_string_pretty(args).unwrap();
    let item = ValueItem::new(
        CONNECTOR_SOURCE,
        ValueKind::ActionNeeded,
        "Claude wants to run task_delete",
        format!(
            "The claude.ai connection \"Claude on the web\" asks to run task_delete with exactly these arguments:\n\n{shown}\n\n\
             Approve to let it run once. Dismiss to refuse. If you did not ask Claude for this, dismiss it and disconnect the connection in Settings."
        ),
    )
    .owner_only(true);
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

fn at(item: &NotificationItem, surface: Surface) -> Reach {
    reach_of(item, surface, item.created_at).unwrap()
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
fn a_low_risk_approval_may_be_answered_from_every_place() {
    let (_dir, state) = state();
    let item = item_of(&state, &ask(&state, "calendar_list_events", false));
    for s in Surface::ALL {
        assert_eq!(at(&item, s), Reach::Allow, "{}", s.key());
    }
    let reach = item.reach.as_ref().unwrap();
    assert_eq!(reach["places"]["shade"], "allow");
    assert!(
        reach["line"].as_str().unwrap().contains("calendar"),
        "{reach}"
    );
}

#[test]
fn a_delete_may_be_allowed_where_the_whole_request_shows_but_never_from_general_words() {
    let (_dir, state) = state();
    let item = item_of(&state, &ask(&state, "task_delete", false));
    // The shade, the home card and the bar show the whole line; this is what the home card already allowed.
    for s in [Surface::App, Surface::Home, Surface::Shade, Surface::Bar] {
        assert_eq!(at(&item, s), Reach::Allow, "{}", s.key());
    }
    // A lock screen and a wrist say only the kind of ask, and a delete loses something.
    assert_eq!(at(&item, Surface::Lock), Reach::Open);
    assert_eq!(at(&item, Surface::Desktop), Reach::Open);
    assert_eq!(at(&item, Surface::Wrist), Reach::Decline);
}

#[test]
fn a_delete_after_outside_text_is_read_first_everywhere_but_may_be_declined() {
    let (_dir, state) = state();
    let item = item_of(&state, &ask(&state, "task_delete", true));
    for s in [Surface::Home, Surface::Shade, Surface::Bar, Surface::App] {
        assert_eq!(at(&item, s), Reach::Decline, "{}", s.key());
    }
    assert_eq!(at(&item, Surface::Lock), Reach::Open);
}

#[test]
fn a_change_to_hqs_own_reach_is_decided_where_there_is_room_to_read() {
    let (_dir, state) = state();
    for tool in ["config_edit", "self_update_install"] {
        let item = item_of(&state, &ask(&state, tool, false));
        for s in [
            Surface::Home,
            Surface::Shade,
            Surface::Bar,
            Surface::Lock,
            Surface::Desktop,
        ] {
            assert_eq!(at(&item, s), Reach::Open, "{tool} {}", s.key());
        }
    }
}

#[test]
fn an_old_ask_is_decided_at_the_phone_not_from_a_pocket() {
    let (_dir, state) = state();
    let item = item_of(&state, &ask(&state, "calendar_list_events", false));
    let later = item.created_at + chrono::Duration::seconds(LOCK_ALLOW_MAX_AGE_SECS + 1);
    assert_eq!(reach_of(&item, Surface::Lock, later), Some(Reach::Open));
    assert_eq!(reach_of(&item, Surface::Wrist, later), Some(Reach::Decline));
    // A place that shows the whole request is not held to the clock.
    assert_eq!(reach_of(&item, Surface::Shade, later), Some(Reach::Allow));
}

#[test]
fn a_connection_request_is_allowed_only_where_its_whole_text_fits() {
    let (_dir, state) = state();
    let small = item_of(
        &state,
        &connector_ask(
            &state,
            &json!({"actor": "claude-agent-hq-rd-triage", "id": "tk-1791894408093-bd0e09"}),
        ),
    );
    let line = small.reach.as_ref().unwrap()["line"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        line.contains("task_delete") && line.contains("tk-1791894408093-bd0e09"),
        "{line}"
    );
    assert_eq!(at(&small, Surface::Home), Reach::Allow);
    assert_eq!(at(&small, Surface::Shade), Reach::Allow);
    assert_eq!(at(&small, Surface::Lock), Reach::Open);
    let big = item_of(
        &state,
        &connector_ask(&state, &json!({"text": "x".repeat(500)})),
    );
    assert_eq!(at(&big, Surface::Home), Reach::Decline);
    assert_eq!(at(&big, Surface::Shade), Reach::Decline);
    // HQ's own card opens to the whole text, so it needs no room.
    assert_eq!(at(&big, Surface::App), Reach::Allow);
}

#[test]
fn words_about_a_command_never_cost_a_place_its_answer() {
    let (_dir, state) = state();
    let line = |argv: Value| {
        let args = json!({"host": "laptop", "cwd": "/w", "argv": argv});
        let db = &state.db;
        let item = hq_core::types::ValueItem::new(
            "owner-approval",
            hq_core::types::ValueKind::ActionNeeded,
            "t",
            "b",
        )
        .with_dedup_key(format!("owner-approval:web:t1:host_run:{}", argv));
        hq_db::owner_approvals::record(db, &item.id, "host_run", &args).unwrap();
        hq_db::value_items::insert(db, &item).unwrap();
        let item = item_of(&state, &format!("val_{}", item.id));
        reach_json(&item, Utc::now()).unwrap()["line"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let short = line(json!(["cat", "a"]));
    assert!(short.contains("What it does: Reads a."), "{short}");
    let long = line(json!(["cat", "x".repeat(200)]));
    assert!(!long.contains("What it does"), "{long}");
    assert!(long.contains(&"x".repeat(200)), "{long}");
}

#[test]
fn what_is_not_a_plain_approval_has_no_reach() {
    let (_dir, state) = state();
    let item = ValueItem::new("notify_owner", ValueKind::ActionNeeded, "Look", "body");
    hq_db::value_items::insert(&state.db, &item).unwrap();
    assert!(item_of(&state, &format!("val_{}", item.id)).reach.is_none());
}

#[tokio::test]
async fn the_server_holds_every_named_place_to_what_it_was_offered() {
    let (_dir, state) = state();
    let read_first = ask(&state, "task_delete", true);
    for from in ["shade", "home", "bar", "desktop", "lock", "wrist"] {
        assert_eq!(
            answer(&state, &read_first, "approve", Some(from)).await,
            403,
            "{from}"
        );
    }
    assert_eq!(
        item_of(&state, &read_first).state,
        NotificationState::Pending
    );
    let delete = ask(&state, "task_delete", false);
    assert_eq!(answer(&state, &delete, "approve", Some("lock")).await, 403);
    assert_eq!(
        answer(&state, &delete, "approve", Some("desktop")).await,
        403
    );
    assert_eq!(answer(&state, &delete, "approve", Some("home")).await, 200);
    assert_ne!(item_of(&state, &delete).state, NotificationState::Pending);
}

#[tokio::test]
async fn declining_is_never_held_back_and_unknown_places_are_refused() {
    let (_dir, state) = state();
    let id = ask(&state, "task_delete", true);
    assert_eq!(answer(&state, &id, "approve", Some("kitchen")).await, 400);
    assert_eq!(answer(&state, &id, "reject", Some("shade")).await, 200);
    assert_ne!(item_of(&state, &id).state, NotificationState::Pending);
}

#[tokio::test]
async fn a_connection_request_cannot_be_allowed_from_a_place_that_cannot_show_it() {
    let (_dir, state) = state();
    let big = connector_ask(&state, &json!({"text": "x".repeat(500)}));
    assert_eq!(answer(&state, &big, "approve", Some("home")).await, 403);
    let small = connector_ask(&state, &json!({"id": "tk-1"}));
    assert_eq!(answer(&state, &small, "approve", Some("lock")).await, 403);
    assert_eq!(answer(&state, &small, "approve", Some("home")).await, 200);
}

fn line_ask(state: &WsState, text: &str, may_allow: bool) -> String {
    let item = ValueItem::new(
        "lockbox",
        ValueKind::ActionNeeded,
        "Let a helper move a login into the Lockbox?",
        "The whole card, which is longer than a notice has room for.",
    );
    let line = hq_db::approval_requests::PlainLine {
        text: text.into(),
        may_allow,
    };
    hq_db::approval_requests::file_with_line(&state.db, &item, &line).unwrap();
    format!("val_{}", item.id)
}

#[tokio::test]
async fn a_request_with_its_own_line_may_be_answered_where_that_line_shows_whole() {
    let (_dir, state) = state();
    let id = line_ask(&state, "Keep a login for a@example.com.", true);
    let item = item_of(&state, &id);
    for s in [Surface::App, Surface::Home, Surface::Shade, Surface::Bar] {
        assert_eq!(at(&item, s), Reach::Allow, "{}", s.key());
    }
    // It names logins: not from a locked phone, a general notice or a watch.
    assert_eq!(at(&item, Surface::Lock), Reach::Open);
    assert_eq!(at(&item, Surface::Desktop), Reach::Open);
    assert_eq!(at(&item, Surface::Wrist), Reach::Decline);
    let reach = item.reach.as_ref().unwrap();
    assert_eq!(reach["line"], "Keep a login for a@example.com.");
    assert_eq!(answer(&state, &id, "approve", Some("shade")).await, 200);
}

#[tokio::test]
async fn a_long_line_or_a_lasting_yes_is_only_declined_from_a_notice() {
    let (_dir, state) = state();
    let long = line_ask(&state, &"x".repeat(401), true);
    let lasting = line_ask(&state, "Use it until you take it back.", false);
    for id in [&long, &lasting] {
        let item = item_of(&state, id);
        for s in [Surface::Home, Surface::Shade, Surface::Bar] {
            assert_eq!(at(&item, s), Reach::Decline, "{}", s.key());
        }
        assert_eq!(at(&item, Surface::App), Reach::Allow);
        assert_eq!(answer(&state, id, "approve", Some("shade")).await, 403);
    }
    assert_eq!(answer(&state, &lasting, "approve", None).await, 200);
    assert_eq!(answer(&state, &long, "reject", Some("shade")).await, 200);
}
