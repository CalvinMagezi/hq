//! `/api/topics/{id}/chat` and the topic-chat state on the topic routes
//! (`docs/TOPICS_CONTRACT.md` section 11). A topic's chat is an ordinary chat thread: the app
//! sends the usual `chat` frame with its `thread_id`, and its turns run beside the main chat's.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use hq_db::topics::wire::{TopicChat, TopicState};
use hq_db::topics::{chat, store};
use serde_json::{Value, json};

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
    let (thread_id, last_reply_at) = state
        .db_blocking(move |c| match chat::thread_of(c, &id)? {
            Some(thread) => {
                let last = chat::last_reply_at(c, &thread)?;
                Ok(Some((thread, last)))
            }
            None => Ok(None),
        })
        .await
        .inspect_err(|e| tracing::warn!("topic chat: could not be read: {e:#}"))
        .ok()
        .flatten()?;
    Some(TopicChat {
        running: state
            .active_chat_turns
            .read()
            .await
            .contains_key(&thread_id),
        needs_owner: crate::ws::waiting_for_owner(&state.db, &thread_id),
        thread_id,
        last_reply_at,
    })
}

/// `GET /api/topics?has_chat=1`: the topics with a chat, newest activity first.
pub(crate) async fn list(
    state: &Arc<WsState>,
    filter: Option<TopicState>,
    q: Option<String>,
    limit: i64,
) -> Response {
    let listed = state
        .db_blocking(move |c| {
            let mut out = Vec::new();
            for t in store::list(c, filter, q.as_deref(), i64::MAX)? {
                if out.len() as i64 >= limit {
                    break;
                }
                if chat::thread_of(c, &t.id)?.is_some() {
                    out.push((t.id.clone(), store::to_wire(c, &t)?));
                }
            }
            Ok(out)
        })
        .await;
    let listed = match listed {
        Ok(l) => l,
        Err(e) => return ApiError::from(e).into_response(),
    };
    let mut topics = Vec::with_capacity(listed.len());
    for (id, topic) in listed {
        let Ok(mut row) = serde_json::to_value(topic) else {
            continue;
        };
        row["chat"] = chat_of(state, &id)
            .await
            .and_then(|c| serde_json::to_value(c).ok())
            .unwrap_or(Value::Null);
        topics.push(row);
    }
    Json(json!({ "topics": topics })).into_response()
}

#[cfg(test)]
#[path = "topic_chat_api_tests.rs"]
mod tests;
