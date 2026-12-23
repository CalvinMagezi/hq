//! Sending from inside a topic, and the guard on edits (`docs/TOPICS_CONTRACT.md` section 7).
//!
//! A topic changes where a message is filed, not what HQ sees: the chat is still the one main
//! chat. Everything here does nothing while topics are off, so the flat chat is exactly as before.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use hq_db::topics::filing::{self, EditGuard, Impact, Source};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;

use crate::WsState;
use crate::error::ApiError;
use crate::topics_api::enabled;

/// Refused: the edit starts inside a topic or at a message that belongs to one.
pub(crate) const BLOCKED_REASON: &str = "edit_blocked_by_topics";
/// Refused until confirmed: later messages belong to topics.
pub(crate) const DROPS_REASON: &str = "edit_drops_topic_messages";

/// The two fields a `chat` frame may carry for topics.
#[derive(Debug, Clone, Default)]
pub(crate) struct TopicSend {
    /// A topic id or tag the message was sent from inside.
    pub topic: Option<String>,
    /// The owner agreed to an edit that drops messages filed in topics.
    pub confirm_drop: bool,
}

impl TopicSend {
    pub(crate) fn new(topic: Option<String>, confirm_drop: bool) -> Self {
        Self {
            topic: topic.filter(|t| !t.trim().is_empty()),
            confirm_drop,
        }
    }
}

/// Why an edit was refused.
pub(crate) enum Refusal {
    Blocked,
    Drops(Impact),
}

/// Whether an edit from `from` may go ahead. `None` when it may, and always while topics are off.
pub(crate) fn guard_edit(
    state: &WsState,
    thread_id: &str,
    from: &str,
    send: &TopicSend,
) -> Option<Refusal> {
    if !enabled(state) {
        return None;
    }
    let guard = state.db.with_conn(|c| {
        filing::edit_guard(c, thread_id, from, send.topic.as_deref(), send.confirm_drop)
    });
    match guard {
        Ok(EditGuard::Blocked) => Some(Refusal::Blocked),
        Ok(EditGuard::Confirm(i)) => Some(Refusal::Drops(i)),
        Ok(EditGuard::Allow) => None,
        Err(e) => {
            // A guard that cannot read must not let an edit delete topic messages.
            tracing::warn!("topics: could not check an edit: {e:#}");
            Some(Refusal::Blocked)
        }
    }
}

/// Tells every tab the edit was refused; only the sender has the local copy to restore.
pub(crate) fn refuse(state: &WsState, thread_id: &str, client_id: Option<&str>, r: Refusal) {
    let (reason, affected) = match r {
        Refusal::Blocked => (BLOCKED_REASON, None),
        Refusal::Drops(i) => (
            DROPS_REASON,
            Some(json!({"messages": i.messages, "topics": i.topics})),
        ),
    };
    let frame = hq_core::frames::ChatRejected {
        thread_id: Some(thread_id.into()),
        client_id: client_id.map(str::to_string),
        reason: reason.into(),
        running: false,
        locked: None,
        affected: affected.unwrap_or_default(),
    };
    state.broadcast(&frame.wire());
}

/// Files a message just saved: in the topic it was sent from, or else the topic of the message it
/// answers. Returns that topic's id, which HQ's reply is filed in too.
pub(crate) fn file_sent(
    state: &WsState,
    message_id: &str,
    send: &TopicSend,
    reply_to: Option<&str>,
) -> Option<String> {
    if !enabled(state) {
        return None;
    }
    let filed = state.db.with_conn(|c| {
        if let Some(t) = send.topic.as_deref() {
            return filing::file(c, message_id, t, Source::Composer);
        }
        match reply_to {
            Some(r) => match filing::topic_id_of(c, r)? {
                Some(t) => filing::file(c, message_id, &t, Source::Reply),
                None => Ok(None),
            },
            None => Ok(None),
        }
    });
    filed
        .inspect_err(|e| tracing::warn!("topics: could not file a message: {e:#}"))
        .ok()
        .flatten()
}

/// Works out which topic a message just saved is about, off the turn's path (`topics.route`). The
/// guess is written to the route log and nothing waits for it, so a slow disk or a cold embedding
/// model can never slow a reply. `topic` is the topic the message was filed in, if any.
pub(crate) fn route_sent(
    state: &WsState,
    thread_id: &str,
    message_id: &str,
    text: &str,
    topic: Option<&str>,
) {
    let mode = state
        .hq_config
        .as_ref()
        .map(|c| c.topics.route)
        .unwrap_or_default();
    // In `card` mode the turn routes the message itself, since it needs the answer before it starts.
    if mode != hq_core::config::TopicRoute::Shadow || !enabled(state) {
        return;
    }
    let db = state.db.clone();
    let (thread_id, message_id, text, topic) = (
        thread_id.to_string(),
        message_id.to_string(),
        text.to_string(),
        topic.map(str::to_string),
    );
    tokio::spawn(async move {
        hq_agent::fold::topic_route::route_message(
            &db,
            mode,
            &thread_id,
            &message_id,
            &text,
            topic.as_deref(),
        )
        .await;
    });
}

