//! Steering: a message the owner sends while a reply is running reaches the running turn at its
//! next step instead of waiting for the reply to end.
//!
//! The session already takes a steer (`AgentSession::steer`, the relays use it): between two
//! model calls it is injected as the newest user message, and a model call still streaming is cut
//! short, its text so far kept, so the next call sees the correction. Nothing already done is
//! undone and no tool is stopped; Stop stays the separate control.
//!
//! The web path adds the bookkeeping a chat needs:
//!
//! - A steer is accepted in memory (`steer_accepted`, so every device shows "HQ has this") and
//!   saved to the chat only when the session takes it (`steer_applied`). The saved order is then
//!   the order the model saw: question, correction, reply.
//! - A steer the session never took, because the reply ended first, starts an ordinary reply of
//!   its own right after, so it is answered and never dropped. Stop keeps it in the chat
//!   unanswered, the way a message sent after a stopped reply would sit.
//! - A reply the owner did not type (a helper's wake, a routine, a passed-on prompt) has fewer
//!   tools than theirs, so their words are never put into it: they wait, and get a reply of their
//!   own as soon as it ends. Steering them in would have HQ answer "this turn cannot do that".
//! - Only plain words steer. A message with files, an edit, an off-the-record message or one
//!   with screen text or something shared from another app waits for the reply to end, as before:
//!   a running turn has no way to start again as one that holds outside text.

use super::request::ChatRequest;
use super::{ChatTurnSlot, SharedRecord};
use crate::WsState;
use hq_agent::native_hq::SteerInbox;
use hq_core::frames::{SteerAccepted, SteerApplied};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

/// One accepted message, waiting for the session to take it.
struct Pending {
    req: ChatRequest,
    /// The client id this send claimed, recorded against the saved message once there is one.
    claimed: Option<String>,
    /// What the model reads: the words, with the message they answer quoted.
    text: String,
}

#[derive(Default)]
struct Inner {
    /// Set when the turn can be steered: the server it saves into.
    state: Option<Weak<WsState>>,
    /// The session's inbox, once the session exists.
    inbox: Option<SteerInbox>,
    /// Words accepted before the session had an inbox; they go in when it appears.
    early: Option<String>,
    pending: Vec<Pending>,
    /// Accepted while a reply HQ started was running: never handed to it.
    held: Vec<Pending>,
}

/// Where a running reply takes steers from. Lives in the reply's record, so every slot has one.
#[derive(Default)]
pub(super) struct SteerPort {
    inner: Mutex<Inner>,
}

impl SteerPort {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_bound(&self) -> bool {
        self.lock().state.is_some()
    }

    /// The session exists: hand it what came early, and every later steer goes straight in.
    fn set_inbox(&self, inbox: SteerInbox) {
        let mut inner = self.lock();
        if let Some(text) = inner.early.take() {
            queue(&inbox, text);
        }
        inner.inbox = Some(inbox);
    }

    /// Takes in a message and tells the tabs, under one lock: the session cannot take it, and so
    /// `steer_applied` cannot be sent, before `steer_accepted` is out.
    fn offer(&self, p: Pending, announce: impl FnOnce()) {
        let mut inner = self.lock();
        match &inner.inbox {
            Some(inbox) => queue(inbox, p.text.clone()),
            None => {
                inner.early = Some(match inner.early.take() {
                    Some(prev) => format!("{prev}\n\n{}", p.text),
                    None => p.text.clone(),
                })
            }
        }
        inner.pending.push(p);
        announce();
    }

    /// Takes in a message the running reply must not read: it is sent again when that reply ends.
    fn hold(&self, p: Pending, announce: impl FnOnce()) {
        let mut inner = self.lock();
        inner.held.push(p);
        announce();
    }

    /// The session took `text` (every waiting message, joined). Returns the messages it covered:
    /// the front of the waiting ones whose join is exactly that text, else all of them.
    fn take_applied(&self, text: &str) -> (Option<Arc<WsState>>, Vec<Pending>) {
        let mut inner = self.lock();
        let mut joined = String::new();
        let mut covered = inner.pending.len();
        for (i, p) in inner.pending.iter().enumerate() {
            if i > 0 {
                joined.push_str("\n\n");
            }
            joined.push_str(&p.text);
            if joined == text {
                covered = i + 1;
                break;
            }
        }
        let done = inner.pending.drain(..covered).collect();
        (inner.state.as_ref().and_then(Weak::upgrade), done)
    }

