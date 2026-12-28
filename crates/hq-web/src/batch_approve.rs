//! "Approve all" for low-risk approval cards (`Proactive-Daemon-Heartbeat-Approvals-Ask-Design`,
//! section 5.4).
//!
//! When two or more plain approvals wait and every one is tier R0 or R1, the Inbox offers one
//! tap for the lot. The tier and the right to batch come from `notice_words` (the `batch` flag),
//! the same words the wrist line uses, and this route reads them again on the server for every id
//! it is given: the apps never decide what may be batched. A card that loses something, must be
//! read first, came after outside text, belongs to R2 or R3, or is not an approval is skipped
//! and left waiting. Each card is then answered by the ordinary approve action, so the exact call
//! it quotes, the signature, the counted approval toward a rule and every other guard are the
//! single-card path's own.

use axum::{
    Json,
    extract::{Path as AxumPath, State},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

use crate::WsState;
use crate::error::ApiError;
use crate::notifications_api::{
    NotificationActionRequest, NotificationItem, NotificationState, notification_action_handler,
    scan_value_rows,
};

/// The most cards one tap answers. A longer list is answered in more than one tap.
pub(crate) const MAX_BATCH: usize = 25;

#[derive(Debug, Deserialize)]
pub(crate) struct BatchRequest {
    ids: Vec<String>,
    /// `lock` for the "Allow low risk" button of a locked phone's notice: every card must then also
    /// pass `lock_guard::may_allow` (young, an approval HQ called R0 or R1), or it is left waiting.
    #[serde(default)]
    from: Option<String>,
}

/// Whether a card may be answered in a batch: a waiting approval of the owner's, no helper dialog,
/// an Approve button, and a notice that says R0 or R1 with nothing to read first.
pub(crate) fn batchable(item: &NotificationItem) -> bool {
    item.state == NotificationState::Pending
        && item.metadata.approval.is_some()
        && item.metadata.dialog.is_none()
        && item.actions.iter().any(|a| a == "approve")
        && item
            .notice_words
            .as_ref()
            .and_then(|n| n.get("batch"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

/// `POST /api/notifications/approve-low-risk`, behind the web token.
pub(crate) async fn approve_low_risk_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<BatchRequest>,
) -> Response {
    let from_lock = match body.from.as_deref() {
        None => false,
        Some(crate::lock_guard::FROM_LOCK) => true,
        Some(other) => {
            return ApiError::bad_request(format!("unknown source '{other}'")).into_response();
        }
    };
    let mut ids: Vec<String> = Vec::new();
    for id in body.ids {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() || ids.len() > MAX_BATCH {
        return ApiError::bad_request(format!("send between 1 and {MAX_BATCH} cards"))
            .into_response();
    }
    let db = state.db.clone();
    let rows = tokio::task::spawn_blocking(move || scan_value_rows(&db, Some("pending"))).await;
    let rows = match rows {
        Ok(Ok(rows)) => rows,
        Ok(Err(e)) => return ApiError::internal(e).into_response(),
        Err(e) => return ApiError::internal(e).into_response(),
    };
    let by_id: HashMap<&str, &NotificationItem> = rows.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut approved: Vec<String> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    for id in &ids {
        let reason = match by_id.get(id.as_str()) {
            None => Some("not waiting any more"),
            Some(item) if !batchable(item) => Some("needs its own look"),
            Some(item) if from_lock && !crate::lock_guard::may_allow(item, chrono::Utc::now()) => {
                Some("needs a look at the phone")
            }
            Some(_) => None,
        };
        if let Some(reason) = reason {
            skipped.push(json!({ "id": id, "reason": reason }));
            continue;
        }
        let one = NotificationActionRequest {
            note: None,
            action: "approve".into(),
            starter: None,
            minutes: None,
            until: None,
            from: None,
        };
        let res =
            notification_action_handler(State(state.clone()), AxumPath(id.clone()), Json(one))
                .await;
        if res.status().is_success() {
            approved.push(id.clone());
        } else {
            skipped.push(json!({ "id": id, "reason": "could not be approved" }));
        }
    }
    crate::notifications_api::announce_inbox(&state);
    Json(json!({ "approved": approved, "skipped": skipped })).into_response()
}

#[cfg(test)]
mod tests;
