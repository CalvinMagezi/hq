//! Chat thread opening, history assembly, reply quoting, fold config, and title derivation.

use crate::WsState;
use crate::chat_uploads::ChatAttachment;
use hq_core::frames::{ThreadTitle, TurnStart};

use super::request::ChatRequest;
use super::steer;

/// What a turn is sent from its thread's past, and the taint that past puts in the model's view.
pub(crate) type ThreadHistory = hq_agent::fold::History;

/// Creates the thread when needed, saves the user message (with its
/// attachment marker), acks the turn with that saved message, and names a new
/// chat. Returns the thread id and the history the model sees.
pub(super) fn open_thread(
    state: &WsState,
    req: &ChatRequest,
    claimed: Option<&str>,
) -> (
    Option<String>,
    ThreadHistory,
    Option<String>,
    Option<String>,
) {
    let (message, files) = (req.text.as_str(), req.files.as_slice());
    let db = &state.db;
    // A message that names no chat goes to the one main chat, as every surface does. It used to
    // open a chat of its own, which nothing lists any more, so it would have sat out of view.
    let tid = req.thread_id.clone().or_else(|| {
        db.with_conn(|conn| hq_db::chat::main_thread(conn).map(|t| t.thread_id))
            .ok()
    });
    let history = tid
        .as_deref()
        .map(|t| thread_history_before(db, t, &fold_config(state), req.off_record))
        .unwrap_or_default();

    let Some(t) = tid.as_deref() else {
        // No chat to put it in: give the id back, so the outbox's next send is not taken for a repeat.
        if let Some(id) = claimed {
            let _ = db
                .with_conn(|c| hq_db::client_ids::release(c, hq_db::client_ids::KIND_MESSAGE, id));
        }
        state.broadcast(
            &TurnStart {
                thread_id: tid.clone(),
                ..Default::default()
            }
            .wire(),
        );
        return (tid, history, None, None);
    };
    let user_clean = hq_agent::threads::strip_hq_context(message);
    let metas: Vec<ChatAttachment> = files.iter().map(|f| f.meta.clone()).collect();
    let (saved, topic) = steer::save_user_message(state, req, claimed);
    // Ack before the first token. Carrying the saved message lets every other
    // tab show the question, and the sender swap its local copy for this one;
    // `replace_from` tells the other tabs which messages an edit replaced.
    let started = TurnStart {
        thread_id: Some(t.into()),
        user_message: serde_json::json!(saved),
        recorded_via: Some(req.via.into()),
        client_id: req.client_id.clone(),
        replace_from: req.replace_from.clone(),
        source: req.source.map(str::to_string),
        topic: topic.clone(),
        topic_chat: super::topic_chat::of(&state.db, Some(t)),
    };
    state.broadcast(&started.wire());
    // Name a new chat after its opening message so parallel chats are tellable apart. The main
    // thread and a topic's chat keep their names: neither is about its first message.
    let is_owner_thread = db
        .with_conn(|conn| hq_db::chat::is_owner_thread(conn, t))
        .unwrap_or(false);
    let mut title = thread_title(&user_clean);
    if title.is_empty() {
        title = metas
            .first()
            .map(|a| thread_title(&a.name))
            .unwrap_or_default();
    }
    // An off-the-record opening message does not name the chat: the title would outlive the stretch.
    if history.messages.is_empty()
        && !is_owner_thread
        && !req.off_record
        && !title.is_empty()
        && db
            .with_conn(|conn| hq_db::chat::set_thread_title(conn, t, &title))
            .is_ok()
    {
        state.broadcast(
            &ThreadTitle {
                thread_id: Some(t.into()),
                title,
            }
            .wire(),
        );
    }
    (tid, history, topic, saved.map(|m| m.message_id))
}

/// A thread's history as the model sees it, and its taint: its fold blocks (`hq_agent::fold`), then the
/// messages after the newest block. With folding off, the newest messages only. The relays build
/// theirs with the same function (`hq_agent::fold::history_from`), so the two cannot drift.
pub(super) fn thread_history(
    db: &hq_db::Database,
    thread_id: &str,
    fold: &hq_core::config::ContextFoldConfig,
) -> ThreadHistory {
    let view = hq_agent::fold::load_view(db, thread_id, fold);
    hq_agent::fold::history_from(db, thread_id, view)
}

/// [`thread_history`] for the owner's message about to be saved, sent on or off the record: an
/// ordinary message ends any off-the-record stretch before it.
pub(super) fn thread_history_before(
    db: &hq_db::Database,
    thread_id: &str,
    fold: &hq_core::config::ContextFoldConfig,
    off_record: bool,
) -> ThreadHistory {
    let view = hq_agent::fold::load_view_before(db, thread_id, fold, off_record);
    hq_agent::fold::history_from(db, thread_id, view)
}

/// The turn's text for the model, with the message it answers quoted. The quote is dropped when
/// that message is off the record and this one is not: an ordinary message cannot pull an ended
/// stretch back into view.
pub(super) fn with_quote(state: &WsState, thread_id: Option<&str>, req: &ChatRequest) -> String {
    let (Some(t), Some(id)) = (thread_id, req.reply_to.as_deref()) else {
        return req.text.clone();
    };
    let quoted = state
        .db
        .with_conn(|c| hq_db::chat::get_stored(c, t, id))
        .ok()
        .flatten();
    match quoted {
        Some(q) if !q.marks.off_record || req.off_record => {
            hq_agent::fold::quote_prefix(&q.message.content, &req.text)
        }
        _ => req.text.clone(),
    }
}

/// The fold settings for a turn, read fresh so an edit applies without a restart.
pub(crate) fn fold_config(state: &WsState) -> hq_core::config::ContextFoldConfig {
    hq_core::config::HqConfig::load_cached()
        .ok()
        .map(|c| c.context_fold)
        .or_else(|| state.hq_config.as_ref().map(|c| c.context_fold.clone()))
        .unwrap_or_default()
}

const THREAD_TITLE_CHARS: usize = 60;

/// First line of a message, cut to a sidebar-sized title on a char boundary.
pub(crate) fn thread_title(message: &str) -> String {
    let line = message
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    match line.char_indices().nth(THREAD_TITLE_CHARS) {
        Some((cut, _)) => format!("{}...", line[..cut].trim_end()),
        None => line.to_string(),
    }
}