    /// Whatever the session never took.
    fn take_all(&self) -> (Option<Arc<WsState>>, Vec<Pending>) {
        let mut inner = self.lock();
        inner.early = None;
        let mut left = std::mem::take(&mut inner.pending);
        left.append(&mut inner.held);
        (inner.state.as_ref().and_then(Weak::upgrade), left)
    }
}

fn queue(inbox: &SteerInbox, text: String) {
    let mut slot = inbox.lock().unwrap_or_else(|e| e.into_inner());
    *slot = Some(match slot.take() {
        Some(prev) => format!("{prev}\n\n{text}"),
        None => text,
    });
}

fn port_of(record: &SharedRecord) -> Arc<SteerPort> {
    record
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .steer_port()
}

/// Marks a reply as one a message may steer. Replies HQ answers for an MCP client never are.
pub(super) fn bind(record: &SharedRecord, state: &Arc<WsState>) {
    port_of(record).lock().state = Some(Arc::downgrade(state));
}

/// The server the reply in `record` runs on, while it is up.
pub(super) fn state_of(record: &SharedRecord) -> Option<Arc<WsState>> {
    port_of(record)
        .lock()
        .state
        .as_ref()
        .and_then(Weak::upgrade)
}

/// Hands a steer directly to a running turn's existing session inbox (used by a chat steer).
pub(super) fn inject(record: &SharedRecord, text: String) {
    let port = port_of(record);
    let mut inner = port.lock();
    match &inner.inbox {
        Some(inbox) => queue(inbox, text),
        None => {
            inner.early = Some(match inner.early.take() {
                Some(prev) => format!("{prev}\n\n{text}"),
                None => text,
            });
        }
    }
}

/// Whether a message is waiting for the session to take it. Send now acts only on one that is.
pub(super) fn has_waiting(record: &SharedRecord) -> bool {
    waiting_count(record) > 0
}

pub(super) fn waiting_count(record: &SharedRecord) -> usize {
    let port = port_of(record);
    let inner = port.lock();
    inner.pending.len() + inner.held.len()
}

/// The messages waiting for the session to take them, as they would be saved.
pub(super) fn waiting(record: &SharedRecord) -> Vec<super::journal::Waiting> {
    let port = port_of(record);
    let inner = port.lock();
    inner
        .pending
        .iter()
        .chain(&inner.held)
        .map(|p| super::journal::Waiting {
            text: super::request::stored_text(&p.req),
            meta: super::request::user_meta(&p.req),
            via: p.req.via.to_string(),
            reply_to: p.req.reply_to.clone(),
            claimed: p.claimed.clone(),
        })
        .collect()
}

/// Whether the reply is one HQ started, which runs with less than the owner's tools.
fn started_by_hq(record: &SharedRecord) -> bool {
    let record = record.lock().unwrap_or_else(|e| e.into_inner());
    record.is_driver_turn() || record.is_dispatched()
}

/// What the session calls with its inbox, the moment it has one.
pub(super) fn inbox_hook(record: &SharedRecord) -> Box<dyn FnOnce(SteerInbox) + Send> {
    let port = port_of(record);
    Box::new(move |inbox| port.set_inbox(inbox))
}

/// A message sent into a chat with a reply running. `Ok` when the reply took it in (or already
/// had it); the request comes back when it cannot steer, and the caller refuses it as busy.
pub(super) fn try_steer(
    state: &Arc<WsState>,
    slot: &ChatTurnSlot,
    req: ChatRequest,
) -> Result<(), Box<ChatRequest>> {
    let port = port_of(&slot.record);
    let plain = req.files.is_empty()
        && req.replace_from.is_none()
        && !req.off_record
        && req.screen.is_none()
        && req.shared.is_none();
    let Some(thread_id) = req.thread_id.clone() else {
        return Err(Box::new(req));
    };
    if slot.ask_id.is_some() || !plain || !port.is_bound() {
        return Err(Box::new(req));
    }
    // A repeat of a message HQ already holds is answered by the claim itself.
    let Some(claimed) = super::claim_message(state, &req) else {
        return Ok(());
    };
    let text = super::with_quote(state, Some(&thread_id), &req);
    // Saved with what it was added to, so it is not read as a new ask.
    let mut req = req;
    if req.adds_to.is_none() {
        let record = slot.record.lock().unwrap_or_else(|e| e.into_inner());
        req.adds_to = record.user_message().map(str::to_string);
    }
    let frame = SteerAccepted {
        thread_id: Some(thread_id.clone()),
        client_id: req.client_id.clone(),
        content: super::request::stored_text(&req),
        recorded_via: Some(req.via.into()),
    }
    .wire();
    let pending = Pending { req, claimed, text };
    let announce = || state.broadcast(&frame);
    if started_by_hq(&slot.record) {
        port.hold(pending, announce);
    } else {
        port.offer(pending, announce);
    }
    Ok(())
}

