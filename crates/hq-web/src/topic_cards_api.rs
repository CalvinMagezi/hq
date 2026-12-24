//! `POST /api/topics/cards/{message_id}`: the owner's answer to a topic HQ offered under a reply
//! (`docs/TOPICS_CONTRACT.md` section 11).
//!
//! The app names the card, never the words: what is sent is the prompt saved with the reply, which is
//! the one the card showed. Only the first answer counts, so two devices tapping at once start the
//! work once.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use hq_db::topics::cards::{self, Answer, Kind, TopicCard};
use hq_db::topics::wire::TopicRef;
use hq_db::topics::{chat, find, store};
use serde::Deserialize;
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;
use crate::topics_api::{broadcast_sync, enabled, off};
use crate::ws;

#[derive(Deserialize)]
pub(crate) struct AnswerRequest {
    /// Which of the reply's cards.
    #[serde(default)]
    index: usize,
    /// Send it, or "Not now".
    take: bool,
}

pub(crate) async fn answer_handler(
    State(state): State<Arc<WsState>>,
    Path(message_id): Path<String>,
    Json(req): Json<AnswerRequest>,
) -> Response {
    if !enabled(&state) {
        return off().into_response();
    }
    match answer(&state, &message_id, &req).await {
        Ok(body) => Json(body).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn answer(
    state: &Arc<WsState>,
    message_id: &str,
    req: &AnswerRequest,
) -> Result<serde_json::Value, ApiError> {
    let with = if req.take {
        Answer::Taken
    } else {
        Answer::Declined
    };
    let (id, index) = (message_id.to_string(), req.index);
    let (card, first) = state
        .db_blocking(move |c| {
            let Some(card) = cards::read(c, &id, index)?.filter(|c| c.kind == Kind::Offer) else {
                return Ok(None);
            };
            let first = cards::answer(c, &id, index, with)?;
            Ok(Some((card, first)))
        })
        .await?
        .ok_or_else(|| ApiError::NotFound("unknown_card".into()))?;
    if !first {
        return Err(ApiError::Conflict("answered_already".into()));
    }
    if !req.take {
        tell_devices(state, Vec::new()).await;
        return Ok(json!({ "ok": true }));
    }
    match take(state, message_id, index, &card).await {
        Ok((topic, thread_id)) => {
            tell_devices(state, vec![topic.id.clone()]).await;
            Ok(json!({ "ok": true, "topic": topic, "thread_id": thread_id }))
        }
        Err(e) => {
            let id = message_id.to_string();
            state
                .db_blocking(move |c| cards::reopen(c, &id, index))
                .await?;
            Err(e)
        }
    }
}

/// Finds or makes the topic, sends the prompt in its chat, and files what led to it there.
async fn take(
    state: &Arc<WsState>,
    message_id: &str,
    index: usize,
    card: &TopicCard,
) -> Result<(TopicRef, String), ApiError> {
    let (id, name) = (card.topic.as_ref().map(|t| t.id.clone()), card.name.clone());
    let known = state
        .db_blocking(move |c| match id {
            Some(id) => store::resolve(c, &id),
            None => find::same_name(c, &name),
        })
        .await?;
    let (topic, made) = match known {
        Some(t) => (t.as_ref(), None),
        // Its topic was removed since, or there never was one.
        None => ws::create_topic(state, &card.name)
            .map_err(|e| ApiError::Conflict(e.code().to_string()))?,
    };
    if let Err(refused) =
        ws::send_to_topic(state, &topic.id, &card.prompt, ws::Report::Nothing).await
    {
        ws::take_back_topic(state, made);
        return Err(ApiError::Conflict(refused.0));
    }
    let (id, to) = (message_id.to_string(), topic.clone());
    let thread = state
        .db_blocking(move |c| {
            cards::set_topic(c, &id, index, &to)?;
            cards::file_origin(c, &id, &to.id)?;
            chat::thread_of(c, &to.id)
        })
        .await?
        .ok_or_else(|| ApiError::NotFound("unknown_topic".into()))?;
    Ok((topic, thread))
}

/// Every device draws the card from the saved reply, so each one reads it again.
async fn tell_devices(state: &Arc<WsState>, topics: Vec<String>) {
    let read = state
        .db_blocking(|c| Ok((hq_db::chat::main_thread(c)?.thread_id, store::rev(c)?)))
        .await;
    if let Ok((thread, rev)) = read {
        broadcast_sync(state, &thread, rev, topics);
    }
}

#[cfg(test)]
#[path = "topic_cards_api_tests.rs"]
mod tests;
