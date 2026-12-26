//! "Sign in" on a website login in the owner's Lockbox screen (`hq_tools::browser::owner_sign_in`).
//!
//! Owner-only, like the rest of the Lockbox screen. A press only starts a sign-in: unless the owner
//! said yes to this login in the last eight hours, the same card a chat would raise goes up and
//! nothing is typed until it is answered with a signed yes. No answer carries a value.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hq_tools::browser::owner_sign_in::{self, Place};
use serde::Deserialize;

use crate::WsState;
use crate::error::ApiError;
use crate::lockbox_api::Owner;
use crate::secrets_api::require_owner;

pub(crate) fn routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/api/lockbox/items/{name}/sign-in", post(begin))
        .route("/api/lockbox/sign-ins/{id}", get(status))
}

#[derive(Deserialize, Default)]
struct BeginBody {
    #[serde(default)]
    computer: Option<String>,
    #[serde(default)]
    profile: Option<String>,
}

async fn begin(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Path(name): Path<String>,
    body: Option<Json<BeginBody>>,
) -> Response {
    if let Some(refused) = require_owner(&state, &headers, who.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    let body = body.map(|b| b.0).unwrap_or_default();
    let place = Place {
        computer: body.computer,
        profile: body.profile,
    };
    match owner_sign_in::begin(state.db.clone(), name, place).await {
        Ok(run) => {
            // The card, when one went up, shows in every open app at once.
            state.announce_change("notifications");
            Json(run).into_response()
        }
        // Every refusal here is written for the owner to read and names no value.
        Err(e) => ApiError::Unprocessable(e.to_string()).into_response(),
    }
}

async fn status(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Path(id): Path<String>,
) -> Response {
    if let Some(refused) = require_owner(&state, &headers, who.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    match owner_sign_in::status(&id) {
        Some(run) => Json(run).into_response(),
        None => ApiError::NotFound("that sign-in is over".into()).into_response(),
    }
}