/// Which of the note paths a turn named may be noted as seen with its topic: a markdown note that
/// exists in the vault and is not in a private, instruction or trash folder (the one list,
/// `hq_vault::rel_path::system_folders`). A path that cannot be read as a vault path is refused.
pub(crate) fn vault_notes_for_edges(vault: &std::path::Path, raw: &[String]) -> Vec<String> {
    let folders = hq_vault::rel_path::system_folders();
    let mut out: Vec<String> = Vec::new();
    for p in raw {
        let Ok(rel) = hq_vault::rel_path::RelPath::parse(p) else {
            continue;
        };
        if rel.top_in(&folders).is_some() {
            continue;
        }
        let normal = rel.normalized();
        // One turn counts a note once, however it spelled the path.
        if normal.ends_with(".md") && vault.join(&normal).is_file() && !out.contains(&normal) {
            out.push(normal);
        }
    }
    out
}

/// Notes what a finished turn used while its topic was `topic`. Observation only: nothing here
/// files anything or says the notes belong to the topic.
pub(crate) fn note_seen(db: &hq_db::Database, topic: &str, notes: &[String]) {
    if notes.is_empty() {
        return;
    }
    let now = chrono::Utc::now();
    let wrote = db.with_conn(|c| {
        for path in notes {
            hq_db::topics::edges::note_seen(c, topic, path, now)?;
        }
        Ok(())
    });
    if let Err(e) = wrote {
        tracing::debug!("topics: could not note the notes a turn used: {e:#}");
    }
}

/// Files HQ's reply in the topic its question was filed in.
pub(crate) fn file_reply(db: &hq_db::Database, message_id: &str, topic: Option<&str>) {
    let Some(topic) = topic else { return };
    if let Err(e) = db.with_conn(|c| filing::file(c, message_id, topic, Source::Turn)) {
        tracing::warn!("topics: could not file a reply: {e:#}");
    }
}

/// Puts the topics a reply read into its meta as `from_topics` (the chips), as the owner sees them.
/// Nothing is added for a topic that is gone or removed.
pub(crate) fn add_from_topics(
    db: &hq_db::Database,
    meta: &mut Option<serde_json::Value>,
    topic_ids: &[String],
) {
    if topic_ids.is_empty() {
        return;
    }
    let refs = db
        .with_conn(|c| hq_db::topics::read::from_topics(c, topic_ids))
        .unwrap_or_default();
    if refs.is_empty() {
        return;
    }
    let meta = meta.get_or_insert_with(|| serde_json::Value::Object(Default::default()));
    meta["from_topics"] = serde_json::to_value(refs).unwrap_or_default();
}

/// Records that a saved reply drew on these topics, so a later release can show related topics.
pub(crate) fn link_from_topics(
    db: &hq_db::Database,
    reply: &hq_db::chat::ChatMessage,
    topic_ids: &[String],
) {
    if topic_ids.is_empty() {
        return;
    }
    if let Err(e) = db
        .with_conn(|c| hq_db::topics::read::link(c, &reply.message_id, &reply.thread_id, topic_ids))
    {
        tracing::warn!("topics: could not link a reply: {e:#}");
    }
}

/// The `topics:sync` frame to send once `topic_manage` changed something (its result carries the
/// event), so every device refetches the cards and headers. `None` for any other tool, a refusal,
/// or an offer (which is a chat message, not a topic change).
pub(crate) fn sync_after_tool(
    db: &hq_db::Database,
    thread_id: &str,
    tool: &str,
    result: &str,
) -> Option<String> {
    if tool != hq_tools::topic_manage::TOOL {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(result).ok()?;
    v.get("event")?.as_i64()?;
    let topics: Vec<String> = db
        .with_conn(|c| {
            let tag = v.get("topic").and_then(|t| t.as_str()).unwrap_or_default();
            Ok(hq_db::topics::store::resolve(c, tag)?
                .map(|t| t.id)
                .into_iter()
                .collect())
        })
        .unwrap_or_default();
    let rev = db.with_conn(hq_db::topics::store::rev).ok()?;
    serde_json::to_string(&crate::topics_api::sync_frame(thread_id, rev, topics)).ok()
}

#[derive(Deserialize)]
pub(crate) struct ImpactQuery {
    from: String,
}

#[derive(Serialize)]
struct ImpactBody {
    messages: i64,
    topics: Vec<hq_db::topics::wire::TopicRef>,
}

/// `GET /api/threads/{id}/edit-impact?from=<message_id>`: what an edit from this message would
/// drop, so the app can warn before the owner sends.
pub(crate) async fn impact_handler(
    State(state): State<Arc<WsState>>,
    Path(thread_id): Path<String>,
    Query(q): Query<ImpactQuery>,
) -> Response {
    if !enabled(&state) {
        return ApiError::Conflict("topics_off".into()).into_response();
    }
    let found = state
        .db_blocking(move |c| {
            if !hq_db::chat::is_main_thread(c, &thread_id)? {
                return Ok(Impact::default());
            }
            filing::impact(c, &thread_id, &q.from)
        })
        .await;
    match found {
        Ok(i) => Json(ImpactBody {
            messages: i.messages,
            topics: i.topics,
        })
        .into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

#[cfg(test)]
#[path = "topic_send_tests.rs"]
mod tests;
