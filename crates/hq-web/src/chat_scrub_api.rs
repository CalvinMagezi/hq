//! The owner's "Scrub secret" action on one chat message:
//! `POST /api/chat/messages/{id}/scrub-secret`.
//!
//! The body names how to find the secret (`mode`, `line_index`, `prefix`, `suffix`), never the
//! secret. The answer holds counts and the rotation reminder, never message text. Owner only, like
//! secret intake: API keys and an open (token-less) server are refused.

use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use hq_db::secret_scrub::{ScrubError, message_thread_id, scrub_secret};
use serde_json::Value;

use crate::WsState;
use crate::auth::WebCredential;
use crate::error::ApiError;

/// An empty body means "find it yourself" (`{}`); anything else must be a JSON object.
fn parse_body(bytes: &Bytes) -> Result<Value, ApiError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Object(Default::default()));
    }
    serde_json::from_slice(bytes).map_err(|_| ApiError::bad_request("body must be valid JSON"))
}

pub(crate) async fn scrub_secret_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    credential: Option<axum::Extension<WebCredential>>,
    body: Bytes,
) -> Response {
    if let Some(resp) =
        crate::secrets_api::require_owner(&state, &headers, credential.as_ref().map(|e| &e.0)).await
    {
        return resp;
    }
    // The route is not under `/api/threads/{id}`, so the Private chat gate cannot see its thread.
    let private = match private_thread_of(&state, &id) {
        Some((true, pin_set)) => {
            if pin_set && !crate::app_lock_api::unlocked(&state, &headers) {
                return crate::app_lock_gate::locked();
            }
            true
        }
        _ => false,
    };
    let mut res = run_scrub(&state, &id, &body);
    if private {
        res.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    res
}

/// `(private, pin set)` for the message's chat; None when the message is unknown.
fn private_thread_of(state: &WsState, message_id: &str) -> Option<(bool, bool)> {
    let thread = state
        .db
        .with_conn(|c| Ok(message_thread_id(c, message_id).ok().flatten()))
        .ok()
        .flatten()?;
    Some(crate::app_lock_gate::private_and_set(state, &thread))
}

fn run_scrub(state: &WsState, id: &str, body: &Bytes) -> Response {
    let args = match parse_body(body) {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let selector = match hq_tools::chat_scrub::parse_selector(&args) {
        Ok(s) => s,
        Err(e) => return ApiError::bad_request(e).into_response(),
    };
    let result = state
        .db
        .with_conn(|conn| Ok(scrub_secret(conn, id, &selector)));
    match result {
        Err(e) => ApiError::internal(e).into_response(),
        Ok(Err(ScrubError::MessageNotFound)) => {
            ApiError::NotFound("no message with that id".into()).into_response()
        }
        Ok(Err(e @ (ScrubError::NothingFound | ScrubError::BadSelector(_)))) => {
            ApiError::Unprocessable(e.to_string()).into_response()
        }
        Ok(Err(e)) => ApiError::internal(anyhow::anyhow!(e)).into_response(),
        Ok(Ok(report)) => Json(hq_tools::chat_scrub::answer(Ok(report))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::router::create_router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    const TOKEN: &str = "owner-test-token";

    fn synthetic_key() -> String {
        format!("{}{}", "sk-", "synthetic0123456789abcdefABCDEF")
    }

    fn app_with_secret_message() -> (axum::Router, Arc<WsState>, String) {
        let vault = tempfile::TempDir::new().unwrap();
        let mut state = WsState::new(vault.path().to_path_buf(), None);
        std::mem::forget(vault);
        state.web_auth_token = Some(TOKEN.into());
        let state = Arc::new(state);
        let key = synthetic_key();
        let id = state
            .db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "t", "user", "user")?;
                Ok(
                    hq_db::chat::add_message(c, &t.thread_id, "user", &format!("my key {key}"))?
                        .message_id,
                )
            })
            .unwrap();
        (create_router(state.clone()), state, id)
    }

    fn post(id: &str, auth: Option<&str>, extra: Option<(&str, &str)>) -> Request<Body> {
        let mut req = Request::post(format!("/api/chat/messages/{id}/scrub-secret"))
            .header("content-type", "application/json");
        if let Some(t) = auth {
            req = req.header("authorization", format!("Bearer {t}"));
        }
        if let Some((k, v)) = extra {
            req = req.header(k, v);
        }
        req.body(Body::from("{}")).unwrap()
    }

    #[tokio::test]
    async fn only_the_owner_can_scrub_and_the_answer_holds_no_text() {
        let (app, state, id) = app_with_secret_message();
        let res = app.clone().oneshot(post(&id, None, None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let res = app
            .clone()
            .oneshot(post(&id, Some(TOKEN), Some(("x-api-key", "mcp"))))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .clone()
            .oneshot(post(&id, Some(TOKEN), None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(text.contains("rotate_the_key") && !text.contains(&synthetic_key()));
        let stored: String = state
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT content FROM chat_messages WHERE message_id = ?1",
                    [&id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(!stored.contains(&synthetic_key()));

        let res = app
            .oneshot(post("no-such-message", Some(TOKEN), None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    fn post_body(id: &str, body: &'static str, ctype: bool) -> Request<Body> {
        let mut req = Request::post(format!("/api/chat/messages/{id}/scrub-secret"))
            .header("authorization", format!("Bearer {TOKEN}"));
        if ctype {
            req = req.header("content-type", "application/json");
        }
        req.body(Body::from(body)).unwrap()
    }

    #[tokio::test]
    async fn malformed_json_is_a_400_and_changes_nothing() {
        let (app, state, id) = app_with_secret_message();
        for (body, ctype) in [("{not json", true), ("{not json", false), ("[1,", true)] {
            let res = app
                .clone()
                .oneshot(post_body(&id, body, ctype))
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{body}");
        }
        let stored: String = state
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT content FROM chat_messages WHERE message_id = ?1",
                    [&id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(stored.contains(&synthetic_key()));
        let res = app.oneshot(post_body(&id, "  ", false)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "an empty body is auto mode");
    }

    #[tokio::test]
    async fn a_private_chat_message_needs_an_unlock_and_is_never_cached() {
        let (app, state, id) = app_with_secret_message();
        state
            .db
            .with_conn(|c| {
                let t = hq_db::secret_scrub::message_thread_id(c, &id)
                    .unwrap()
                    .unwrap();
                hq_db::chat::set_thread_private(c, &t, true)?;
                hq_db::app_lock::set_pin(c, "2580", chrono::Utc::now())?;
                Ok(())
            })
            .unwrap();
        let res = app
            .clone()
            .oneshot(post(&id, Some(TOKEN), None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::LOCKED);
        let unlock = state.unlocks.issue(std::time::Instant::now());
        let res = app
            .oneshot(post(
                &id,
                Some(TOKEN),
                Some((crate::app_lock_api::UNLOCK_HEADER, &unlock)),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[CACHE_CONTROL], "no-store");
    }
}
