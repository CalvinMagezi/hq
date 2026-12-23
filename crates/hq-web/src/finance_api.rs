//! `POST /api/finance/import/{action_id}`: where the phone hands over the messages a
//! `finance_import_messages` call approved. The messages go to the ledger and nowhere else: the
//! route settles the action with counts, so the model never sees a message, and the body is not
//! logged. The action id is random, single use and tied to an approved, acknowledged action, so it
//! is the only credential the route takes. It sits behind the same sign-in and origin guard as
//! every other `/api` route, which an MCP key does not pass.
//!
//! `POST /api/finance/auto-import` and `GET`/`POST /api/finance/review` are the owner's own: the
//! phone's automatic import and review screen. They are not tools, refuse API keys, and every
//! ledger write here holds the note lock that the Sheets routes hold.

use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use hq_finance::ledger::{Edit, LedgerError};
use hq_finance::parse::TRANSACTION_SENDERS;
use hq_finance::store::{LEDGER_REL, Message, Receipt, apply_edits, import_messages, list_drafts};
use hq_tools::device_actions::{Reject, finalize_for};
use hq_tools::finance::IMPORT_ACTION_NAME;
use serde_json::{Value, json};

use crate::WsState;
use crate::auth::WebCredential;
use crate::secrets_api::require_owner;

pub(crate) const IMPORT_PATH: &str = "/api/finance/import/{action_id}";

/// Two thousand messages of a few hundred characters each.
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_MESSAGES: usize = 2_000;
pub(crate) const AUTO_IMPORT_PATH: &str = "/api/finance/auto-import";
pub(crate) const REVIEW_PATH: &str = "/api/finance/review";

