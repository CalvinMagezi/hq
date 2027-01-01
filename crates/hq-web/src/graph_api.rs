//! `GET /api/graph`: the owner's notes and tasks as points and lines (`hq_db::vault_graph`),
//! for the Graph page. It reads only the database, so it is cheap on the phone that serves it.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use hq_db::vault_graph::{self, Graph};
use serde::Deserialize;

use crate::error::ApiError;
use crate::{WsState, kept_files};

#[derive(Debug, Deserialize)]
pub(crate) struct GraphParams {
    /// `1` adds finished and shelved tasks.
    #[serde(default)]
    finished: u8,
}

pub(crate) async fn graph_handler(
    State(state): State<Arc<WsState>>,
    Query(params): Query<GraphParams>,
) -> Result<Json<Graph>, ApiError> {
    let graph = state
        .db_blocking(move |c| {
            vault_graph::build(c, params.finished == 1, &|path| !kept_files::is_kept(path))
        })
        .await
        .map_err(ApiError::from)?;
    Ok(Json(graph))
}
