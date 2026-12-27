//! `GET /api/work`: what is running beside the main chat, for the Work screen on web and phone
//! (`docs/WORK_STREAMS.md`). Jobs the owner sent beside a reply and helpers at work, in one list so
//! both apps count and draw the same thing. Running things only: a finished job's answer is in the
//! chat, and nothing here is a backlog.

use crate::WsState;
use crate::error::ApiError;
use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) async fn list_handler(State(state): State<Arc<WsState>>) -> Response {
    match items(&state).await {
        Ok(items) => Json(json!({ "items": items })).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

async fn items(state: &WsState) -> anyhow::Result<Vec<Value>> {
    let mut items = crate::ws::at_work(state).await?;
    let helpers = state.db.with_conn(hq_db::running_work::busy_helpers)?;
    items.extend(helpers.into_iter().map(|h| {
        json!({
            "kind": "helper",
            "id": h.id,
            "title": h.title,
            "agent": h.harness,
            "host": h.host,
            "state": if h.needs_owner { "waiting" } else { "working" },
            "since": h.since,
        })
    }));
    Ok(items)
}