pub(crate) fn routes(router: axum::Router<Arc<WsState>>) -> axum::Router<Arc<WsState>> {
    router
        .route(
            IMPORT_PATH,
            post(import_handler).layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .route(
            AUTO_IMPORT_PATH,
            post(auto_import_handler).layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .route(REVIEW_PATH, get(review_handler).merge(post(edits_handler)))
}

#[derive(serde::Deserialize)]
struct Upload {
    messages: Vec<Message>,
}

fn refusal(status: StatusCode, reason: &str) -> Response {
    (status, Json(json!({"error": reason}))).into_response()
}

fn rejected(why: Reject) -> Response {
    match why {
        Reject::Unknown => refusal(StatusCode::NOT_FOUND, "unknown_action"),
        Reject::Expired => refusal(StatusCode::GONE, "expired"),
        Reject::Resolved => refusal(StatusCode::CONFLICT, "already_resolved"),
    }
}

/// The senders HQ told the phone to read, taken from the action's own payload so a phone cannot
/// widen them. Anything the payload does not name is dropped before parsing.
fn allowed_senders(payload: &Value) -> Vec<String> {
    payload
        .get("senders")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn settle_body(receipt: &Receipt) -> Value {
    json!({
        "v": 1,
        "outcome": hq_tools::finance::outcome::IMPORTED,
        "seen": receipt.seen,
        "ignored": receipt.ignored,
        "transactions": receipt.transactions,
        "added": receipt.added,
        "waiting_for_review": receipt.waiting_for_review,
    })
}

async fn import_handler(
    State(state): State<Arc<WsState>>,
    Path(action_id): Path<String>,
    Json(upload): Json<Upload>,
) -> Response {
    let payload = match state
        .device_actions
        .claim_upload(&action_id, IMPORT_ACTION_NAME)
    {
        Ok(p) => p,
        Err(why) => return rejected(why),
    };
    if upload.messages.len() > MAX_MESSAGES {
        return refusal(StatusCode::PAYLOAD_TOO_LARGE, "too_many_messages");
    }
    let senders = allowed_senders(&payload);
    let vault = state.vault_path.clone();
    let messages = upload.messages;
    let result = locked(move || {
        let sender_refs: Vec<&str> = senders.iter().map(String::as_str).collect();
        let code = hq_tools::finance::payee_coder();
        import_messages(&vault, &messages, &sender_refs, &code)
    })
    .await;
    if matches!(result, Ok(Ok(_))) {
        announce(&state);
    }
    let body = match result {
        Ok(Ok(receipt)) => settle_body(&receipt),
        // The reason is a fixed word: an I/O error can quote a path.
        _ => {
            json!({"v": 1, "outcome": hq_tools::finance::outcome::READ_FAILED, "reason": "ledger_not_written"})
        }
    };
    let finalize = |b: &Value, p: &Value| finalize_for(IMPORT_ACTION_NAME, b, p);
    if let Err(why) = state.device_actions.settle(&action_id, &body, finalize) {
        return rejected(why);
    }
    // Counts only: they are the same numbers the model is told.
    tracing::info!(%action_id, phase = "finance_import", "device action");
    if body["outcome"] == hq_tools::finance::outcome::IMPORTED {
        Json(body).into_response()
    } else {
        refusal(StatusCode::INTERNAL_SERVER_ERROR, "ledger_not_written")
    }
}

/// Runs a ledger write off the async threads, holding the lock every writer of the note holds.
async fn locked<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<std::io::Result<T>, tokio::task::JoinError> {
    tokio::task::spawn_blocking(move || {
        let _held = hq_vault::note_lock::lock_note(LEDGER_REL);
        work()
    })
    .await
}

/// Tells an open sheet the ledger changed. The event carries the path and a revision, no content.
fn announce(state: &WsState) {
    #[cfg(feature = "suite")]
    crate::suite_api::announce_written(state, LEDGER_REL);
    #[cfg(not(feature = "suite"))]
    let _ = state;
}

/// Only fixed words go out: an I/O error can quote a path.
fn ledger_refusal(err: &std::io::Error) -> Response {
    match err.get_ref().and_then(|e| e.downcast_ref::<LedgerError>()) {
        Some(LedgerError::Unreadable) => {
            refusal(StatusCode::CONFLICT, hq_finance::ledger::LEDGER_UNREADABLE)
        }
        Some(LedgerError::Invalid(reason)) => refusal(StatusCode::BAD_REQUEST, reason),
        None => refusal(StatusCode::INTERNAL_SERVER_ERROR, "ledger_not_written"),
    }
}

fn unfinished() -> Response {
    refusal(StatusCode::INTERNAL_SERVER_ERROR, "ledger_not_written")
}

async fn auto_import_handler(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Option<axum::Extension<WebCredential>>,
    upload: Result<Json<Upload>, JsonRejection>,
) -> Response {
    if let Some(resp) = require_owner(&state, &headers, credential.as_ref().map(|e| &e.0)).await {
        return resp;
    }
    // The extractor's own message can quote the body, so it is replaced with a fixed word.
    let Ok(Json(upload)) = upload else {
        return refusal(StatusCode::BAD_REQUEST, "bad_body");
    };
    if upload.messages.len() > MAX_MESSAGES {
        return refusal(StatusCode::PAYLOAD_TOO_LARGE, "too_many_messages");
    }
    let vault = state.vault_path.clone();
    let result = locked(move || {
        let code = hq_tools::finance::payee_coder();
        import_messages(&vault, &upload.messages, TRANSACTION_SENDERS, &code)
    })
    .await;
    match result {
        Ok(Ok(receipt)) => {
            announce(&state);
            tracing::info!(added = receipt.added, "finance auto import");
            Json(receipt).into_response()
        }
        Ok(Err(err)) => ledger_refusal(&err),
        Err(_) => unfinished(),
    }
}

async fn review_handler(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Option<axum::Extension<WebCredential>>,
) -> Response {
    if let Some(resp) = require_owner(&state, &headers, credential.as_ref().map(|e| &e.0)).await {
        return resp;
    }
    let vault = state.vault_path.clone();
    match tokio::task::spawn_blocking(move || list_drafts(&vault)).await {
        Ok(Ok(rows)) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"rows": rows})),
        )
            .into_response(),
        Ok(Err(err)) => ledger_refusal(&err),
        Err(_) => unfinished(),
    }
}

#[derive(serde::Deserialize)]
struct Edits {
    edits: Vec<Edit>,
}

async fn edits_handler(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Option<axum::Extension<WebCredential>>,
    body: Result<Json<Edits>, JsonRejection>,
) -> Response {
    if let Some(resp) = require_owner(&state, &headers, credential.as_ref().map(|e| &e.0)).await {
        return resp;
    }
    let Ok(Json(body)) = body else {
        return refusal(StatusCode::BAD_REQUEST, "bad_body");
    };
    if body.edits.len() > MAX_MESSAGES {
        return refusal(StatusCode::PAYLOAD_TOO_LARGE, "too_many_edits");
    }
    let vault = state.vault_path.clone();
    match locked(move || apply_edits(&vault, &body.edits)).await {
        Ok(Ok(results)) => {
            announce(&state);
            tracing::info!(edits = results.len(), "finance review");
            Json(json!({"results": results})).into_response()
        }
        Ok(Err(err)) => ledger_refusal(&err),
        Err(_) => unfinished(),
    }
}

#[cfg(test)]
#[path = "finance_api_tests.rs"]
mod tests;
