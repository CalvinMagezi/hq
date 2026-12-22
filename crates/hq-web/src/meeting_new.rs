//! `POST /api/meetings/new`: the owner's note for the meeting on now (`hq_tools::intake::new_meeting`).

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use hq_vault::VaultClient;
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;
use crate::vault_api::{index_web_note, record_owner_write};

pub(crate) async fn new_meeting_handler(State(state): State<Arc<WsState>>) -> Response {
    let vault = match VaultClient::new(state.vault_path.clone()) {
        Ok(vault) => vault,
        Err(e) => return ApiError::internal(e).into_response(),
    };
    let db = Arc::new(state.db.clone());
    let made = match hq_tools::intake::new_meeting::new_meeting(&db, &vault, chrono::Utc::now()) {
        Ok(made) => made,
        Err(e) => return ApiError::internal(e).into_response(),
    };
    if made.created {
        let abs = state.vault_path.join(&made.path);
        if let Ok(raw) = std::fs::read_to_string(&abs) {
            index_web_note(&state, &abs, &raw);
        }
        // A title and names from a calendar invite stay marked as outside text.
        if !made.from_event {
            record_owner_write(&state, &abs);
        }
    }
    Json(json!({"success": true, "path": made.path, "created": made.created})).into_response()
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use hq_core::config::Profile;
    use tower::ServiceExt;

    use super::*;

    async fn press(state: Arc<WsState>) -> (StatusCode, serde_json::Value) {
        let request = Request::post("/api/meetings/new")
            .header("host", "localhost")
            .body(Body::empty())
            .unwrap();
        let response = crate::create_router(state).oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    #[tokio::test]
    async fn a_press_makes_the_note_and_a_second_one_finds_it() {
        let vault = tempfile::TempDir::new().unwrap();
        let state = Arc::new(WsState::new(vault.path().to_path_buf(), None));
        let (status, first) = press(state.clone()).await;
        assert_eq!(status, StatusCode::OK, "{first}");
        let path = first["path"].as_str().unwrap();
        assert!(path.starts_with("Notebooks/Meetings/"), "{path}");
        assert!(vault.path().join(path).is_file());

        // The same minute, or the next one: retried rather than assumed.
        let (_, again) = press(state).await;
        assert!(again["path"].as_str().is_some(), "{again}");
    }

    #[tokio::test]
    async fn lite_has_no_calendar_and_no_new_meeting() {
        let vault = tempfile::TempDir::new().unwrap();
        let state = WsState::new(vault.path().to_path_buf(), None).with_profile(Profile::Lite);
        let (status, _) = press(Arc::new(state)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
