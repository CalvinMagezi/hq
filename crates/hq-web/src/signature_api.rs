//! The owner's saved signature: `GET`, `PUT` and `DELETE /api/signature`, and
//! `POST /api/signature/photo` for a picture of it on paper.
//!
//! Owner routes behind the same sign-in as Settings. No tool a model calls reaches them, so the
//! signature HQ stamps on a form is always one the owner drew or photographed themselves.

use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get, post};
use hq_convert::pdf_form::{Signature, from_photo};
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

const MAX_DRAWING_BYTES: usize = 1024 * 1024;
const MAX_PHOTO_BYTES: usize = 15 * 1024 * 1024;

pub(crate) fn route() -> MethodRouter<Arc<WsState>> {
    get(read)
        .put(save)
        .delete(remove)
        .layer(DefaultBodyLimit::max(MAX_DRAWING_BYTES))
}

pub(crate) fn photo_route() -> MethodRouter<Arc<WsState>> {
    post(photo).layer(DefaultBodyLimit::max(MAX_PHOTO_BYTES))
}

fn failed(e: impl std::fmt::Display) -> Response {
    ApiError::internal(format!("could not reach the saved signature: {e}")).into_response()
}

fn shown(signature: Option<Signature>) -> Json<Value> {
    Json(json!({ "saved": signature.is_some(), "signature": signature }))
}

async fn read(State(state): State<Arc<WsState>>) -> Response {
    match hq_db::owner_prefs::signature(&state.db) {
        Ok(saved) => shown(saved.and_then(|s| serde_json::from_str(&s).ok())).into_response(),
        Err(e) => failed(e),
    }
}

fn keep(state: &WsState, signature: Signature) -> Response {
    let kept = serde_json::to_string(&signature)
        .map_err(anyhow::Error::from)
        .and_then(|json| hq_db::owner_prefs::save_drawn_signature(&state.db, &json));
    match kept {
        Ok(()) => shown(Some(signature)).into_response(),
        Err(e) => failed(e),
    }
}

/// Lines drawn on a pad. A picture is taken only through [`photo`], which cleans it.
async fn save(State(state): State<Arc<WsState>>, Json(signature): Json<Signature>) -> Response {
    if !matches!(signature, Signature::Strokes { .. }) {
        return ApiError::bad_request("send a picture to /api/signature/photo").into_response();
    }
    match signature.check() {
        Ok(()) => keep(&state, signature),
        Err(e) => ApiError::bad_request(e.to_string()).into_response(),
    }
}

async fn photo(State(state): State<Arc<WsState>>, body: Bytes) -> Response {
    let cleaned = tokio::task::spawn_blocking(move || from_photo(&body)).await;
    match cleaned {
        Ok(Ok(signature)) => keep(&state, signature),
        Ok(Err(e)) => ApiError::bad_request(e.to_string()).into_response(),
        Err(e) => failed(e),
    }
}

async fn remove(State(state): State<Arc<WsState>>) -> Response {
    match hq_db::owner_prefs::remove_drawn_signature(&state.db) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => failed(e),
    }
}
