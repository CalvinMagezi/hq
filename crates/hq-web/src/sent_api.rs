//! The owner's Send page (`docs/SEND_TO_DEVICES.md`): text waiting to be copied, sending some from the
//! device in hand, and removing it.
//!
//! Owner-only, like `lockbox_api`: every route refuses an API key and an instance with no web
//! sign-in. This is the one place the text comes back out; no tool reads it. Saved keys and logins are
//! not reachable from here.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use hq_db::Database;
use hq_lockbox::{Lockbox, Sent, Who};
use hq_tools::send_to_devices;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;
use crate::lockbox_api::{Owner, api_error};
use crate::secrets_api::require_owner;

pub(crate) fn routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/api/sent", get(show).post(put).delete(clear))
        .route("/api/sent/{id}", delete(remove))
}

/// Runs `f` for the owner, off the async runtime: it reads files, and on a Mac the first use reads the
/// Keychain.
async fn owner(
    state: &Arc<WsState>,
    headers: &HeaderMap,
    credential: Owner,
    f: impl FnOnce(&Database, &Lockbox) -> anyhow::Result<Value> + Send + 'static,
) -> Response {
    if let Some(refused) = require_owner(state, headers, credential.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    let db = state.db.clone();
    let done = tokio::task::spawn_blocking(move || {
        let lockbox = hq_lockbox::installed()?;
        f(&db, &lockbox)
    })
    .await;
    match done {
        // What was sent may be a password: nothing between here and the page keeps a copy.
        Ok(Ok(v)) => ([("cache-control", "no-store")], Json(v)).into_response(),
        Ok(Err(e)) => match e.downcast::<hq_lockbox::LockboxError>() {
            Ok(e) => api_error(e).into_response(),
            Err(e) => ApiError::internal(e).into_response(),
        },
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// `GET /api/sent`: what is waiting, newest first.
async fn show(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Owner,
) -> Response {
    let driving = hq_tools::computer_screen::driving();
    owner(&state, &headers, credential, move |_, lockbox| {
        picture(lockbox.sent()?, lockbox.is_frozen(), driving)
    })
    .await
}

/// What the page is shown. While HQ clicks and types on a screen the words stay here: it could be the
/// one looking at the page, and no agent reads what is waiting.
fn picture(mut items: Vec<Sent>, shut: bool, driving: bool) -> anyhow::Result<Value> {
    if driving {
        items.iter_mut().for_each(|item| item.text.clear());
    }
    Ok(json!({"items": items, "shut": shut, "hidden": driving}))
}

#[derive(Deserialize)]
struct Put {
    text: String,
    #[serde(default)]
    secret: bool,
}

/// `POST /api/sent`: the owner sends text from the device in hand.
async fn put(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Owner,
    Json(body): Json<Put>,
) -> Response {
    let from = crate::screen_api::asked_from(&state, credential.as_ref().map(|c| &c.0));
    owner(&state, &headers, credential, move |db, lockbox| {
        let who = Who::Device(from);
        let sent = send_to_devices::send(db, lockbox, &who, &body.text, body.secret)?;
        Ok(json!({"id": sent.id}))
    })
    .await
}

/// `DELETE /api/sent/{id}`.
async fn remove(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Owner,
    Path(id): Path<String>,
) -> Response {
    owner(&state, &headers, credential, move |db, lockbox| {
        Ok(json!({"removed": send_to_devices::remove(db, lockbox, &id)?}))
    })
    .await
}

/// `DELETE /api/sent`: all of it.
async fn clear(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Owner,
) -> Response {
    owner(&state, &headers, credential, |db, lockbox| {
        Ok(json!({"removed": send_to_devices::clear(db, lockbox)?}))
    })
    .await
}

// The sign-in rig these use is the Lockbox routes' own, which is unix only.
#[cfg(all(test, unix))]
mod tests;
