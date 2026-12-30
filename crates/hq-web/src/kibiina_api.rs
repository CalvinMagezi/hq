//! The eight words of a circle HQ just started, shown to the owner and nobody else
//! (`hq_tools::kibiina_circle::words`).
//!
//! Owner-only, like `secrets_api`: every route refuses an API key and an instance with no web
//! sign-in, and reading or forgetting the words also needs the app unlocked when a PIN is set.
//! No tool reads these routes' answers, and nothing here writes them anywhere.

use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, header::CACHE_CONTROL};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hq_tools::kibiina_circle::words::words;
use serde_json::{Value, json};

use crate::WsState;
use crate::app_lock_gate::locked;
use crate::error::ApiError;
use crate::lockbox_api::Owner;
use crate::secrets_api::require_owner;

pub(crate) fn routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/api/kibiina/words", get(waiting))
        .route("/api/kibiina/words/show", post(show))
        .route("/api/kibiina/words/done", post(done))
}

/// Nothing between here and the page keeps a copy.
fn answer(body: Value) -> Response {
    ([(CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// `GET /api/kibiina/words`: whether words wait, and for which circle. Never the words.
async fn waiting(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Owner,
) -> Response {
    if let Some(refused) = require_owner(&state, &headers, credential.as_ref().map(|e| &e.0)).await
    {
        return refused;
    }
    answer(json!({ "waiting": words().waiting() }))
}

/// The owner, with the app unlocked when it has a PIN. A PIN that cannot be read counts as set.
async fn owner_unlocked(
    state: &Arc<WsState>,
    headers: &HeaderMap,
    credential: &Owner,
) -> Option<Response> {
    if let Some(refused) = require_owner(state, headers, credential.as_ref().map(|e| &e.0)).await {
        return Some(refused);
    }
    let pin_set = state.db.with_conn(hq_db::app_lock::is_set).unwrap_or(true);
    (pin_set && !crate::app_lock_api::unlocked(state, headers)).then(locked)
}

async fn show(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Owner,
) -> Response {
    if let Some(refused) = owner_unlocked(&state, &headers, &credential).await {
        return refused;
    }
    match words().show() {
        Some(list) => answer(json!({ "words": &*list })),
        None => ApiError::Gone(
            "HQ no longer has the words. On the computer that started the circle, `kibiina new-words` makes a new set."
                .into(),
        )
        .into_response(),
    }
}

async fn done(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Owner,
) -> Response {
    if let Some(refused) = owner_unlocked(&state, &headers, &credential).await {
        return refused;
    }
    answer(json!({ "forgotten": words().done() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::router::create_router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    /// One test, since the words are one per process.
    #[tokio::test]
    async fn the_words_reach_the_signed_in_owner_and_nobody_else() {
        let vault = tempfile::TempDir::new().unwrap();
        let mut state = WsState::new(vault.path().to_path_buf(), None);
        state.web_auth_token = Some("owner-secret-token".into());
        let app = create_router(Arc::new(state));
        let made = [
            "one", "two", "three", "four", "five", "six", "seven", "eight",
        ];
        words().hold("home", "laptop", made.map(String::from).to_vec());

        let call = async |method: &str, path: &str, headers: &[(&str, &str)]| {
            let mut req = Request::builder().method(method).uri(path);
            for (name, value) in headers {
                req = req.header(*name, *value);
            }
            let res = app
                .clone()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = res.status();
            let body = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
            (status, String::from_utf8_lossy(&body).into_owned())
        };
        let owner = [("authorization", "Bearer owner-secret-token")];
        let agent = [
            ("authorization", "Bearer owner-secret-token"),
            ("x-api-key", "k"),
        ];

        for headers in [&[][..], &agent[..]] {
            for (method, path) in [
                ("GET", "/api/kibiina/words"),
                ("POST", "/api/kibiina/words/show"),
                ("POST", "/api/kibiina/words/done"),
            ] {
                let (status, body) = call(method, path, headers).await;
                assert!(status.is_client_error(), "{method} {path}: {status}");
                assert!(!body.contains("seven"), "{body}");
            }
        }

        let (status, body) = call("GET", "/api/kibiina/words", &owner).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("laptop") && !body.contains("seven"), "{body}");
        let (status, body) = call("POST", "/api/kibiina/words/show", &owner).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("seven"), "{body}");
        let (_, body) = call("POST", "/api/kibiina/words/done", &owner).await;
        assert!(body.contains("true"), "{body}");
        let (status, _) = call("POST", "/api/kibiina/words/show", &owner).await;
        assert_eq!(status, StatusCode::GONE);
    }
}
