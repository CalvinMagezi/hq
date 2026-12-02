//! The owner's model picker: `GET /api/models` lists what HQ can run on (the Copilot catalog from
//! a cache on disk, plus every configured backend) and `POST /api/model` makes one the main model.
//! The choice is the primary backend in `config.yaml`, so every session, the main chat and the
//! relays use it from their next turn. These routes sit behind the owner's web token; no tool a
//! model can call reaches them.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use hq_tools::model_control::{picker_list, switch_primary};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

#[derive(Deserialize)]
pub(crate) struct ListQuery {
    #[serde(default)]
    refresh: bool,
}

pub(crate) async fn list_handler(
    Query(q): Query<ListQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let list = picker_list(q.refresh).await;
    Ok(Json(serde_json::to_value(list).unwrap_or(Value::Null)))
}

#[derive(Deserialize)]
pub(crate) struct PickBody {
    /// A model id from the list, or the name of a configured backend.
    model: String,
}

pub(crate) async fn pick_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<PickBody>,
) -> Result<impl IntoResponse, ApiError> {
    let name = body.model.trim();
    if name.is_empty() || name.len() > 200 || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request("Pick a model from the list."));
    }
    // Read through the picker's own cache, so a pick on a phone that is slow to reach Copilot still
    // finds the model it just listed.
    let catalog = hq_tools::model_control::load_catalog(false).await;
    let models = (!catalog.models.is_empty()).then_some(catalog.models);
    let out = switch_primary(name, models.as_deref())
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    if out.changed {
        state.announce_change(crate::CHANGE_SETTINGS);
    }
    Ok(Json(json!({
        "ok": true,
        "changed": out.changed,
        "active_model": out.active_model,
        "active_backend": out.backend,
        "applies": "from the next message",
    })))
}
