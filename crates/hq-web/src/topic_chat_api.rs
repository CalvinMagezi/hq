//! `/api/topics/{id}/chat` and the topic-chat state on the topic routes
//! (`docs/TOPICS_CONTRACT.md` section 11). A topic's chat is an ordinary chat thread: the app
//! sends the usual `chat` frame with its `thread_id`, and its turns run beside the main chat's.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use hq_db::topics::wire::{Topic, TopicChat, TopicState};
use hq_db::topics::{chat, listing, store};
use serde::Serialize;
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;
use crate::topics_api::{enabled, off};

/// `POST /api/topics/{id}/chat`: the topic's chat, made on first open.
pub(crate) async fn open_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
) -> Response {
    if !enabled(&state) {
        return off().into_response();
    }
    match state.db_blocking(move |c| chat::open(c, &id)).await {
        Ok(Some(o)) => Json(json!({
            "thread_id": o.thread_id,
            "topic_id": o.topic_id,
            "created": o.created,
        }))
        .into_response(),
        Ok(None) => ApiError::NotFound("unknown_topic".into()).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

/// The topic's chat as it is now, or `None` when it has none.
pub(crate) async fn chat_of(state: &Arc<WsState>, topic_id: &str) -> Option<TopicChat> {
    let id = topic_id.to_string();
    let stored = state
        .db_blocking(move |c| match chat::thread_of(c, &id)? {
            Some(thread) => Ok(Some(listing::chat(c, thread)?)),
            None => Ok(None),
        })
        .await
        .inspect_err(|e| tracing::warn!("topic chat: could not be read: {e:#}"))
        .ok()
        .flatten()?;
    Some(live(state, vec![stored]).await.remove(0))
}

/// Fills in what only the running server knows: a reply being written, a request waiting for the
/// owner, and a chat some device is showing right now, where nothing is new.
async fn live(state: &Arc<WsState>, mut chats: Vec<TopicChat>) -> Vec<TopicChat> {
    let shown = state.reply_notices.shown(std::time::Instant::now());
    let waiting = crate::ws::chats_waiting_for_owner(&state.db);
    let turns = state.active_chat_turns.read().await;
    for c in &mut chats {
        c.running = turns.contains_key(&c.thread_id);
        c.needs_owner = waiting.contains(&c.thread_id);
        c.unread &= !shown.contains(&c.thread_id);
    }
    chats
}

/// A row of the list: the topic, and its chat when it has one.
#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    topic: Topic,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat: Option<TopicChat>,
}

/// `GET /api/topics`: topics, newest activity first, each with its chat. `only_chats`
/// (`?has_chat=1`) leaves out the ones without. `chats: true` tells a client that every row says
/// whether it has a chat, so it need not ask a second time.
pub(crate) async fn list(
    state: &Arc<WsState>,
    filter: Option<TopicState>,
    q: Option<String>,
    limit: i64,
    only_chats: bool,
) -> Response {
    let read = state
        .db_blocking(move |c| {
            let mut chats = listing::chats(c)?;
            let cut = if only_chats { i64::MAX } else { limit };
            let mut topics = store::list(c, filter, q.as_deref(), cut)?;
            if only_chats {
                topics.retain(|t| chats.contains_key(&t.id));
                topics.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            }
            let topics = listing::to_wire(c, &topics)?;
            let (ids, chats): (Vec<String>, Vec<TopicChat>) = topics
                .iter()
                .filter_map(|t| chats.remove_entry(&t.topic.id))
                .unzip();
            Ok((topics, ids, chats))
        })
        .await;
    let (topics, ids, chats) = match read {
        Ok(r) => r,
        Err(e) => return ApiError::from(e).into_response(),
    };
    let mut chats: HashMap<String, TopicChat> =
        ids.into_iter().zip(live(state, chats).await).collect();
    let rows: Vec<Row> = topics
        .into_iter()
        .map(|topic| Row {
            chat: chats.remove(&topic.topic.id),
            topic,
        })
        .collect();
    Json(json!({ "topics": rows, "chats": true })).into_response()
}

#[cfg(test)]
#[path = "topic_chat_api_tests.rs"]
mod tests;
