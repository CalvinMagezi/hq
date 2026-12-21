use super::*;
use hq_core::types::{ValueItem, ValueKind};

fn state() -> (tempfile::TempDir, Arc<WsState>) {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(WsState::new(dir.path().to_path_buf(), None));
    (dir, state)
}

/// Raises an owner approval for `tool` and returns its notification id.
fn ask(state: &WsState, tool: &str, args: Value, tainted: bool) -> String {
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

async fn batch(state: &Arc<WsState>, ids: &[&str]) -> (u16, Value) {
    let body = BatchRequest {
        ids: ids.iter().map(|s| s.to_string()).collect(),
        from: None,
    };
    let res = approve_low_risk_handler(State(state.clone()), Json(body)).await;
    let status = res.status().as_u16();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn state_of(state: &WsState, id: &str) -> NotificationState {
    scan_value_rows(&state.db, None)
        .unwrap()
        .into_iter()
        .find(|n| n.id == id)
        .unwrap()
        .state
}

#[tokio::test]
async fn low_risk_cards_are_approved_together_and_everything_else_waits() {
    let (_dir, state) = state();
    let list = ask(
        &state,
        "calendar_list_events",
        json!({"calendar": "primary"}),
        false,
    );
    let commit = ask(&state, "git_commit", json!({"message": "x"}), false);
    let merge = ask(&state, "pr_merge", json!({"pr": 1}), false);
    let security = ask(&state, "config_edit", json!({}), false);
    let after_reading = ask(&state, "git_commit", json!({"message": "y"}), true);
    let (status, out) = batch(&state, &[&list, &commit, &merge, &security, &after_reading]).await;
    assert_eq!(status, 200);
    assert_eq!(out["approved"], json!([list, commit]));
    let skipped: Vec<&str> = out["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        skipped,
        [merge.as_str(), security.as_str(), after_reading.as_str()]
    );
    assert_eq!(state_of(&state, &list), NotificationState::Approved);
    assert_eq!(state_of(&state, &commit), NotificationState::Approved);
    for id in [&merge, &security, &after_reading] {
        assert_eq!(state_of(&state, id), NotificationState::Pending, "{id}");
    }
}

#[tokio::test]
async fn a_low_risk_card_with_nothing_to_show_closed_is_read_first_and_not_batched() {
    let (_dir, state) = state();
    let bare = ask(&state, "calendar_list_events", json!({}), false);
    let (_, out) = batch(&state, &[&bare]).await;
    assert_eq!(out["approved"], json!([]));
    assert_eq!(state_of(&state, &bare), NotificationState::Pending);
}

#[tokio::test]
async fn an_id_that_is_not_a_waiting_approval_is_skipped_and_nothing_else_is_touched() {
    let (_dir, state) = state();
    let plain = ValueItem::new("notify_owner", ValueKind::Fyi, "Heads up", "b");
    hq_db::value_items::insert(&state.db, &plain).unwrap();
    let note = format!("val_{}", plain.id);
    let (status, out) = batch(&state, &[&note, "val_missing", "not-an-id"]).await;
    assert_eq!(status, 200);
    assert_eq!(out["approved"], json!([]));
    assert_eq!(out["skipped"].as_array().unwrap().len(), 3);
    assert_eq!(state_of(&state, &note), NotificationState::Pending);
}

#[tokio::test]
async fn an_empty_or_oversized_batch_is_refused() {
    let (_dir, state) = state();
    assert_eq!(batch(&state, &[]).await.0, 400);
    let many: Vec<String> = (0..=MAX_BATCH).map(|i| format!("val_{i}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(batch(&state, &refs).await.0, 400);
}

#[tokio::test]
async fn a_repeated_id_is_approved_once() {
    let (_dir, state) = state();
    let list = ask(
        &state,
        "calendar_list_events",
        json!({"calendar": "primary"}),
        false,
    );
    let (_, out) = batch(&state, &[&list, &list]).await;
    assert_eq!(out["approved"], json!([list]));
}

#[tokio::test]
async fn the_lock_screens_allow_low_risk_still_skips_what_a_locked_phone_may_not_allow() {
    let (_dir, state) = state();
    let plain = ask(&state, "git_commit", json!({"message": "x"}), false);
    let no_rows = ask(&state, "calendar_list_events", json!({}), false);
    let merge = ask(&state, "pr_merge", json!({"pr": 1}), false);
    let body = BatchRequest {
        ids: vec![plain.clone(), no_rows.clone(), merge.clone()],
        from: Some("lock".into()),
    };
    let res = approve_low_risk_handler(State(state.clone()), Json(body)).await;
    assert_eq!(res.status().as_u16(), 200);
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    let out: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(out["approved"], json!([plain]));
    assert_eq!(state_of(&state, &no_rows), NotificationState::Pending);
    assert_eq!(state_of(&state, &merge), NotificationState::Pending);
    let bad = BatchRequest {
        ids: vec![merge],
        from: Some("elsewhere".into()),
    };
    let res = approve_low_risk_handler(State(state.clone()), Json(bad)).await;
    assert_eq!(res.status().as_u16(), 400);
}