/// The session took a steer: save each message it covered and tell the tabs.
pub(super) fn applied(record: &SharedRecord, text: &str) {
    let (state, done) = port_of(record).take_applied(text);
    if let Some(state) = state {
        for p in done {
            save_and_announce(&state, p);
        }
    }
}

/// Stop: what the reply never took stays in the chat, unanswered.
pub(super) fn keep_unapplied(record: &SharedRecord) {
    let (state, left) = port_of(record).take_all();
    if let Some(state) = state {
        for p in left {
            save_and_announce(&state, p);
        }
    }
}

/// The reply ended before it took them: each is sent again as an ordinary message, so a reply
/// answers it. The first starts that reply; the next ones steer it.
pub(super) fn requeue_unapplied(record: &SharedRecord) {
    let (state, left) = port_of(record).take_all();
    let Some(state) = state.filter(|_| !left.is_empty()) else {
        return;
    };
    tokio::spawn(async move {
        for p in left {
            if let Some(id) = p.claimed.as_deref() {
                let _ = state.db.with_conn(|c| {
                    hq_db::client_ids::release(c, hq_db::client_ids::KIND_MESSAGE, id)
                });
            }
            super::handle_chat(&state, p.req).await;
        }
    });
}

fn save_and_announce(state: &Arc<WsState>, p: Pending) {
    let Pending { req, claimed, .. } = p;
    let (saved, topic) = save_user_message(state, &req, claimed.as_deref(), None);
    state.broadcast(
        &SteerApplied {
            thread_id: req.thread_id.clone(),
            user_message: serde_json::json!(saved),
            recorded_via: Some(req.via.into()),
            client_id: req.client_id.clone(),
            source: req.source.map(str::to_string),
            topic,
        }
        .wire(),
    );
}

/// Saves the owner's message into its chat: the text with its attachment marker, where it came
/// from, the client id it was sent under, and its topic. `None` for the message when the save
/// failed, in which case the client id is given back so a resend is not taken for a repeat.
///
/// The message comes back with its marks, since each app swaps its own copy for the announced one:
/// without them the quote on a reply, and the off-the-record label, vanish from screen on send.
pub(super) fn save_user_message(
    state: &WsState,
    req: &ChatRequest,
    claimed: Option<&str>,
    stream: Option<&serde_json::Value>,
) -> (Option<hq_db::chat::StoredMessage>, Option<String>) {
    let Some(thread_id) = req.thread_id.as_deref() else {
        return (None, None);
    };
    let mut meta = super::request::user_meta(req);
    // The card a message that started a work stream shows (`super::stream`).
    if let Some(mark) = stream {
        let meta = meta.get_or_insert_with(|| serde_json::json!({}));
        meta[hq_db::streams::META_KEY] = mark.clone();
    }
    let saved = state
        .db
        .with_conn(|conn| {
            let added = hq_db::chat::add_message_marked(
                conn,
                thread_id,
                "user",
                &super::request::stored_text(req),
                meta.as_ref(),
                Some(req.via),
                &hq_db::chat::Marks {
                    reply_to: req.reply_to.clone(),
                    off_record: req.off_record,
                    starred_at: None,
                },
            )?;
            hq_db::chat::get_stored(conn, thread_id, &added.message_id)
        })
        .ok()
        .flatten();
    if let Some(id) = claimed {
        use hq_db::client_ids::{KIND_MESSAGE, record, release};
        let noted = state.db.with_conn(|conn| match &saved {
            Some(m) => record(conn, KIND_MESSAGE, id, &m.message.message_id),
            // Not saved: give the id back so the outbox's next send is not taken for a repeat.
            None => release(conn, KIND_MESSAGE, id),
        });
        if let Err(e) = noted {
            tracing::warn!("chat: could not note the client id: {e:#}");
        }
    }
    let topic = saved.as_ref().and_then(|m| {
        let id = &m.message.message_id;
        crate::topic_send::file_sent(state, id, &req.topic, req.reply_to.as_deref())
    });
    if let Some(m) = saved.as_ref() {
        let id = &m.message.message_id;
        crate::topic_send::route_sent(state, thread_id, id, &req.text, topic.as_deref());
    }
    (saved, topic)
}

#[cfg(test)]
mod tests;
