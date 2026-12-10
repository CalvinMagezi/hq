//! A joining device waiting for its six digits, shown in the Sign-off queue. It only informs: the
//! item has no approve action, its one button opens the desktop app's pairing screen, and no route
//! here completes or approves a pairing. The desktop tells HQ a request is pending through one
//! narrow route that takes only `{name, expires_at}`.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use hq_core::types::{ValueItem, ValueKind};
use serde::Deserialize;

use crate::WsState;
use crate::error::ApiError;

/// Inbox source of the pairing request item.
pub(crate) const PAIRING_SOURCE: &str = "desktop-pairing";
/// One pending request at a time: a new one replaces the old one under this key.
const PAIRING_KEY: &str = "desktop-pairing:pending";
/// The address the card's one button opens: the desktop app's pairing screen.
pub(crate) const PAIRING_LINK: &str = "hq-desktop://pairing";
const MAX_NAME_CHARS: usize = 64;
/// A pairing code lives 10 minutes; a request may not claim much longer than that.
const MAX_PENDING_SECS: i64 = 15 * 60;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PendingBody {
    name: String,
    /// Unix seconds.
    expires_at: i64,
}

fn valid_name(name: &str) -> Option<&str> {
    let name = name.trim();
    (!name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.chars().any(char::is_control))
    .then_some(name)
}

/// `POST /api/desktop/pairing-pending`: replaces any earlier pending request.
pub(crate) async fn pending_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<PendingBody>,
) -> Response {
    let now = chrono::Utc::now();
    let Some(name) = valid_name(&body.name) else {
        return ApiError::bad_request("name must be 1 to 64 printable characters").into_response();
    };
    let left = body.expires_at - now.timestamp();
    if left <= 0 || left > MAX_PENDING_SECS {
        return ApiError::bad_request("expires_at must be within the next 15 minutes")
            .into_response();
    }
    let Some(expires) = chrono::DateTime::from_timestamp(body.expires_at, 0) else {
        return ApiError::bad_request("expires_at is not a time").into_response();
    };
    let mut item = ValueItem::new(
        PAIRING_SOURCE,
        ValueKind::Fyi,
        "A device wants to pair",
        format!(
            "{name} wants to pair with this computer. Open the desktop app to type the six digits."
        ),
    )
    .with_dedup_key(PAIRING_KEY)
    .owner_only(true);
    item.expires_at = Some(expires);
    let result = state
        .db_blocking(move |c| {
            hq_db::value_items::dismiss_open_by_dedup_on(c, PAIRING_SOURCE, PAIRING_KEY)?;
            // `emit` would collapse into the dismissed row, so the replacement is inserted directly.
            hq_db::value_items::insert_on(c, &item)
        })
        .await;
    match result {
        Ok(()) => {
            crate::notifications_api::announce_inbox(&state);
            Json(serde_json::json!({ "ok": true })).into_response()
        }
        Err(e) => ApiError::from(e).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_short_and_printable() {
        assert_eq!(valid_name("  Phone "), Some("Phone"));
        assert!(valid_name("").is_none());
        assert!(valid_name("a\nb").is_none());
        assert!(valid_name(&"x".repeat(MAX_NAME_CHARS + 1)).is_none());
    }

    #[test]
    fn only_dismiss_is_allowed_on_a_pairing_item() {
        let db = hq_db::Database::open_memory().unwrap();
        let item = ValueItem::new(PAIRING_SOURCE, ValueKind::Fyi, "t", "b");
        hq_db::value_items::insert(&db, &item).unwrap();
        for action in ["approve", "engage", "acknowledge", "raise_cap", "open"] {
            assert!(
                crate::desk_cap_api::guard(&db, &item.id, action).is_err(),
                "{action}"
            );
        }
        assert!(crate::desk_cap_api::guard(&db, &item.id, "dismiss").is_ok());
    }

    async fn post(app: &axum::Router, body: serde_json::Value) -> axum::http::StatusCode {
        use tower::ServiceExt;
        let req = axum::http::Request::builder()
            .method("POST")
            .uri("/api/desktop/pairing-pending")
            .header("host", "127.0.0.1:5678")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        app.clone().oneshot(req).await.unwrap().status()
    }

    #[tokio::test]
    async fn a_new_request_replaces_the_old_and_shows_only_a_link_and_dismiss() {
        let vault = tempfile::TempDir::new().unwrap();
        let state = Arc::new(WsState::new(vault.path().to_path_buf(), None));
        let app = crate::create_router(state.clone());
        let soon = chrono::Utc::now().timestamp() + 300;
        for name in ["Old phone", "New phone"] {
            let ok = post(&app, serde_json::json!({"name": name, "expires_at": soon})).await;
            assert_eq!(ok, axum::http::StatusCode::OK);
        }
        let extra_field = serde_json::json!({"name": "x", "expires_at": soon, "approve": true});
        assert!(post(&app, extra_field).await.is_client_error());
        let past = serde_json::json!({"name": "x", "expires_at": 1});
        assert!(post(&app, past).await.is_client_error());

        let res = crate::notifications_api::aggregate_notifications(
            &state.db,
            Some("pending"),
            None,
            50,
            true,
        )
        .unwrap();
        let mine: Vec<_> = res
            .notifications
            .iter()
            .filter(|n| {
                n.metadata.extra.get("source_task").map(String::as_str) == Some(PAIRING_SOURCE)
            })
            .collect();
        assert_eq!(mine.len(), 1);
        assert!(mine[0].description.contains("New phone"));
        assert_eq!(mine[0].actions, vec!["dismiss"]);
        assert_eq!(mine[0].metadata.extra["desktop_link"], PAIRING_LINK);
    }
}
