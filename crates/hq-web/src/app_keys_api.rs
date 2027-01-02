//! The owner's side of apps that read notes (`docs/APP_NOTES.md`): list the keys, make one,
//! remove one. Behind the web sign-in like the rest of `/api`; no tool or agent code names these
//! routes (`tests/app_keys_stay_with_the_owner.rs`).

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use serde::Deserialize;
use serde_json::json;

use crate::WsState;
use crate::app_notes::{clean_folder, slug};
use crate::error::ApiError;

const MAX_KEYS: usize = 20;
const MAX_FOLDERS: usize = 20;
const MAX_NAME_CHARS: usize = 40;
/// Names a folder rule (`egress.rules`) already reads as a model provider, so an app cannot be
/// let in by a rule written for one.
const TAKEN_NAMES: [&str; 9] = [
    "local",
    "anthropic",
    "openai",
    "google",
    "copilot",
    "openrouter",
    "kimi",
    "opencode",
    "ollama",
];

pub(crate) fn routes() -> Router<Arc<WsState>> {
    Router::new()
        .route("/api/app-keys", get(list_handler).post(create_handler))
        .route("/api/app-keys/{id}", delete(delete_handler))
}

fn keys(state: &WsState) -> anyhow::Result<Vec<hq_db::app_notes::AppKey>> {
    state.db.with_conn(hq_db::app_notes::list)
}

/// `GET /api/app-keys`: every key, without its secret.
async fn list_handler(State(state): State<Arc<WsState>>) -> Response {
    match keys(&state) {
        Ok(keys) => Json(json!({ "keys": keys })).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[derive(Deserialize)]
struct NewKey {
    #[serde(default)]
    name: String,
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default)]
    inbox: String,
    #[serde(default)]
    include_private: bool,
}

/// `POST /api/app-keys`: makes a key and shows it this once.
async fn create_handler(State(state): State<Arc<WsState>>, Json(body): Json<NewKey>) -> Response {
    let name = body.name.trim();
    let short = slug(name);
    if short.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return ApiError::bad_request("give the app a name of up to 40 letters").into_response();
    }
    if TAKEN_NAMES.contains(&short.as_str()) {
        return ApiError::bad_request("that name belongs to a model provider, pick another")
            .into_response();
    }
    let folders: Option<Vec<String>> = body.folders.iter().map(|f| clean_folder(f)).collect();
    let inbox = clean_folder(&body.inbox);
    let (Some(mut folders), Some(inbox)) = (folders, inbox) else {
        return ApiError::bad_request("folders must be inside Notebooks").into_response();
    };
    folders.sort();
    folders.dedup();
    if folders.len() > MAX_FOLDERS {
        return ApiError::bad_request("too many folders").into_response();
    }
    if let Some(missing) = folders.iter().find(|f| !state.vault_path.join(f).is_dir()) {
        return ApiError::bad_request(format!("there is no folder called {missing}"))
            .into_response();
    }
    match keys(&state) {
        Ok(held) if held.len() >= MAX_KEYS => {
            return ApiError::bad_request("remove a key before making another").into_response();
        }
        Ok(_) => {}
        Err(e) => return ApiError::internal(e).into_response(),
    }
    let secret = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let made = state.db.with_conn(|c| {
        hq_db::app_notes::create(
            c,
            name,
            &folders,
            &inbox,
            body.include_private,
            &secret,
            chrono::Utc::now().timestamp(),
        )
    });
    match made {
        Ok(made) => {
            tracing::info!(id = %made.id, "web: the owner made a notes key for an app");
            let mut response = Json(json!({ "id": made.id, "key": made.key })).into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// `DELETE /api/app-keys/{id}`: the key stops working at once. Notes it sent stay.
async fn delete_handler(State(state): State<Arc<WsState>>, Path(id): Path<String>) -> Response {
    match state.db.with_conn(|c| hq_db::app_notes::delete(c, &id)) {
        Ok(true) => Json(json!({ "success": true })).into_response(),
        Ok(false) => ApiError::not_found().into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}
