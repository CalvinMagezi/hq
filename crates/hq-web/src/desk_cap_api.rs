//! The owner's per-desk spending caps: what each desk has spent (`GET /api/harness-sessions/spend`),
//! setting or removing a cap (`PUT /api/harness-sessions/{id}/cap`), and what the two buttons of the
//! Sign-off item do (raise the cap by one step, stop the desk).
//!
//! Owner-only: nothing in `hq-tools`, `hq-mcp` or `hq-agent` names the cap writers, which a test
//! below enforces, and the item's buttons only run through the owner's notification route.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::response::{IntoResponse, Response};
use hq_db::desk_caps;
use hq_tools::desk_cap::{DESK_CAP_SOURCE, RAISE_ACTION, STOP_ACTION, session_of_key};
use hq_tools::harness_session as harness;
use serde::Deserialize;

use crate::WsState;
use crate::error::ApiError;

/// `GET /api/harness-sessions/spend`: one row per desk with spend or a cap.
pub(crate) async fn spend_handler(State(state): State<Arc<WsState>>) -> Response {
    match state.db_blocking(desk_caps::spend_rows).await {
        Ok(rows) => Json(serde_json::json!({ "sessions": rows })).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CapBody {
    /// USD; `null` removes the cap.
    cap_usd: Option<f64>,
}

/// `PUT /api/harness-sessions/{id}/cap`: set or remove the cap of one desk.
pub(crate) async fn set_cap_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<CapBody>,
) -> Response {
    let known = state
        .db_blocking({
            let id = id.clone();
            move |c| hq_db::harness_sessions_registry::get(c, &id).map(|r| r.is_some())
        })
        .await;
    match known {
        Ok(true) => {}
        Ok(false) => {
            return ApiError::NotFound(format!("no harness session '{id}'")).into_response();
        }
        Err(e) => return ApiError::from(e).into_response(),
    }
    let now = chrono::Utc::now().timestamp();
    let result = state
        .db_blocking(move |c| match body.cap_usd {
            Some(cap) => desk_caps::set_cap(c, &id, cap, now),
            None => desk_caps::clear_cap(c, &id).map(|_| ()),
        })
        .await;
    match result {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => ApiError::bad_request(e.to_string()).into_response(),
    }
}

/// A plain yes or no on a desk at its cap or a paused helper is the answer that card asks for:
/// Raise or Resume for a yes, Stop for a no. The phone shows these two cards as ordinary approvals
/// and sends `approve` or `reject`; on any other item the words are returned unchanged.
pub(crate) fn plain_answer(db: &hq_db::Database, val_id: &str, action: &str) -> String {
    if action != "approve" && action != "reject" {
        return action.to_string();
    }
    let source = hq_db::value_items::source_and_key(db, val_id)
        .ok()
        .flatten()
        .map(|(s, _)| s);
    let yes = action == "approve";
    match source.as_deref() {
        Some(hq_tools::desk_cap::DESK_CAP_SOURCE) if yes => hq_tools::desk_cap::RAISE_ACTION,
        Some(hq_tools::desk_cap::DESK_CAP_SOURCE) => hq_tools::desk_cap::STOP_ACTION,
        Some(hq_tools::harness_session::envelope::SOURCE) if yes => {
            crate::envelope_api::RESUME_ACTION
        }
        Some(hq_tools::harness_session::envelope::SOURCE) => crate::envelope_api::STOP_ACTION,
        _ => return action.to_string(),
    }
    .to_string()
}

/// Refuses an action on a Sign-off item that is not the kind it belongs to. The desk buttons run
/// only on a desk-cap item, and a pairing request can only be dismissed, never approved.
pub(crate) fn guard(db: &hq_db::Database, val_id: &str, action: &str) -> Result<(), ApiError> {
    let source = hq_db::value_items::source_and_key(db, val_id)
        .ok()
        .flatten()
        .map(|(s, _)| s);
    let is_desk_action = action == RAISE_ACTION || action == STOP_ACTION;
    match source.as_deref() {
        Some(DESK_CAP_SOURCE) if !is_desk_action && action != "dismiss" => Err(
            ApiError::bad_request("a desk at its cap is answered with Raise or Stop"),
        ),
        Some(crate::pairing_pending::PAIRING_SOURCE) if action != "dismiss" => Err(
            ApiError::bad_request("a pairing request is approved on the desktop, not here"),
        ),
        _ if is_desk_action && source.as_deref() != Some(DESK_CAP_SOURCE) => Err(
            ApiError::bad_request(format!("{action} is only for a desk at its cap")),
        ),
        _ => Ok(()),
    }
}

/// Applies the owner's answer: Raise adds one step and lets the desk spend again, Stop ends it.
pub(crate) async fn apply(state: &WsState, val_id: &str, action: &str) -> Result<(), ApiError> {
    if action != RAISE_ACTION && action != STOP_ACTION {
        return Ok(());
    }
    let Some((_, key)) = hq_db::value_items::source_and_key(&state.db, val_id)
        .map_err(|e| ApiError::internal(e.to_string()))?
    else {
        return Ok(());
    };
    let Some(session) = session_of_key(&key).map(str::to_string) else {
        return Ok(());
    };
    if action == RAISE_ACTION {
        let now = chrono::Utc::now().timestamp();
        return state
            .db_blocking(move |c| desk_caps::raise(c, &session, now).map(|_| ()))
            .await
            .map_err(ApiError::from);
    }
    let db = Arc::new(state.db.clone());
    match tokio::task::spawn_blocking(move || harness::stop(&db, &session)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(ApiError::internal(e.to_string())),
        Err(e) => Err(ApiError::internal(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No model, helper or connector can set, raise or remove a cap: the tools, the agent and the
    /// MCP gateway never name the writers or the route.
    #[test]
    fn no_tool_or_mcp_path_can_change_a_desk_cap() {
        const NAMES: [&str; 6] = [
            "desk_caps::set_cap",
            "desk_caps::raise",
            "desk_caps::clear_cap",
            "set_cap(",
            "clear_cap(",
            "desk_cap_api",
        ];
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for krate in ["hq-tools/src", "hq-mcp/src", "hq-agent/src"] {
            let mut stack = vec![crates.join(krate)];
            while let Some(dir) = stack.pop() {
                for entry in std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()) {
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                    } else if path.extension().is_some_and(|e| e == "rs") {
                        let text = std::fs::read_to_string(&path).unwrap();
                        for name in NAMES {
                            assert!(!text.contains(name), "{} names {name}", path.display());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_desk_buttons_only_run_on_a_desk_cap_item() {
        let db = hq_db::Database::open_memory().unwrap();
        let other = hq_core::types::ValueItem::new(
            "something",
            hq_core::types::ValueKind::ActionNeeded,
            "t",
            "b",
        );
        hq_db::value_items::insert(&db, &other).unwrap();
        assert!(guard(&db, &other.id, RAISE_ACTION).is_err());
        assert!(guard(&db, &other.id, "approve").is_ok());
    }

    /// The phone shows a desk at its cap and a paused helper as ordinary approvals and sends yes or
    /// no; each is turned into the answer that card asks for, and nothing else is changed.
    #[test]
    fn a_plain_yes_or_no_answers_the_two_cards_the_phone_shows_as_approvals() {
        let db = hq_db::Database::open_memory().unwrap();
        let item = |source: &str| {
            let it = hq_core::types::ValueItem::new(
                source,
                hq_core::types::ValueKind::ActionNeeded,
                "t",
                "b",
            );
            hq_db::value_items::insert(&db, &it).unwrap();
            it.id
        };
        let desk = item(DESK_CAP_SOURCE);
        let helper = item(hq_tools::harness_session::envelope::SOURCE);
        let other = item("something");
        assert_eq!(plain_answer(&db, &desk, "approve"), RAISE_ACTION);
        assert_eq!(plain_answer(&db, &desk, "reject"), STOP_ACTION);
        assert_eq!(
            plain_answer(&db, &helper, "approve"),
            crate::envelope_api::RESUME_ACTION
        );
        assert_eq!(
            plain_answer(&db, &helper, "reject"),
            crate::envelope_api::STOP_ACTION
        );
        assert_eq!(plain_answer(&db, &other, "approve"), "approve");
        assert_eq!(plain_answer(&db, &desk, "dismiss"), "dismiss");
    }
}
