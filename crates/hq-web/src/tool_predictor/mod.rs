//! Shadow-only evaluation. The only serializable values are aggregate counts and status.

mod score;
mod turns;

use std::sync::Arc;

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use hq_agent::{native_hq::uses_vault_tool_tiering, tool_hint::likely_tools};
use hq_memory::local_embed::embed_cached_only;
use hq_tool_api::traits::{self, Trait};
use serde::Serialize;

use crate::{WsState, auth::WebCredential};
use score::{Score, ThresholdScore};
use turns::History;

const REPORT_DAYS: i64 = 30;

#[derive(Serialize)]
struct Report {
    turns_evaluated: usize,
    turns_that_called_tool_search: usize,
    turns_that_used_a_deferred_tool: usize,
    tool_rows_not_attributable: u64,
    turns_without_session_link: u64,
    keyword: Option<Score>,
    local_embedder_available: bool,
    neighbours: Option<Vec<ThresholdScore>>,
}

pub(crate) async fn report_handler(
    credential: Option<Extension<WebCredential>>,
    State(state): State<Arc<WsState>>,
) -> Response {
    if credential.is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let until = chrono::Utc::now().timestamp();
    let since = until - REPORT_DAYS * hq_db::adoption::DAY_SECS;
    let Ok(history) = state
        .db_blocking(move |c| turns::read(c, since, until))
        .await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let vectors = embed_cached_only(history.turns.iter().map(|t| t.text.clone()).collect()).await;
    let Ok(report) =
        tokio::task::spawn_blocking(move || make_report(&state, &history, vectors.ok().as_deref()))
            .await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    ([(header::CACHE_CONTROL, "no-store")], Json(report)).into_response()
}

fn make_report(state: &WsState, history: &History, vectors: Option<&[Vec<f32>]>) -> Report {
    let keyword = state.registry.as_ref().map(|registry| {
        let mobile = state
            .hq_config
            .as_ref()
            .is_some_and(|config| config.sends_slim_prompt());
        let catalog: Vec<_> = registry
            .list()
            .into_iter()
            .filter(|tool| !traits::has(&tool.name, Trait::EagerPhone))
            .filter(|tool| mobile || !traits::has(&tool.name, Trait::CapabilityFloor))
            .filter_map(|summary| registry.get(&summary.name))
            .map(|tool| (tool.name().to_string(), tool.effective_hint().into_owned()))
            .collect();
        let mut score = Score::default();
        for turn in &history.turns {
            let predictions = if mobile || uses_vault_tool_tiering(&turn.text) {
                likely_tools(&turn.text, &catalog)
            } else {
                Vec::new()
            };
            score.add(predictions, turn);
        }
        score
    });
    let vectors = vectors.filter(|vectors| vectors.len() == history.turns.len());
    Report {
        turns_evaluated: history.turns.len(),
        turns_that_called_tool_search: history.turns.iter().filter(|turn| turn.searched).count(),
        turns_that_used_a_deferred_tool: history
            .turns
            .iter()
            .filter(|turn| !turn.deferred.is_empty())
            .count(),
        tool_rows_not_attributable: history.tool_rows_not_attributable,
        turns_without_session_link: history.turns_without_session_link,
        keyword,
        local_embedder_available: vectors.is_some(),
        neighbours: vectors.map(|vectors| score::evaluate(&history.turns, vectors)),
    }
}

#[cfg(test)]
mod tests;
