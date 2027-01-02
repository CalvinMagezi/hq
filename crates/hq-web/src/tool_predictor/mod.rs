//! Shadow-only evaluation. The only serializable values are aggregate counts and status.

mod routes;
mod score;
mod turns;

use std::sync::Arc;

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use hq_agent::tool_hint::likely_tools;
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
    by_route: ByRoute,
}

/// Every route's calls, and the same two predictors scored against the tools that did the work
/// without being in the model's list. The fields above count `tool_search` loads only, as before.
#[derive(Serialize)]
struct ByRoute {
    #[serde(flatten)]
    calls: routes::Calls,
    turns_that_used_a_deferred_tool: usize,
    keyword: Option<Score>,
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
    let scores = state.registry().map(|registry| {
        let mobile = state
            .hq_config
            .as_ref()
            .is_some_and(|config| config.sends_slim_prompt());
        let (loaded, catalog): (Vec<_>, Vec<_>) = registry
            .list()
            .into_iter()
            .filter_map(|summary| registry.get(&summary.name))
            .map(|tool| (tool.name().to_string(), tool.effective_hint().into_owned()))
            // What the chat sends in full, as the session builder decides it.
            .partition(|(name, _)| {
                traits::has(name, Trait::EagerPhone)
                    || (!mobile && traits::has(name, Trait::CapabilityFloor))
            });
        let (mut activated, mut attributed) = (Score::default(), Score::default());
        for turn in &history.turns {
            let named = likely_tools(&turn.text, &catalog, &loaded);
            activated.add(&named, &turn.deferred);
            attributed.add(&named, &turn.attributed);
        }
        (activated, attributed)
    });
    let (keyword, attributed_keyword) = scores.unzip();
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
        neighbours: vectors
            .map(|vectors| score::evaluate(&history.turns, vectors, |turn| &turn.deferred)),
        by_route: ByRoute {
            calls: history.calls.clone(),
            turns_that_used_a_deferred_tool: history
                .turns
                .iter()
                .filter(|turn| !turn.attributed.is_empty())
                .count(),
            keyword: attributed_keyword,
            neighbours: vectors
                .map(|vectors| score::evaluate(&history.turns, vectors, |turn| &turn.attributed)),
        },
    }
}

#[cfg(test)]
mod tests;
