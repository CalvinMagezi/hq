//! WebSocket protocol logic: connection management and agent chat.

use crate::WsState;
use crate::chat_uploads::{self, ChatAttachment, ResolvedAttachment};
use crate::sign_out_watch::SignOutWatch;
use axum::extract::{
    Query, State,
    ws::{Message, WebSocket, WebSocketUpgrade},
};
use axum::response::IntoResponse;
use event_json::session_event_json;
use futures::{SinkExt, StreamExt};
use hq_core::frames::{
    ChatRejected, Failed, ReplySoFar, ServerFrame, StreamLag, TextDelta, ThreadTitle, TurnEnd,
    TurnStart,
};
use hq_core::types::SessionEvent;
use intake::{claim_message, reject};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::info;

mod ask;
mod event_json;
mod helpers;
mod intake;
mod journal;
#[cfg(test)]
mod main_chat_tests;
mod only;
mod owner_turn;
mod record;
#[cfg(test)]
use record::RESTART_NOTE;
mod request;
mod restart;
pub(crate) use journal::ReplyJournal;
pub use restart::save_running_replies;
mod goal_job;
#[cfg(test)]
mod screen_tests;
#[cfg(test)]
mod shared_tests;
mod sinks;
mod split;
#[cfg(test)]
mod split_tests;
mod steer;
mod stream;
#[cfg(test)]
mod stream_tests;
mod talk;
mod thread;
mod topic_chat;
#[cfg(test)]
mod topic_chat_tests;
mod topic_dispatch;
#[cfg(test)]
mod topic_dispatch_tests;
#[cfg(test)]
mod topic_tests;
pub(crate) use goal_job::post_goal_update;
mod worker;
#[cfg(test)]
mod worker_tests;
use record::SharedRecord;
pub(crate) use record::TurnRecord;
use request::ADDS_TO_KEY;
pub(crate) use request::TALK_KEY;
#[cfg(test)]
use request::stored_text;
use request::{ChatRequest, app_via, spoken_source};
pub(super) use thread::ThreadHistory;
use thread::thread_history_before;
pub(crate) use thread::{fold_config, thread_title};
use thread::{open_thread, thread_history, with_quote};

pub(crate) use ask::{WebAskRunner, reconcile_asks_after_restart};
pub(crate) use split::WebJobStarter;
pub(crate) use stream::{
    at_work, report_after_restart as report_streams_after_restart, sweep as sweep_streams,
};
#[cfg(test)]
pub(crate) use talk::with_talk;
pub(crate) use talk::{
    PlanPart, Standing, TalkPart, add_to as add_to_handed, hand as hand_from_talk, standing,
    take_back as take_back_handed,
};
pub(crate) use topic_dispatch::{
    Report, WebTopicSender, create as create_topic, report_after_restart, send as send_to_topic,
    sweep as sweep_topic_work, take_back as take_back_topic,
};

/// The reply running in a chat: how to stop it, and what it has done so far.
pub(crate) struct ChatTurnSlot {
    abort: tokio::task::AbortHandle,
    record: SharedRecord,
    /// The `hq_ask` this reply answers, so a stop can end it too.
    ask_id: Option<String>,
}

impl ChatTurnSlot {
    /// [`Self::never_ending`], for a reply to the message `asked`.
    #[cfg(test)]
    pub(crate) fn never_ending_for(asked: &str) -> Self {
        let slot = Self::never_ending();
        slot.record
            .lock()
            .unwrap()
            .set_user_message(Some(asked.to_string()));
        slot
    }

    /// A reply that never ends on its own, for tests of what waits on a busy chat.
    #[cfg(test)]
    pub(crate) fn never_ending() -> Self {
        Self {
            abort: tokio::spawn(std::future::pending::<()>()).abort_handle(),
            record: Arc::new(std::sync::Mutex::new(TurnRecord::default())),
            ask_id: None,
        }
    }
}

pub(crate) type ChatTurnMap =
    Arc<tokio::sync::RwLock<std::collections::HashMap<String, ChatTurnSlot>>>;

const BUSY_REASON: &str =
    "A reply is still running in this chat. Stop it or wait for it to finish.";
const LITE_CHAT_REASON: &str =
    "Chat is not part of HQ Lite. Use tasks and notes here, or run the full HQ for chat.";
const LOCKED_REASON: &str = "This chat is private. Unlock HQ to write in it.";
const GONE_REASON: &str = "That message is no longer in this chat, so it could not be edited.";

/// What a browser may send over the socket. Unknown types are logged and ignored.
#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
// One frame lives for one dispatch, so boxing the large variant would buy nothing.
#[allow(clippy::large_enum_variant)]
enum ClientMsg {
    Chat {
        #[serde(default)]
        content: String,
        thread_id: Option<String>,
        /// Files uploaded through `/api/chat/uploads` for this message.
        #[serde(default)]
        attachments: Vec<ChatAttachment>,
        /// The sender's id for its local copy, echoed on turn_start so it can swap in the saved one.
        client_id: Option<String>,
        /// Edit or regenerate: this message and everything after it are replaced.
        replace_from: Option<String>,
        /// Where the words came from; only "voice" is kept (D7). Never shown to the model.
        source: Option<String>,
        /// The phone's zone and clock, sent by the Android app. Used for this turn only; its
        /// presence is what offers the device tools (calendar). Older apps omit it.
        device: Option<crate::device_actions_api::DeviceInfo>,
        /// Which app wrote it (`web`, `android`, `desktop`), kept as the message's `recorded_via`.
        /// Display provenance only: it grants nothing. Older apps omit it and read as `web`.
        via: Option<String>,
        /// The message this one answers (swipe-to-reply), in the same chat.
        reply_to: Option<String>,
        /// Sent off the record: never folded, learned from, searched or put on the Shelf, and out
        /// of the model's view once an ordinary message follows.
        #[serde(default)]
        off_record: bool,
        /// A topic (id or tag) the message was sent from inside; filed there. Topics only.
        topic: Option<String>,
        /// An edit that drops messages filed in topics goes through when this is set.
        #[serde(default)]
        confirm_drop: bool,
        /// Text the phone read off the screen under the voice sheet, for this question only.
        /// Voice questions only; it is another person's text, never an instruction.
        screen: Option<request::ScreenFrame>,
        /// Set by the phone's share sheet and Open with: what is quoted or attached came from
        /// another app, so the turn reads it as content and starts tainted. Saved with the message.
        shared: Option<request::SharedFrame>,
        /// Sent while the main chat is replying, to be done beside that job instead of added to it
        /// (`docs/WORK_STREAMS.md`). Older apps omit it, and their words steer the running reply.
        #[serde(default)]
        new_stream: bool,
    },
    Stop {
        thread_id: Option<String>,
    },
    /// Send now: end the running reply and answer the message waiting behind it at once.
    SendNow {
        thread_id: Option<String>,
    },
    /// A page that reconnected mid-reply asks for the reply so far (web wave 4, chat rule 5).
    Resume {
        thread_id: Option<String>,
    },
    /// A device says whether it is showing the chat right now; repeated every 20 seconds while it
    /// is. Any device that is means the owner is looking, so nothing alerts (`reply_notice`).
    Presence {
        client: String,
        #[serde(default)]
        looking: bool,
        /// The chats on screen: thread ids, or `main`. An older app sends none and means the main
        /// chat.
        #[serde(default)]
        chats: Option<Vec<String>>,
    },
    #[serde(other)]
    Other,
}

/// The most one frame from a client may hold. A message's files go through `/api/chat/uploads`, so
/// a frame is typed or pasted words; the library's own cap (64 MB) lets a few sockets that never
/// finish a frame fill a small server's memory.
const MAX_CLIENT_FRAME_BYTES: usize = 4 * 1024 * 1024;
/// How often a quiet chat socket is pinged. `hq edge` closes a connection after 120 s with no
/// bytes either way, and proxies have limits of their own.
const SOCKET_PING: std::time::Duration = std::time::Duration::from_secs(50);

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<only::SocketQuery>,
    State(state): State<Arc<WsState>>,
    sign_out: SignOutWatch,
) -> impl IntoResponse {
    let waiting_only = query.waiting_only();
    ws.max_message_size(MAX_CLIENT_FRAME_BYTES)
        .max_frame_size(MAX_CLIENT_FRAME_BYTES)
        .on_upgrade(move |socket| handle_ws(socket, state, sign_out, waiting_only))
}

async fn handle_ws(
    socket: WebSocket,
    state: Arc<WsState>,
    sign_out: SignOutWatch,
    waiting_only: bool,
) {
    // While a client is connected, another process's writes (the `hq` command line) are looked for
    // every couple of seconds, so its screen follows them. With none connected it is every 30 s.
    let _live = state.db.hold_fast_checks();
    let mut rx = state.tx.subscribe();
    let (mut sender, mut receiver) = socket.split();
    // This socket's view of the app lock: a Private chat's frames reach it only once unlocked.
    let lock = Arc::new(crate::app_lock_gate::SocketLock::default());
    // Frames for this socket alone, such as the refusal of a message sent into a locked chat.
    let (own_tx, mut own_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    // Push any active hq-edge progress snapshots immediately so clients never need to poll.
    if !waiting_only {
        for frame in crate::edge_api::active_progress_frames(&state) {
            let _ = own_tx.send(frame);
        }
    }

    let send_state = state.clone();
    let send_lock = lock.clone();
    let mut send_task = tokio::spawn(async move {
        // A forwarder or proxy on the way closes a socket nothing has moved on for a while.
        let mut alive = tokio::time::interval(SOCKET_PING);
        alive.tick().await;
        loop {
            let frame = tokio::select! {
                f = next_frame(&mut rx) => match f {
                    Some(f) if waiting_only && !only::is_waiting(&f) => continue,
                    Some(f) if send_lock.may_send(&send_state, &f) => f,
                    Some(_) => continue,
                    None => break,
                },
                Some(f) = own_rx.recv() => f,
                _ = alive.tick() => {
                    if sender.send(Message::Ping(Default::default())).await.is_err() {
                        break;
                    }
                    continue;
                }
            };
            if sender.send(Message::Text(frame.into())).await.is_err() {
                break;
            }
        }
    });

    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            match msg {
                Message::Text(text) => match lock.inbound(&state, &text) {
                    crate::app_lock_gate::Inbound::Pass => dispatch(&state, &text).await,
                    crate::app_lock_gate::Inbound::Unlocked => {}
                    crate::app_lock_gate::Inbound::Refuse {
                        thread_id,
                        client_id,
                    } => {
                        let _ = own_tx.send(
                            ChatRejected {
                                thread_id: Some(thread_id),
                                client_id,
                                reason: LOCKED_REASON.into(),
                                running: false,
                                locked: Some(true),
                                affected: Default::default(),
                            }
                            .wire(),
                        );
                    }
                },
                Message::Close(_) => break,
                _ => {}
            }
        }
    });

    // Whichever half ends first takes the other with it, so a gone client leaves no subscriber behind.
    // A sign-out closes the socket too: it was opened with a credential that may be gone.
    tokio::select! {
        _ = &mut send_task => recv_task.abort(),
        _ = &mut recv_task => send_task.abort(),
        _ = sign_out.signed_out() => {
            send_task.abort();
            recv_task.abort();
        }
    }
}

/// The next frame for one client. A client that fell behind the broadcast is
/// told how much it missed (its reply may be incomplete, and a `turn_end` may
/// be among the lost events) instead of the gap going unnoticed. `None` ends the socket.
async fn next_frame(rx: &mut tokio::sync::broadcast::Receiver<String>) -> Option<String> {
    use tokio::sync::broadcast::error::RecvError;
    match rx.recv().await {
        Ok(frame) => Some(frame),
        Err(RecvError::Lagged(skipped)) => {
            tracing::warn!(skipped, "ws client lagged behind broadcast");
            Some(StreamLag { skipped }.wire())
        }
        Err(RecvError::Closed) => None,
    }
}

async fn dispatch(state: &Arc<WsState>, text: &str) {
    let Ok(msg) = serde_json::from_str::<ClientMsg>(text) else {
        info!(msg = %text, "ws client message");
        return;
    };
    match msg {
        ClientMsg::Chat {
            thread_id,
            client_id,
            ..
        } if state.profile().is_lite() => {
            // Chat turns run tools, which Lite's server does not offer a browser.
            reject(
                state,
                thread_id.as_deref().unwrap_or(""),
                client_id.as_deref(),
                LITE_CHAT_REASON,
                false,
            );
        }
        ClientMsg::Chat {
            content,
            thread_id,
            attachments,
            client_id,
            replace_from,
            source,
            device,
            via,
            reply_to,
            off_record,
            topic,
            confirm_drop,
            screen,
            shared,
            new_stream,
        } => {
            let text = chat_uploads::strip_marker(&content);
            let files = chat_uploads::resolve(&state.vault_path, attachments).await;
            let trimmed = text.trim();
            if !trimmed.is_empty() || !files.is_empty() {
                // A message says the owner is here; the screen that sent it is not told apart.
                crate::owner_seen::note(state, "chat", hq_db::owner_presence::KIND_MESSAGE);
                handle_chat(
                    state,
                    ChatRequest {
                        text,
                        thread_id,
                        files,
                        client_id,
                        replace_from,
                        source: spoken_source(source.as_deref()),
                        device,
                        via: app_via(via.as_deref()),
                        reply_to,
                        off_record,
                        topic: crate::topic_send::TopicSend::new(topic, confirm_drop),
                        screen: request::ScreenShare::from_frame(screen),
                        shared: request::SharedShare::from_frame(shared),
                        new_stream,
                        talk: None,
                        adds_to: None,
                    },
                )
                .await;
            }
        }
        ClientMsg::Stop {
            thread_id: Some(tid),
        } if !tid.is_empty() => stop_chat_turn(state, &tid).await,
        ClientMsg::Stop { .. } => info!("ws chat stop requested with no thread_id"),
        ClientMsg::SendNow {
            thread_id: Some(tid),
        } if !tid.is_empty() => {
            send_now_chat_turn(state, &tid).await;
        }
        ClientMsg::SendNow { .. } => info!("ws chat send-now requested with no thread_id"),
        ClientMsg::Resume {
            thread_id: Some(tid),
        } if !tid.is_empty() => resume_reply(state, &tid).await,
        ClientMsg::Resume { .. } => info!("ws chat resume requested with no thread_id"),
        ClientMsg::Presence {
            client,
            looking,
            chats,
        } => {
            let seen =
                state
                    .reply_notices
                    .presence(&client, looking, chats, std::time::Instant::now());
            if looking {
                crate::owner_seen::note(state, &client, hq_db::owner_presence::KIND_LOOKING);
                // The next message is likely soon: keep the way to the model open for it.
                tokio::spawn(hq_llm::warm::owner_is_looking());
            }
            crate::topic_idle::note_seen(state, seen).await;
        }
        ClientMsg::Other => info!(msg = %text, "ws client message"),
    }
}

/// Tells every tab the reply so far, so a page that lost its socket shows the same text and keeps
/// receiving the rest; no second turn starts. A thread with no reply running answers with its last
/// saved message, which the page then fetches.
pub(crate) async fn resume_reply(state: &Arc<WsState>, thread_id: &str) {
    let running = state
        .active_chat_turns
        .read()
        .await
        .get(thread_id)
        .map(|slot| {
            let record = slot.record.lock().unwrap_or_else(|e| e.into_inner());
            record.content_so_far().to_string()
        });
    let (content, message_id) = match running {
        Some(content) => (Some(content), None),
        None => {
            let last = state
                .db
                .with_conn(|c| hq_db::chat::get_messages(c, thread_id, 1))
                .ok()
                .and_then(|m| m.into_iter().last())
                .map(|m| m.message_id);
            (None, last)
        }
    };
    let frame = ReplySoFar {
        thread_id: Some(thread_id.into()),
        running: content.is_some(),
        content,
        message_id,
    };
    state.broadcast(&frame.wire());
}

/// Abort the in-flight turn for a thread (if any), keep what it produced so
/// far, and end it for every tab. Aborting the driver task drops the harness stream.
pub(crate) async fn stop_chat_turn(state: &Arc<WsState>, thread_id: &str) {
    end_chat_turn(state, thread_id, AfterEnd::KeepWaiting).await;
}

/// Send now: the owner's waiting message cuts in. The running reply ends exactly as Stop ends it
/// (what it wrote so far is saved, its running tool call is dropped, every tab hears `turn_end`),
/// and each message the reply never took is then sent as an ordinary message, so the next reply
/// answers it at once. Nothing is interrupted when no message is waiting: the reply took it in the
/// meantime, and cutting it off then would throw away work for nothing. Returns whether it cut in.
pub(crate) async fn send_now_chat_turn(state: &Arc<WsState>, thread_id: &str) -> bool {
    let waiting = state
        .active_chat_turns
        .read()
        .await
        .get(thread_id)
        .is_some_and(|s| steer::has_waiting(&s.record));
    if !waiting {
        return false;
    }
    end_chat_turn(state, thread_id, AfterEnd::SendWaiting).await;
    true
}

/// What happens to a message the ended reply never took.
#[derive(Clone, Copy)]
enum AfterEnd {
    /// Stop: it stays in the chat, unanswered.
    KeepWaiting,
    /// Send now: it is sent again as an ordinary message and answered.
    SendWaiting,
}

async fn end_chat_turn(state: &Arc<WsState>, thread_id: &str, after: AfterEnd) {
    // Settled before the slot goes, so a waiting hq_ask never sees an idle thread and a reason of its own.
    let ask_id = state
        .active_chat_turns
        .read()
        .await
        .get(thread_id)
        .and_then(|s| s.ask_id.clone());
    if let Some(ask_id) = &ask_id {
        ask::settle_failed(&state.db, ask_id, ask::STOPPED_REASON);
    }
    let slot = state.active_chat_turns.write().await.remove(thread_id);
    crate::session_driver::turn_ended();
    hq_tools::hands::release(&format!("web:{thread_id}"));
    if slot.is_some() && matches!(after, AfterEnd::KeepWaiting) {
        split::owner_stopped();
    }
    let mut message_id = None;
    let mut resend = None;
    let stopped = slot.is_some() && matches!(after, AfterEnd::KeepWaiting);
    if let Some(slot) = slot {
        slot.abort.abort();
        message_id = save_reply(&state.db, thread_id, &slot.record, None, true);
        match after {
            AfterEnd::KeepWaiting => steer::keep_unapplied(&slot.record),
            AfterEnd::SendWaiting => resend = Some(slot.record.clone()),
        }
        info!(
            thread_id,
            send_now = resend.is_some(),
            "chat turn stopped by user"
        );
        // What it was asking the owner outlives it: the card is still in the Inbox.
        let scope = format!("web:{thread_id}");
        if let Err(e) = hq_db::parked_calls::recover_ended_turn(&state.db, &scope) {
            tracing::warn!(thread_id, "could not park what the reply was asking: {e:#}");
        }
    }
    state.broadcast(
        &TurnEnd {
            thread_id: Some(thread_id.into()),
            message_id,
            stopped: Some(true),
            topic_chat: topic_chat::of(&state.db, Some(thread_id)),
            ..Default::default()
        }
        .wire(),
    );
    if stopped {
        // A start that waited for a slot must not begin after the owner said stop.
        if let Err(e) = state
            .db
            .with_conn(|c| hq_db::helper_waits::clear_thread(c, thread_id))
        {
            tracing::warn!(thread_id, "could not drop waiting helper starts: {e:#}");
        }
        topic_dispatch::report(
            &state.db,
            &state.tx,
            thread_id,
            None,
            topic_dispatch::End::Stopped,
        );
        stream::report(
            &state.db,
            &state.tx,
            thread_id,
            None,
            topic_dispatch::End::Stopped,
        );
    }
    // After `turn_end`, so every tab shows the old reply as over before the new one starts.
    if let Some(record) = resend {
        steer::requeue_unapplied(&record);
    }
}

/// Writes a reply once, whichever of finish or Stop calls first. Returns its id.
fn save_reply(
    db: &hq_db::Database,
    thread_id: &str,
    record: &SharedRecord,
    final_text: Option<&str>,
    stopped: bool,
) -> Option<String> {
    save_reply_message(db, thread_id, record, final_text, stopped).map(|m| m.message_id)
}

/// `save_reply`, keeping the saved message so an `hq_ask` can answer with its text.
fn save_reply_message(
    db: &hq_db::Database,
    thread_id: &str,
    record: &SharedRecord,
    final_text: Option<&str>,
    stopped: bool,
) -> Option<hq_db::chat::ChatMessage> {
    let user_message = record
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .user_message()
        .map(str::to_string);
    let mut reply = record
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take(final_text, stopped)?;
    let from_topics = std::mem::take(&mut reply.from_topics);
    let (focus_topic, notes_used) = (
        reply.focus_topic.take(),
        std::mem::take(&mut reply.notes_used),
    );
    crate::topic_send::add_from_topics(db, &mut reply.meta, &from_topics);
    crate::turn_receipt::add_changed_notes(db, &mut reply.meta, user_message.as_deref());
    crate::turn_receipt::add_turn(&mut reply.meta, user_message.as_deref());
    let saved = db
        .with_conn(|conn| {
            hq_db::chat::add_message_marked(
                conn,
                thread_id,
                "assistant",
                &reply.content,
                reply.meta.as_ref(),
                reply.via,
                &hq_db::chat::Marks {
                    off_record: reply.off_record,
                    ..Default::default()
                },
            )
        })
        .inspect_err(|e| tracing::warn!(thread_id, "could not save chat reply: {e}"))
        .ok()?;
    let journal = record
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take_journal();
    if let Some(path) = journal {
        journal::remove(&path);
    }
    if let Some(kind) = reply.offer_kind {
        crate::offers_api::record_shown(db, &saved.message_id, kind);
    }
    crate::topic_send::file_reply(db, &saved.message_id, reply.topic.as_deref());
    crate::topic_send::link_from_topics(db, &saved, &from_topics);
    if let Some(topic) = focus_topic.as_deref() {
        crate::topic_send::note_seen(db, topic, &notes_used);
    }
    Some(saved)
}

/// Starts a reply. The busy check, an edit's delete, the save and the
/// registration of the new turn all happen under one lock, so two tabs
/// sending at once cannot both start a reply in the same chat.
async fn handle_chat(state: &Arc<WsState>, mut req: ChatRequest) {
    let mut turns = state.active_chat_turns.write().await;
    // A message that names no chat goes to the one main chat, as every surface does. Settled before
    // anything reads the id, so it is saved there and waits its turn like any other message there.
    if req.thread_id.as_deref().is_none_or(str::is_empty) {
        req.thread_id = state
            .db
            .with_conn(|conn| hq_db::chat::main_thread(conn).map(|t| t.thread_id))
            .inspect_err(|e| tracing::warn!("chat: could not find the main chat: {e:#}"))
            .ok();
    }
    if let Some(t) = req.thread_id.clone() {
        let t = &t;
        if stream::wanted(state, &turns, &req) {
            stream::start(state, &mut turns, req).await;
            return;
        }
        if let Some(slot) = turns.get(t) {
            // A plain message steers the running reply; anything else waits for it to end.
            match steer::try_steer(state, slot, req) {
                Ok(()) => return,
                Err(back) => req = *back,
            }
            reject(state, t, req.client_id.as_deref(), BUSY_REASON, true);
            return;
        }
        if let Some(from) = req.replace_from.clone() {
            let from = &from;
            if ask::replaces_mcp_question(&state.db, t, from) {
                reject(
                    state,
                    t,
                    req.client_id.as_deref(),
                    ask::MCP_EDIT_REASON,
                    false,
                );
                return;
            }
            if let Some(r) = crate::topic_send::guard_edit(state, t, from, &req.topic) {
                crate::topic_send::refuse(state, t, req.client_id.as_deref(), r);
                return;
            }
            keep_replaced_marks(state, t, from, &mut req);
            let deleted = state
                .db
                .with_conn(|conn| hq_db::chat::delete_messages_from(conn, t, from))
                .unwrap_or(0);
            if deleted == 0 {
                reject(state, t, req.client_id.as_deref(), GONE_REASON, false);
                return;
            }
        }
    }
    let claimed = match claim_message(state, &req) {
        Some(claimed) => claimed,
        None => return,
    };
    if let Some(t) = req.thread_id.as_deref() {
        stream::owner_added(state, t);
    }
    let asked_at = chrono::Utc::now().timestamp();
    let (tid, history, topic, user_message) = open_thread(state, &req, claimed.as_deref());
    let quote_in = tid.clone();
    let opened = owner_turn::Opened {
        tid,
        quote_in,
        history,
        topic,
        user_message,
    };
    owner_turn::start(state, &mut turns, req, asked_at, opened).await;
}

/// An edit or regenerate keeps the marks of the message it replaces: a message sent off the record
/// stays off it whatever the app sends (an older app does not know the flag), and a reply keeps what
/// it answered unless the new send names another. One that brought in content from another app is
/// still such a message, so the new turn starts the way the first one did. When the old message
/// cannot be read, the edit is treated as off the record, so a failure never moves words onto the
/// record.
fn keep_replaced_marks(state: &WsState, thread_id: &str, from: &str, req: &mut ChatRequest) {
    let old = state
        .db
        .with_conn(|c| hq_db::chat::get_stored(c, thread_id, from));
    match old {
        Ok(Some(old)) => {
            req.off_record |= old.marks.off_record;
            if req.reply_to.is_none() {
                req.reply_to = old.marks.reply_to;
            }
            if req.shared.is_none() && req.screen.is_none() {
                req.shared = hq_agent::fold::outside_place(old.meta.as_ref())
                    .map(request::SharedShare::from_mark);
            }
        }
        Ok(None) => {}
        Err(_) => req.off_record = true,
    }
}

/// Whether this chat's turn left an approval waiting for the owner, so an app says "HQ needs your
/// OK to finish" instead of "HQ answered". Never while they are walking away: what waits then is
/// said once, at the end.
pub(crate) fn waiting_for_owner(db: &hq_db::Database, thread_id: &str) -> bool {
    if hq_db::charters::walking_away(db, chrono::Utc::now().timestamp()) {
        return false;
    }
    let prefix = hq_agent::governance::owner_approval_prefix(&format!("web:{thread_id}"));
    hq_db::value_items::count_waiting_with_prefix(db, &prefix).is_ok_and(|n| n > 0)
}

/// [`waiting_for_owner`] for every chat at once: the ids of the chats with a request waiting.
pub(crate) fn chats_waiting_for_owner(db: &hq_db::Database) -> std::collections::HashSet<String> {
    if hq_db::charters::walking_away(db, chrono::Utc::now().timestamp()) {
        return Default::default();
    }
    hq_db::value_items::waiting_keys_with_prefix(db, "owner-approval:web:")
        .inspect_err(|e| tracing::warn!("topic chats: waiting requests not read: {e:#}"))
        .unwrap_or_default()
        .iter()
        .filter_map(|key| hq_db::notification_chat::web_chat_of(key))
        .map(str::to_string)
        .collect()
}

/// Whether any request at all waits for the owner's answer.
pub(crate) fn anything_waits(db: &hq_db::Database) -> bool {
    !hq_db::charters::walking_away(db, chrono::Utc::now().timestamp())
        && hq_db::value_items::count_waiting_with_prefix(db, "owner-approval:").is_ok_and(|n| n > 0)
}

/// Starts a reply the user did not type: the session driver's turn in a chat
/// that drives a harness session. It streams and saves like any reply, the
/// prompt itself is not stored. `Busy` while the chat already has a reply
/// running (try again later), `Refused` for a chat that must never get one.
pub(crate) async fn start_driver_turn(
    state: &Arc<WsState>,
    thread_id: &str,
    prompt: String,
    driver: serde_json::Value,
) -> DriverStart {
    start_driver_turn_if(state, thread_id, prompt, driver, Box::new(|| true)).await
}

/// What a start asks, under the chat's turn lock and just before the turn exists, whether it is
/// still wanted. A turn an owner's answer starts uses it so that "Stop everything" pressed between
/// the sweeper's last look and the start cannot be followed by a turn.
pub(crate) type StillWanted = Box<dyn FnOnce() -> bool + Send>;

/// [`start_driver_turn`] that starts nothing (`Refused`) when `still_wanted` says no.
pub(crate) async fn start_driver_turn_if(
    state: &Arc<WsState>,
    thread_id: &str,
    prompt: String,
    driver: serde_json::Value,
    still_wanted: StillWanted,
) -> DriverStart {
    let mut turns = state.active_chat_turns.write().await;
    if turns.contains_key(thread_id) {
        return DriverStart::Busy;
    }
    if !still_wanted() {
        return DriverStart::Refused;
    }
    // A thread a read-only ask owns never gets a full-power reply the owner did not type. The
    // owner's own chats are never such a thread, whoever asked into them. When the lookup itself
    // fails the answer is also no: a retry loop on a broken database helps nobody.
    let read_only_ask = state
        .db
        .with_conn(|c| hq_db::ask_requests::thread_is_read_only_asks(c, thread_id))
        .unwrap_or_else(|e| {
            tracing::warn!(thread_id, "could not check whether a read-only ask owns the chat, refusing the driver turn: {e}");
            true
        });
    if read_only_ask {
        return DriverStart::Refused;
    }
    let tid = Some(thread_id.to_string());
    let Some(config) = load_config(state, &tid) else {
        return DriverStart::NoConfig;
    };
    let history = thread_history(&state.db, thread_id, &config.context_fold);
    let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::with_driver(driver)));
    record
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_vault(state.vault_path.clone());
    steer::bind(&record, state);
    journal::keep(state, thread_id, &record);
    let started = TurnStart {
        thread_id: Some(thread_id.into()),
        topic_chat: topic_chat::of(&state.db, Some(thread_id)),
        ..Default::default()
    };
    state.broadcast(&started.wire());
    let turn = ChatTurn {
        db: state.db.clone(),
        tx: state.tx.clone(),
        turns: state.active_chat_turns.clone(),
        tid,
        record: record.clone(),
        ask: None,
        spoken: None,
        offer: None,
        device: None,
        secret_requests: state.secret_requests.clone(),
    };
    let abort = spawn_supervised(turn, config, prompt, history, Vec::new());
    turns.insert(
        thread_id.to_string(),
        ChatTurnSlot {
            abort,
            record,
            ask_id: None,
        },
    );
    DriverStart::Started
}

/// Tool only a session-driver turn lacks: `harness_session_send` is the metered path for typing
/// into a pane. Every driver-started turn also loses `config_edit`.
const DRIVER_DENIED_TOOL: &str = "host_send";

/// What `start_driver_turn` did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DriverStart {
    Started,
    /// A reply is already running; the caller may try again.
    Busy,
    /// HQ's configuration could not be read, so no turn can start. Callers that retry treat it
    /// as `Busy`; one that would otherwise wait for ever says so (the owner's answers do).
    NoConfig,
    /// This chat never takes such a turn; the caller must not retry.
    Refused,
}

/// Posts a finished assistant message into a chat and tells every tab to
/// reload it. Returns the message id.
pub(crate) fn post_assistant_message(
    state: &WsState,
    thread_id: &str,
    content: &str,
    meta: &serde_json::Value,
) -> Option<String> {
    let saved = state
        .db
        .with_conn(|conn| {
            hq_db::chat::add_message_with_meta(conn, thread_id, "assistant", content, Some(meta))
        })
        .inspect_err(|e| tracing::warn!(thread_id, "could not save session update: {e}"))
        .ok()?;
    // A notice about a helper is chat history, never a reply to the owner unless it asks them
    // something (`Needs you:`) or explicitly carries `for_owner: true` (e.g. edge completion).
    let for_owner = meta
        .get("for_owner")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let ended = TurnEnd {
        thread_id: Some(thread_id.into()),
        message_id: Some(saved.message_id.clone()),
        for_owner: Some(for_owner),
        needs_owner: Some(
            crate::reply_notice::proposes_to_owner(content)
                || meta
                    .get("quick_replies")
                    .and_then(|q| q.as_array())
                    .is_some_and(|q| !q.is_empty()),
        ),
        topic_chat: topic_chat::of(&state.db, Some(thread_id)),
        ..Default::default()
    };
    state.broadcast(&ended.wire());
    Some(saved.message_id)
}

/// Reloads config from disk so edits apply without a restart. With none at all
/// the turn ends at once with a message.
fn load_config(state: &WsState, tid: &Option<String>) -> Option<Arc<hq_core::config::HqConfig>> {
    if let Ok(c) = hq_core::config::HqConfig::load_cached() {
        return Some(Arc::new(c));
    }
    if let Some(c) = &state.hq_config {
        return Some(c.clone());
    }
    state.broadcast(
        &TextDelta {
            thread_id: tid.clone(),
            content: "Config unavailable".into(),
            thinking: false,
        }
        .wire(),
    );
    state.broadcast(
        &TurnEnd {
            thread_id: tid.clone(),
            ..Default::default()
        }
        .wire(),
    );
    None
}

/// The spawned half of a chat turn: runs the agent and streams it to every tab.
#[derive(Clone)]
struct ChatTurn {
    db: hq_db::Database,
    tx: tokio::sync::broadcast::Sender<String>,
    turns: ChatTurnMap,
    tid: Option<String>,
    record: SharedRecord,
    /// Set when `hq_ask` started this reply: it ends the ask and limits the tools.
    ask: Option<ask::AskTurn>,
    /// The question, when it was asked by voice: approvals quote it ("You said: …").
    spoken: Option<String>,
    /// Set for a reply to the person's own message: the reply may carry one offer.
    offer: Option<crate::offers_api::OfferContext>,
    /// The phone this reply is for, when it reported a zone and clock.
    device: Option<Arc<hq_tools::device_actions::DeviceLink>>,
    /// Zero-knowledge pending secret request store shared with `/api/secrets/*`.
    secret_requests: Arc<hq_tools::secret_intake::SecretRequestStore>,
}

/// Runs a turn and watches it. A panic inside the run would otherwise leave no
/// `turn_end`, so every tab would wait forever and the chat would stay busy.
fn spawn_supervised(
    turn: ChatTurn,
    config: Arc<hq_core::config::HqConfig>,
    message: String,
    history: ThreadHistory,
    files: Vec<ResolvedAttachment>,
) -> tokio::task::AbortHandle {
    let watcher = turn.clone();
    let run = turn.drive(config, message, history, files);
    let task = tokio::spawn(hq_panics::guarded_task(run));
    let abort = task.abort_handle();
    tokio::spawn(async move { watcher.supervise(task).await });
    abort
}

impl ChatTurn {
    /// Waits for the run; when it panicked, keeps what it produced, says so, and ends the turn.
    /// A cancelled run was stopped by the user, which already ended the turn.
    async fn supervise(&self, task: tokio::task::JoinHandle<()>) {
        let Err(err) = task.await else { return };
        if !err.is_panic() {
            return;
        }
        tracing::error!(thread_id = ?self.tid, "chat turn panicked: {err}");
        self.send(Failed {
            thread_id: self.tid.clone(),
            content: "The reply stopped unexpectedly. What was written so far is kept; try again."
                .into(),
        });
        self.finish("", true, err.id(), Some(ask::PANIC_REASON))
            .await;
    }

    fn send(&self, frame: impl Into<ServerFrame>) {
        let _ = self.tx.send(frame.into().wire());
    }

    /// The reply answers what the owner typed (or said), not an `hq_ask` and not a helper's
    /// driver turn. The owner's turns are the ones that carry an offer context.
    fn is_owner_reply(&self) -> bool {
        self.ask.is_none() && self.offer.is_some()
    }

    /// The routine run this reply is, when a routine started it.
    fn routine_run(&self) -> Option<(String, i64)> {
        self.record
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .routine_run()
    }

    async fn drive(
        self,
        config: Arc<hq_core::config::HqConfig>,
        message: String,
        history: ThreadHistory,
        files: Vec<ResolvedAttachment>,
    ) {
        let ThreadHistory {
            messages: history,
            taint: view_taint,
        } = history;
        // An outsider's words in view make the history no longer the owner's alone, as an
        // untrusted prompt does; a reply HQ wrote after a read leaves the owner's words theirs.
        let (outsider_taint, reply_taint) = match view_taint {
            Some(s) if hq_agent::fold::is_outsider_source(&s) => (Some(s), None),
            other => (None, other),
        };
        // Reading files happens here, after turn_start, so a slow PDF never holds up the socket.
        let shared_label = self
            .record
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .shared_files();
        let (message, image_parts) =
            chat_uploads::build_prompt(&message, &files, shared_label.as_deref()).await;
        let streamed = Arc::new(AtomicBool::new(false));
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let (
            driver_turn,
            session_driver,
            followup_turn_id,
            screen_taint,
            user_message,
            owner_resume,
            resume_allowed_tools,
            internal_repo_event,
            dispatched,
        ) = {
            let record = self.record.lock().unwrap_or_else(|e| e.into_inner());
            (
                record.is_driver_turn(),
                record.is_session_driver_turn(),
                record.followup_turn_id(),
                record.screen_taint(),
                record.user_message().map(str::to_string),
                record.is_owner_resume_turn(),
                record.resume_allowed_tools(),
                record.internal_repo_event(),
                record.is_dispatched(),
            )
        };
        // How many replies run beside each other, for the morning brief's count.
        let running = self.turns.read().await.len().max(1) as i64;
        if let Err(e) = self
            .db
            .with_conn(|c| hq_db::turn_load::note(c, running, chrono::Utc::now().timestamp()))
        {
            tracing::warn!("could not count the replies running: {e:#}");
        }
        // The topic card for the owner's own message (`topics.route: card`): a few lines the turn
        // note carries in place of the topic list, built on the device and bounded in time.
        let user_message_id = user_message.clone();
        let topic_card = match (self.tid.as_deref(), user_message) {
            (Some(t), Some(m)) if self.is_owner_reply() => {
                hq_agent::fold::topic_card::for_turn(
                    &self.db,
                    config.topics.route,
                    &config.context_fold,
                    t,
                    &m,
                )
                .await
            }
            _ => None,
        };
        // A topic chat's turns, the owner's and HQ's own, are told which topic they are in.
        let topic_card = topic_card.or_else(|| {
            let thread = self.tid.as_deref()?;
            topic_chat::brief(&self.db, thread)
        });
        if let Some(card) = &topic_card {
            self.record
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_focus_topic(Some(card.topic_id.clone()));
        }
        let topic_card = topic_card.map(|c| c.text);
        let is_followup = followup_turn_id.is_some();
        let routine_turn = self.routine_run().is_some();
        let automated = driver_turn || session_driver || is_followup;
        let tool_origin = if routine_turn {
            hq_db::tool_usage::ORIGIN_ROUTINE
        } else if automated {
            hq_db::tool_usage::ORIGIN_DRIVER_WAKE
        } else {
            hq_db::tool_usage::ORIGIN_NATIVE_CHAT
        };
        // Only the owner's typed message counts: a turn HQ started has no message to go back to.
        let turn_message = user_message_id.filter(|_| self.is_owner_reply());
        let hooks = hq_agent::native_hq::NativeHqHooks {
            history,
            history_chat: self.tid.clone(),
            turn_id: followup_turn_id,
            on_child_completion: Some(self.child_sink()),
            on_event: Some(self.event_sink(streamed.clone())),
            on_progress: Some(self.progress_sink()),
            on_steer: Some(steer::inbox_hook(&self.record)),
            timeout: Some(std::time::Duration::from_secs(match &self.ask {
                Some(_) => config
                    .chat_turn_timeout_secs
                    .clamp(60, ask::ASK_TURN_TIMEOUT_SECS),
                None => config.chat_turn_timeout_secs.max(60),
            })),
            skip_memory_ingestion: self.ask.is_some(),
            deny_tool_prefixes: self
                .ask
                .as_ref()
                .map(ask::AskTurn::denied_tool_prefixes)
                .unwrap_or_default()
                .into_iter()
                .chain(session_driver.then(|| DRIVER_DENIED_TOOL.to_string()))
                .chain(
                    automated
                        .then(|| {
                            // Automated turns lose every tool that changes HQ itself (one table, not a list here).
                            // Except the tools of the calls the owner just approved: the turn their
                            // answer started must be able to make those calls.
                            hq_core::self_management::withheld_names(
                                hq_core::self_management::Provenance::Automated,
                            )
                            .into_iter()
                            .filter(|n| !resume_allowed_tools.iter().any(|a| a == n))
                            .map(String::from)
                        })
                        .into_iter()
                        .flatten(),
                )
                // HQ wrote a passed-on prompt, so its turn has nothing that changes HQ itself.
                .chain(topic_dispatch::denied_tools(dispatched))
                .collect(),
            ask_turn: self.ask.is_some(),
            permission_preset: self.ask.as_ref().and_then(ask::AskTurn::permission_preset),
            untrusted_input: self
                .ask
                .as_ref()
                .and_then(ask::AskTurn::untrusted_source)
                .or_else(|| outsider_taint.clone())
                .or_else(|| screen_taint.clone()),
            history_taint: reply_taint,
            on_taint: Some(self.taint_sink()),
            on_read: Some(self.read_sink()),
            pinned_model: self.ask.as_ref().and_then(|a| a.model.clone()),
            owner_approval: (!automated || owner_resume)
                .then(|| self.owner_approval(&config))
                .flatten(),
            // A turn nobody is in cannot wait for an answer, but what it needs the owner for goes
            // on a card for their phone and their yes resumes this chat (`park_raiser`).
            park_approval: (automated && !owner_resume)
                .then(|| self.owner_approval(&config))
                .flatten(),
            secret_requests: (!automated || owner_resume).then(|| self.secret_requests.clone()),
            on_secret_request: (!automated || owner_resume).then(|| {
                let tx = self.tx.clone();
                Arc::new(move |view: &hq_tools::secret_intake::PendingSecretView| {
                    crate::secrets_api::broadcast_created(&tx, view);
                }) as hq_agent::governance::SecretCreatedCallback
            }),
            // A turn the owner's answer started has an owner to ask (a new asking call parks).
            unattended: automated && !owner_resume,
            resumed_by_answer: owner_resume,
            resume_allowed_tools: resume_allowed_tools.clone(),
            prompt_by_hq: automated || dispatched,
            identity: Some(match self.tid.as_deref() {
                Some(t) => hq_core::identity::RequestIdentity::from_web_thread(
                    t,
                    driver_turn,
                    session_driver,
                ),
                None => hq_core::identity::RequestIdentity::from_proxy_user(
                    "web",
                    vec!["*".into()],
                    None,
                ),
            }),
            image_parts,
            device_link: self.device.clone(),
            topic_card,
            typed: turn_message
                .as_deref()
                .zip(self.tid.as_deref())
                .and_then(|(m, t)| request::typed_text(&self.db, t, m, shared_label.is_some())),
            turn_message,
            internal_repo_event,
            ..Default::default()
        };
        // Same shared runner as the Telegram/Discord relays: session model, tool
        // gating, history injection and memory ingestion.
        let run = hq_agent::native_hq::run_native_hq(
            &config,
            &message,
            hq_agent::session_presets::chat_harness_instructions(&cwd),
            cwd.clone(),
            hq_agent::session::SessionConfig {
                hq_started: automated,
                tool_origin,
                ..self.session_config(&config)
            },
            hooks,
        )
        .await;
        let (content, failure) = match run {
            Ok(r) => (
                r.text.clone(),
                (!r.success).then(|| ask::failure_reason(&r.text)),
            ),
            Err(e) => {
                self.send(Failed {
                    thread_id: self.tid.clone(),
                    content: hq_agent::failure_words::plain(&format!("{e:#}"), false),
                });
                (
                    String::new(),
                    Some(ask::failure_reason(&format!("Session error: {e}"))),
                )
            }
        };
        // The follow-up read these runs and answered: close them so none stays unverified.
        if failure.is_none() && is_followup {
            let run_ids = self
                .record
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .followup_run_ids();
            hq_agent::followup::close_after_turn(&self.db, &run_ids);
        }
        // A failed turn offers nothing, and costs no query to find that out.
        if failure.is_none() && !content.trim().is_empty() {
            self.attach_offer(&config).await;
        }
        self.finish(
            &content,
            streamed.load(Ordering::Relaxed),
            tokio::task::id(),
            failure.as_deref(),
        )
        .await;
        self.close_routine_run(&content, failure.as_deref());
        // After the reply is saved and the chat freed: fold older history if the thread grew
        // past its tail target. It never holds up this reply.
        if let Some(t) = &self.tid {
            hq_agent::fold::spawn_fold(self.db.clone(), t.clone(), config.context_fold.clone());
        }
    }

    /// A routine's run ends with its one-line result kept on the rule. Nothing happens for a
    /// reply that is not a routine's.
    fn close_routine_run(&self, content: &str, failure: Option<&str>) {
        let Some((routine_id, planned_at)) = self.routine_run() else {
            return;
        };
        let line = match failure {
            None => hq_tools::routines::prompt::result_line(
                &hq_core::quick_replies::split_trailer(content).0,
            ),
            Some(reason) => format!("Did not finish: {reason}"),
        };
        if let Err(e) = hq_db::routines::finish_run(
            &self.db,
            &routine_id,
            planned_at,
            failure.is_none(),
            &line,
            chrono::Utc::now().timestamp(),
        ) {
            tracing::warn!(routine_id, "could not close a routine run: {e:#}");
        }
    }

    /// Picks the one offer for this reply, on the device, and puts it in the reply's meta.
    async fn attach_offer(&self, config: &Arc<hq_core::config::HqConfig>) {
        let Some(ctx) = self.offer.clone() else {
            return;
        };
        let state = hq_tools::capabilities::offers::TurnState {
            voice: ctx.voice,
            approval_pending: self
                .tid
                .as_deref()
                .is_some_and(|t| waiting_for_owner(&self.db, t)),
            // The caller only gets here after a turn that worked.
            errored: false,
        };
        let tools = self
            .record
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tool_names();
        let chosen =
            crate::offers_api::choose(self.db.clone(), config.clone(), ctx, tools, state).await;
        if let Some(offer) = chosen {
            self.record
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_offer(offer);
        }
    }

    /// Owner turns ask before calls that need the owner; an `hq_ask` turn is someone else's
    /// question, already approved or limited by the connector. Driver and follow-up turns are
    /// HQ's own and never ask (the caller leaves them out).
    fn owner_approval(
        &self,
        config: &hq_core::config::HqConfig,
    ) -> Option<Arc<hq_agent::governance::OwnerApproval>> {
        if self.ask.is_some() || !config.governance.asks_owner() {
            return None;
        }
        let scope = format!("web:{}", self.tid.as_deref().unwrap_or("new"));
        Some(hq_agent::governance::OwnerApproval::for_turn(
            Arc::new(self.db.clone()),
            scope,
            self.spoken.as_deref(),
        ))
    }

    fn session_config(
        &self,
        config: &hq_core::config::HqConfig,
    ) -> hq_agent::session::SessionConfig {
        let mut session = hq_agent::session_presets::chat_session_config(config);
        if let Some(ask) = &self.ask {
            session.is_live_user_turn = ask.is_live_user_turn();
            // An ask is not the owner typing: a tool's question or a coding job keeps a limit.
            session.max_budget_usd = config.budget.session_cap_usd;
            session.max_total_tokens = config.budget.runaway_token_guard();
            // The asker is not the owner typing, so the exchange must not feed skill self-edits.
            session.background_review = false;
        }
        session
    }

    /// Saves the reply (a tools-only turn too) and ends it for every tab.
    /// `failure` says why the run did not complete, which only an `hq_ask` cares about.
    async fn finish(
        &self,
        content: &str,
        streamed: bool,
        task_id: tokio::task::Id,
        failure: Option<&str>,
    ) {
        // A pulse turn that found nothing for the owner says `NO_REPLY`: nothing is saved or shown.
        let silent = failure.is_none() && {
            let mut record = self.record.lock().unwrap_or_else(|e| e.into_inner());
            let said = hq_core::quick_replies::split_trailer(content).0;
            let silent = record.is_pulse_wrap() && said.trim() == crate::pulse::NO_REPLY;
            if silent {
                record.silence();
            }
            silent
        };
        let (content, unseen) = if silent {
            Default::default()
        } else {
            let record = self.record.lock().unwrap_or_else(|e| e.into_inner());
            record.closing(content, failure.is_some(), self.is_owner_reply())
        };
        let content = content.as_str();
        let saved = self
            .tid
            .as_deref()
            .and_then(|t| save_reply_message(&self.db, t, &self.record, Some(content), false));
        let message_id = saved.as_ref().map(|m| m.message_id.clone());
        // Before the thread is freed below, so an ask never reads as pending on an idle thread.
        if let Some(turn) = &self.ask {
            ask::settle_finished(&self.db, &turn.ask_id, saved.as_ref(), failure);
        }
        // A turn that never streamed (timeout, buffered failure) still needs its text shown.
        let unseen = if streamed {
            unseen
        } else {
            hq_core::quick_replies::split_trailer(content).0
        };
        if !unseen.is_empty() {
            self.send(TextDelta {
                thread_id: self.tid.clone(),
                content: unseen,
                thinking: false,
            });
        }
        let waiting = self
            .tid
            .as_deref()
            .is_some_and(|t| waiting_for_owner(&self.db, t));
        // Only a reply to what the owner typed is news. A turn HQ ran to steer a helper, or for an
        // MCP client's `hq_ask`, is history in the chat; it alerts only when it ends by asking the
        // owner something (`reply_notice`).
        // A routine's answer is what the owner asked for in writing, so it notifies like a reply.
        // So does a pulse turn that says work is done, unless it asks something: that is a need.
        let said = failure.is_none() && !content.trim().is_empty();
        let (tells, wants) = {
            let record = self.record.lock().unwrap_or_else(|e| e.into_inner());
            (record.tells_owner(), record.wants_owner(content))
        };
        let tells = tells && !wants;
        let mut for_owner =
            self.is_owner_reply() || (said && (tells || self.routine_run().is_some()));
        // A work stream alerts when its answer reaches the main chat, not here as well.
        let in_stream = self
            .tid
            .as_deref()
            .is_some_and(|t| stream::is_stream(&self.db, t));
        for_owner &= !in_stream;
        self.send(TurnEnd {
            thread_id: self.tid.clone(),
            message_id,
            waiting_for_owner: Some(waiting),
            for_owner: Some(for_owner),
            needs_owner: Some(
                !in_stream && !for_owner && failure.is_none() && self.ask.is_none() && wants,
            ),
            topic_chat: topic_chat::of(&self.db, self.tid.as_deref()),
            ..Default::default()
        });
        let Some(t) = &self.tid else { return };
        // While the chat is still busy, so no reply to a helper starts here before it has moved.
        worker::hand_off(&self.db, &self.tx, t, &self.record);
        let mut guard = self.turns.write().await;
        let removed = guard.get(t).is_some_and(|slot| slot.abort.id() == task_id)
            && guard.remove(t).is_some();
        drop(guard);
        // A prompt from the main chat is reported once nothing more is queued for this reply.
        if removed && !steer::has_waiting(&self.record) {
            let end = match failure {
                Some(_) => topic_dispatch::End::Failed,
                None => topic_dispatch::End::Finished { waiting },
            };
            topic_dispatch::report(&self.db, &self.tx, t, saved.as_ref(), end);
            if let Some((home, joined)) = stream::report(&self.db, &self.tx, t, saved.as_ref(), end)
                && let Some(state) = steer::state_of(&self.record)
            {
                split::join(state, home, joined);
            }
        }
        // A message the reply never took is sent again, so a reply answers it.
        if removed {
            steer::requeue_unapplied(&self.record);
        }
        // After the slot is gone, so a wake the driver skipped for this turn finds the chat free.
        crate::session_driver::turn_ended();
        hq_tools::hands::release(&format!("web:{t}"));
        // A new chat's first reply is done: HQ names it, unless the owner turned that off or an ask is running.
        if failure.is_none() && self.ask.is_none() && !content.is_empty() {
            self.name_chat_later(t);
        }
    }

    /// Writes a short title for a chat after its first reply, in the background, and tells every tab.
    fn name_chat_later(&self, thread_id: &str) {
        let Some((question, answer)) =
            crate::auto_title::candidate(&self.db, thread_id, thread_title)
        else {
            return;
        };
        let (db, tx, tid) = (self.db.clone(), self.tx.clone(), thread_id.to_string());
        tokio::spawn(async move {
            let named = crate::auto_title::name_chat(
                &db,
                &tid,
                &question,
                &answer,
                crate::auto_title::ask_model,
            )
            .await;
            if let Some(title) = named {
                let _ = tx.send(
                    ThreadTitle {
                        thread_id: Some(tid),
                        title,
                    }
                    .wire(),
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_messages_parse_and_unknown_types_are_other() {
        let parse = |s: &str| serde_json::from_str::<ClientMsg>(s).unwrap();
        assert!(matches!(
            parse(r#"{"type":"chat","content":"hi","thread_id":null}"#),
            ClientMsg::Chat { content, thread_id: None, attachments, client_id: None, replace_from: None, .. }
                if content == "hi" && attachments.is_empty()
        ));
        let edit = parse(
            r#"{"type":"chat","content":"again","thread_id":"t1","client_id":"local-1","replace_from":"m7"}"#,
        );
        assert!(matches!(
            edit,
            ClientMsg::Chat { client_id: Some(c), replace_from: Some(r), .. } if c == "local-1" && r == "m7"
        ));
        let with_files = parse(
            r#"{"type":"chat","content":"","thread_id":"t1","attachments":[{"name":"a.png","path":"_media/web/d/a.png","mime":"image/png","size":3}]}"#,
        );
        assert!(
            matches!(with_files, ClientMsg::Chat { attachments, .. } if attachments.len() == 1)
        );
        assert!(matches!(
            parse(r#"{"type":"stop","thread_id":"t1"}"#),
            ClientMsg::Stop { thread_id: Some(_) }
        ));
        assert!(matches!(parse(r#"{"type":"ping"}"#), ClientMsg::Other));
    }

    #[test]
    fn the_web_builds_the_same_history_the_relays_do_from_the_golden_chat() {
        let state = test_state();
        let (main, expected) = seed_golden(&state.db);
        let h = thread_history(&state.db, &main, &Default::default());
        assert_eq!(role_and_text(&h.messages), expected);
        assert_eq!(
            h.taint.as_deref(),
            Some(hq_agent::fold::UNTRUSTED_QUESTION_SOURCE)
        );
    }

    /// Seeds the golden chat (`hq_agent::fold`'s `history_golden.json`) into the main thread and
    /// returns what every surface must build from it.
    fn seed_golden(db: &hq_db::Database) -> (String, Vec<(String, String)>) {
        let golden: serde_json::Value = serde_json::from_str(include_str!(
            "../../../hq-agent/src/fold/history_golden.json"
        ))
        .unwrap();
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        let mut ids: Vec<String> = Vec::new();
        for m in golden["messages"].as_array().unwrap() {
            let reply_to = m["reply_to"].as_u64().map(|i| ids[i as usize].clone());
            let saved = db
                .with_conn(|c| {
                    hq_db::chat::add_message_marked(
                        c,
                        &main,
                        m["role"].as_str().unwrap(),
                        m["content"].as_str().unwrap(),
                        m.get("meta"),
                        Some("web"),
                        &hq_db::chat::Marks {
                            reply_to: reply_to.clone(),
                            off_record: false,
                            starred_at: None,
                        },
                    )
                })
                .unwrap();
            ids.push(saved.message_id);
        }
        let expected = golden["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                (
                    m["role"].as_str().unwrap().to_string(),
                    m["content"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        (main, expected)
    }

    fn role_and_text(messages: &[hq_core::types::ChatMessage]) -> Vec<(String, String)> {
        messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    hq_core::types::MessageRole::User => "user",
                    _ => "assistant",
                };
                (role.to_string(), m.content.clone())
            })
            .collect()
    }

    #[test]
    fn an_offer_under_a_reply_never_reaches_the_models_history() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "t", "user", "user")?;
                hq_db::chat::add_message(c, &t.thread_id, "user", "- a1\n- b2\n- c3")?;
                let meta = json!({"offer": {"kind": "pasted_list", "line": "I can also secret-offer-line.",
                    "reply": "Turn that list into separate tasks.", "send": true}});
                hq_db::chat::add_message_with_meta(c, &t.thread_id, "assistant", "Noted.", Some(&meta))?;
                Ok(t.thread_id)
            })
            .unwrap();
        let history = thread_history(&state.db, &tid, &Default::default()).messages;
        assert_eq!(history.len(), 2);
        assert!(
            history
                .iter()
                .all(|m| !m.content.contains("secret-offer-line"))
        );
    }

    #[test]
    fn a_saved_reply_carries_its_turns_taint_into_the_next_turns_view() {
        let state = test_state();
        let reply = |taint: Option<&str>| {
            let tid = state
                .db
                .with_conn(|c| Ok(hq_db::chat::create_thread(c, "t", "user", "user")?.thread_id))
                .unwrap();
            let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
            if let Some(source) = taint {
                record.lock().unwrap().set_taint(source);
                record.lock().unwrap().set_read(source);
            }
            save_reply(
                &state.db,
                &tid,
                &record,
                Some("Here is what I found."),
                false,
            )
            .unwrap();
            tid
        };
        let tainted = reply(Some("web_fetch"));
        let next = thread_history(&state.db, &tainted, &Default::default());
        assert_eq!(next.taint.as_deref(), Some("web_fetch"));
        assert_eq!(next.messages.len(), 1);
        let clean = reply(None);
        // The old thread-wide mark no longer applies once every reply in view is stamped.
        state
            .db
            .with_conn(|c| hq_db::thread_taint::mark(c, &clean, "web_fetch"))
            .unwrap();
        assert_eq!(
            thread_history(&state.db, &clean, &Default::default()).taint,
            None
        );
    }

    #[test]
    fn a_reply_that_only_carried_the_mark_does_not_keep_the_chat_tainted() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| Ok(hq_db::chat::create_thread(c, "t", "user", "user")?.thread_id))
            .unwrap();
        let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
        // The turn started with an earlier reply's mark and read nothing.
        record.lock().unwrap().set_taint("web_fetch");
        save_reply(&state.db, &tid, &record, Some("You're welcome."), false).unwrap();
        let next = thread_history(&state.db, &tid, &Default::default());
        assert_eq!(next.taint, None);
    }

    fn test_state() -> Arc<WsState> {
        let vault = std::env::temp_dir().join(format!("hq-ws-test-{}", uuid::Uuid::new_v4()));
        Arc::new(WsState::new(vault, None))
    }

    /// A running reply in `tid`, as handle_chat would register it.
    async fn plant_turn(state: &Arc<WsState>, tid: &str, streamed: &str) -> SharedRecord {
        let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
        record
            .lock()
            .unwrap()
            .observe(&SessionEvent::TextDelta(streamed.into()));
        let task = tokio::spawn(std::future::pending::<()>());
        let slot = ChatTurnSlot {
            abort: task.abort_handle(),
            record: record.clone(),
            ask_id: None,
        };
        state
            .active_chat_turns
            .write()
            .await
            .insert(tid.to_string(), slot);
        record
    }

    fn request(tid: &str, text: &str, replace_from: Option<&str>) -> ChatRequest {
        ChatRequest {
            text: text.into(),
            thread_id: Some(tid.into()),
            files: Vec::new(),
            client_id: Some("local-1".into()),
            replace_from: replace_from.map(Into::into),
            source: None,
            device: None,
            via: "web",
            reply_to: None,
            off_record: false,
            topic: Default::default(),
            screen: None,
            shared: None,
            new_stream: false,
            talk: None,
            adds_to: None,
        }
    }

    fn next_event(rx: &mut tokio::sync::broadcast::Receiver<String>) -> serde_json::Value {
        serde_json::from_str(&rx.try_recv().expect("an event was broadcast")).unwrap()
    }

    #[tokio::test]
    async fn a_resend_with_the_same_client_id_saves_one_message_and_starts_no_second_reply() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        handle_chat(&state, request(&tid, "hello", None)).await;
        state.active_chat_turns.write().await.clear();
        let mut rx = state.tx.subscribe();

        handle_chat(&state, request(&tid, "hello", None)).await;

        let ev = next_event(&mut rx);
        assert_eq!(ev["type"], "chat_duplicate");
        assert_eq!(ev["client_id"], "local-1");
        let saved = state
            .db
            .with_conn(|c| hq_db::chat::get_messages(c, &tid, 10))
            .unwrap();
        assert_eq!(saved.len(), 1, "one copy on HQ");
        assert_eq!(ev["message_id"], saved[0].message_id);
        assert!(
            state.active_chat_turns.read().await.is_empty(),
            "no second reply"
        );
    }

    #[tokio::test]
    async fn a_message_to_the_main_thread_keeps_its_app_and_does_not_rename_the_chat() {
        let state = test_state();
        let main = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        let mut req = request(&main, "Plan the school run", None);
        req.via = app_via(Some("android"));
        handle_chat(&state, req).await;
        let page = state
            .db
            .with_conn(|c| hq_db::chat::get_messages_page(c, &main, 10, None))
            .unwrap();
        assert_eq!(page[0].recorded_via.as_deref(), Some("android"));
        let title = state
            .db
            .with_conn(|c| hq_db::chat::get_thread(c, &main))
            .unwrap()
            .unwrap()
            .title;
        assert_eq!(
            title, "HQ",
            "the main chat is not named after its first message"
        );
        assert_eq!(app_via(Some("smart-fridge")), "web");
        assert_eq!(app_via(None), "web");
    }

    /// A reply that is running: what it wrote so far, and a task that never ends on its own.
    async fn running_reply(state: &Arc<WsState>, tid: &str, so_far: &str) {
        let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
        record
            .lock()
            .unwrap()
            .observe(&hq_core::types::SessionEvent::TextDelta(so_far.into()));
        let abort = tokio::spawn(std::future::pending::<()>()).abort_handle();
        state.active_chat_turns.write().await.insert(
            tid.to_string(),
            ChatTurnSlot {
                abort,
                record,
                ask_id: None,
            },
        );
    }

    #[tokio::test]
    async fn a_page_that_reconnects_mid_reply_gets_the_reply_so_far_and_no_second_turn() {
        let state = test_state();
        running_reply(&state, "t1", "The dentist call is due").await;
        let mut rx = state.tx.subscribe();
        dispatch(&state, r#"{"type":"resume","thread_id":"t1"}"#).await;
        let ev = next_event(&mut rx);
        assert_eq!(ev["type"], "reply_so_far");
        assert_eq!(ev["running"], true);
        assert_eq!(ev["content"], "The dentist call is due");
        assert_eq!(
            state.active_chat_turns.read().await.len(),
            1,
            "no second turn"
        );
    }

    #[tokio::test]
    async fn stop_over_http_ends_the_reply_and_keeps_what_it_wrote() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        running_reply(&state, &tid, "half an answer").await;
        let mut rx = state.tx.subscribe();
        let res = crate::threads_api::stop_thread_handler(
            axum::extract::State(state.clone()),
            axum::extract::Path(tid.clone()),
        )
        .await;
        assert_eq!(res.status(), axum::http::StatusCode::NO_CONTENT);
        let ev = next_event(&mut rx);
        assert_eq!(ev["type"], "turn_end");
        assert_eq!(ev["stopped"], true);
        assert!(state.active_chat_turns.read().await.is_empty());
        let saved = state
            .db
            .with_conn(|c| hq_db::chat::get_messages(c, &tid, 5))
            .unwrap();
        assert!(saved.iter().any(|m| m.content.contains("half an answer")));
    }

    #[tokio::test]
    async fn a_spoken_question_is_marked_by_hq_and_keeps_its_client_id() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        let mut rx = state.tx.subscribe();
        let mut req = request(&tid, "what is due today", None);
        req.source = spoken_source(Some("voice"));
        handle_chat(&state, req).await;
        let ev = next_event(&mut rx);
        assert_eq!(ev["type"], "turn_start");
        assert_eq!(ev["source"], "voice");
        let saved = state
            .db
            .with_conn(|c| hq_db::chat::get_messages_page(c, &tid, 10, None))
            .unwrap();
        let meta = saved[0].meta.clone().expect("the message keeps its meta");
        assert_eq!(meta["source"], "voice");
        assert_eq!(meta["client_id"], "local-1");
        // Only "voice" is ever kept.
        assert_eq!(spoken_source(Some("typed")), None);
        assert_eq!(spoken_source(None), None);
    }

    /// The `turn_end` a finished turn sends, for a turn started the way `offer` says.
    async fn finished_turn_end(owner_typed: bool, content: &str) -> serde_json::Value {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        let offer = owner_typed.then(|| crate::offers_api::OfferContext {
            asked_at: 0,
            text: "hi".into(),
            registry: None,
            voice: false,
        });
        let turn = ChatTurn {
            db: state.db.clone(),
            tx: state.tx.clone(),
            turns: state.active_chat_turns.clone(),
            tid: Some(tid),
            record: Arc::new(std::sync::Mutex::new(TurnRecord::default())),
            ask: None,
            spoken: None,
            offer,
            device: None,
            secret_requests: state.secret_requests.clone(),
        };
        let mut rx = state.tx.subscribe();
        let id = tokio::spawn(async {}).id();
        turn.finish(content, true, id, None).await;
        loop {
            let ev = next_event(&mut rx);
            if ev["type"] == "turn_end" {
                return ev;
            }
        }
    }

    /// The buttons' line is never text on a screen: not while the reply streams, not for a page
    /// that joins part way, and words that only start like it are shown.
    #[tokio::test]
    async fn the_line_that_becomes_buttons_is_held_back_from_the_stream() {
        let state = test_state();
        let mut rx = state.tx.subscribe();
        let mut stream = |parts: &[&str]| {
            let turn = ChatTurn {
                db: state.db.clone(),
                tx: state.tx.clone(),
                turns: state.active_chat_turns.clone(),
                tid: Some("t".into()),
                record: Arc::new(std::sync::Mutex::new(TurnRecord::default())),
                ask: None,
                spoken: None,
                offer: None,
                device: None,
                secret_requests: state.secret_requests.clone(),
            };
            let sink = turn.event_sink(Arc::new(AtomicBool::new(false)));
            for p in parts {
                sink(SessionEvent::TextDelta(p.to_string()));
            }
            let mut shown = String::new();
            while let Ok(ev) = rx.try_recv() {
                let ev: serde_json::Value = serde_json::from_str(&ev).unwrap();
                shown.push_str(ev["content"].as_str().unwrap());
            }
            let record = turn.record.lock().unwrap();
            assert_eq!(record.content_so_far(), shown);
            shown
        };
        let parts = ["Done", ".\nQui", "ck rep", "lies: Check it", " | Undo it"];
        assert_eq!(stream(&parts), "Done.\n");
        assert_eq!(stream(&["Quick", " note: é", " ok"]), "Quick note: é ok");
    }

    /// A pulse wrap turn that says `NO_REPLY` leaves nothing in the chat and no alert; any other
    /// reply from the same turn is saved like one from a driver.
    #[tokio::test]
    async fn a_wrap_turn_that_says_no_reply_saves_nothing() {
        // (what it says, whether it is there to tell the owner something, saved, for them, a need)
        for (text, tell, saved, for_owner, needs) in [
            ("NO_REPLY", false, false, false, false),
            ("NO_REPLY", true, false, false, false),
            (
                "NO_REPLY\nQuick replies: Start 023 | Not now",
                true,
                false,
                false,
                false,
            ),
            ("Two helpers finished.", false, true, false, false),
            ("The fix is merged.", true, true, true, false),
            (
                "It is merged.\nQuick replies: Ship it | Wait",
                true,
                true,
                false,
                true,
            ),
        ] {
            let state = test_state();
            let tid = state
                .db
                .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
                .unwrap()
                .thread_id;
            let mut record = TurnRecord::with_driver(
                json!({"mode": hq_db::pulse::WRAP_MODE, "waking_since": 1, "tell": tell}),
            );
            record.observe(&hq_core::types::SessionEvent::TextDelta(text.to_string()));
            let turn = ChatTurn {
                db: state.db.clone(),
                tx: state.tx.clone(),
                turns: state.active_chat_turns.clone(),
                tid: Some(tid.clone()),
                record: Arc::new(std::sync::Mutex::new(record)),
                ask: None,
                spoken: None,
                offer: None,
                device: None,
                secret_requests: state.secret_requests.clone(),
            };
            let mut rx = state.tx.subscribe();
            let id = tokio::spawn(async {}).id();
            turn.finish(text, true, id, None).await;
            let end = loop {
                let ev = next_event(&mut rx);
                if ev["type"] == "turn_end" {
                    break ev;
                }
            };
            let messages = state
                .db
                .with_conn(|c| hq_db::chat::get_messages(c, &tid, 10))
                .unwrap();
            let assistant = messages.iter().filter(|m| m.role == "assistant").count();
            assert_eq!(assistant == 1, saved, "{text}");
            assert_eq!(end["message_id"].is_null(), !saved, "{text}");
            assert_eq!(end["for_owner"], for_owner, "{text}");
            assert_eq!(end["needs_owner"], needs, "{text}");
        }
    }

    /// A routine's run, finished: its answer notifies like a reply and its closing line is kept.
    #[tokio::test]
    async fn a_routines_answer_notifies_once_and_its_closing_line_is_kept_on_the_rule() {
        let state = test_state();
        let rule = hq_db::routines::create(
            &state.db,
            &hq_db::routines::NewRoutine {
                title: "Build check",
                prompt: "Look.",
                schedule: "{}",
                tz: "Africa/Kampala",
                notes_path: None,
                expires_at: None,
            },
            100,
        )
        .unwrap();
        hq_db::routines::claim_run(&state.db, &rule.id, 200, 0, 201).unwrap();
        hq_db::routines::mark_running(&state.db, &rule.id, 200).unwrap();
        let tid = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        let record = TurnRecord::with_driver(
            json!({"mode": "routine", "routine_id": rule.id, "planned_at": 200}),
        );
        let turn = ChatTurn {
            db: state.db.clone(),
            tx: state.tx.clone(),
            turns: state.active_chat_turns.clone(),
            tid: Some(tid),
            record: Arc::new(std::sync::Mutex::new(record)),
            ask: None,
            spoken: None,
            offer: None,
            device: None,
            secret_requests: state.secret_requests.clone(),
        };
        assert!(!turn.is_owner_reply());
        assert_eq!(turn.routine_run(), Some((rule.id.clone(), 200)));
        let mut rx = state.tx.subscribe();
        let id = tokio::spawn(async {}).id();
        let reply = "**Build check**\nAll quiet.\nResult: 2 PRs open, none failing";
        turn.finish(reply, true, id, None).await;
        loop {
            let ev = next_event(&mut rx);
            if ev["type"] == "turn_end" {
                assert_eq!(
                    ev["for_owner"], true,
                    "the owner wrote the rule, so the answer is for them"
                );
                break;
            }
        }
        turn.close_routine_run(reply, None);
        let runs = hq_db::routines::recent_runs(&state.db, &rule.id, 3).unwrap();
        assert_eq!(runs[0].state, hq_db::routines::RUN_DONE);
        assert_eq!(runs[0].result.as_deref(), Some("2 PRs open, none failing"));
        let kept = hq_db::routines::get(&state.db, &rule.id).unwrap().unwrap();
        assert_eq!(
            kept.last_result.as_deref(),
            Some("2 PRs open, none failing")
        );
        // A failed run is closed as failed and does not notify.
        hq_db::routines::claim_run(&state.db, &rule.id, 300, 0, 301).unwrap();
        let failed = TurnRecord::with_driver(
            json!({"mode": "routine", "routine_id": rule.id, "planned_at": 300}),
        );
        *turn.record.lock().unwrap() = failed;
        turn.close_routine_run("", Some("the model timed out"));
        let runs = hq_db::routines::recent_runs(&state.db, &rule.id, 3).unwrap();
        assert_eq!(runs[0].state, hq_db::routines::RUN_FAILED);
        assert!(runs[0].result.as_deref().unwrap().contains("timed out"));
    }

    #[tokio::test]
    async fn only_a_reply_to_what_the_owner_typed_is_marked_for_them() {
        let typed = finished_turn_end(true, "Done.").await;
        assert_eq!(typed["for_owner"], true);
        assert_eq!(typed["needs_owner"], false);
        // A turn HQ ran to steer a helper is history, unless it ends by asking the owner something.
        let steered = finished_turn_end(false, "Sent to s1: the next step. Continuing.").await;
        assert_eq!(steered["for_owner"], false);
        assert_eq!(steered["needs_owner"], false);
        let stuck = finished_turn_end(false, "Needs you: which repo should it use?").await;
        assert_eq!(stuck["for_owner"], false);
        assert_eq!(stuck["needs_owner"], true);
        // A proposal HQ makes on its own, with options as buttons, is a need too, so a chain
        // wake that says what is next reaches the owner instead of sitting in the history.
        let proposed = finished_turn_end(
            false,
            "2 tasks are free.\nQuick replies: Start 023 and 024 | Review 019 first",
        )
        .await;
        assert_eq!(proposed["for_owner"], false);
        assert_eq!(proposed["needs_owner"], true);
        // A plain question that only the app's yes/no guess would turn into buttons is not.
        let plain = finished_turn_end(false, "Should I restart the host?").await;
        assert_eq!(plain["needs_owner"], false);
        // The listener that turns these into one notice reads exactly these frames.
        assert!(crate::reply_notice::reply_in(&typed.to_string()).is_some());
        assert!(crate::reply_notice::reply_in(&steered.to_string()).is_none());
        assert!(
            crate::reply_notice::reply_in(&stuck.to_string())
                .unwrap()
                .needs
        );
    }

    #[tokio::test]
    async fn a_note_about_a_helper_in_the_chat_never_alerts_unless_it_asks() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        let mut rx = state.tx.subscribe();
        let none = json!({});
        post_assistant_message(&state, &tid, "**Session x finished a turn.**", &none);
        post_assistant_message(
            &state,
            &tid,
            "**Needs you: session x is waiting at a prompt.**",
            &none,
        );
        let finished = next_event(&mut rx);
        assert_eq!(finished["for_owner"], false);
        assert_eq!(finished["needs_owner"], false);
        assert!(crate::reply_notice::reply_in(&finished.to_string()).is_none());
        let asks = next_event(&mut rx);
        assert_eq!(asks["needs_owner"], true);
        assert!(
            crate::reply_notice::reply_in(&asks.to_string())
                .unwrap()
                .needs
        );
    }

    #[test]
    fn presence_frames_parse() {
        let parse = |s: &str| serde_json::from_str::<ClientMsg>(s).unwrap();
        assert!(matches!(
            parse(r#"{"type":"presence","client":"web-1","looking":true}"#),
            ClientMsg::Presence { looking: true, .. }
        ));
        assert!(matches!(
            parse(r#"{"type":"presence","client":"web-1"}"#),
            ClientMsg::Presence { looking: false, .. }
        ));
    }

    #[test]
    fn a_turn_that_left_an_approval_waiting_says_so() {
        let db = hq_db::Database::open_memory().unwrap();
        assert!(!waiting_for_owner(&db, "t1"));
        let item = hq_core::types::ValueItem::new(
            "owner-approval",
            hq_core::types::ValueKind::ActionNeeded,
            "x",
            "y",
        )
        .with_dedup_key(format!(
            "{}bash:abc",
            hq_agent::governance::owner_approval_prefix("web:t1")
        ));
        hq_db::value_items::insert(&db, &item).unwrap();
        assert!(waiting_for_owner(&db, "t1"));
        assert!(!waiting_for_owner(&db, "t2"));
    }

    #[tokio::test]
    async fn a_second_send_while_a_reply_runs_is_refused_and_not_saved() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        plant_turn(&state, &tid, "").await;
        let mut rx = state.tx.subscribe();

        handle_chat(&state, request(&tid, "again", None)).await;

        let ev = next_event(&mut rx);
        assert_eq!(ev["type"], "chat_rejected");
        assert_eq!(ev["client_id"], "local-1");
        assert_eq!(ev["running"], true);
        assert!(
            state
                .db
                .with_conn(|c| hq_db::chat::get_messages(c, &tid, 10))
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn editing_a_message_that_is_gone_is_refused() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        let mut rx = state.tx.subscribe();

        handle_chat(&state, request(&tid, "edited", Some("no-such-message"))).await;

        let ev = next_event(&mut rx);
        assert_eq!(ev["type"], "chat_rejected");
        assert_eq!(ev["running"], false);
    }

    #[tokio::test]
    async fn stop_keeps_what_streamed_and_ends_the_turn_with_its_id() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        let record = plant_turn(&state, &tid, "half an answer").await;
        let mut rx = state.tx.subscribe();

        stop_chat_turn(&state, &tid).await;

        let ev = next_event(&mut rx);
        assert_eq!(ev["type"], "turn_end");
        assert_eq!(ev["stopped"], true);
        let saved = state
            .db
            .with_conn(|c| hq_db::chat::get_messages_page(c, &tid, 10, None))
            .unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].message.content, "half an answer");
        assert_eq!(saved[0].meta.as_ref().unwrap()["stopped"], true);
        assert_eq!(ev["message_id"], saved[0].message.message_id);
        assert!(state.active_chat_turns.read().await.is_empty());
        // The run finishing after the stop must not save a second copy.
        assert!(save_reply(&state.db, &tid, &record, Some("full"), false).is_none());
    }

    #[tokio::test]
    async fn a_client_that_fell_behind_is_told_instead_of_left_guessing() {
        let (tx, mut rx) = tokio::sync::broadcast::channel::<String>(2);
        for i in 0..5 {
            tx.send(format!("delta {i}")).unwrap();
        }
        let frame: serde_json::Value =
            serde_json::from_str(&next_frame(&mut rx).await.unwrap()).unwrap();
        assert_eq!(frame["type"], "stream_lag");
        assert_eq!(frame["skipped"], 3);
        assert_eq!(next_frame(&mut rx).await.as_deref(), Some("delta 3"));
        drop(tx);
        assert_eq!(next_frame(&mut rx).await.as_deref(), Some("delta 4"));
        assert!(next_frame(&mut rx).await.is_none());
    }

    #[tokio::test]
    async fn a_panicking_turn_keeps_its_partial_ends_for_every_tab_and_frees_the_chat() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
        record
            .lock()
            .unwrap()
            .observe(&SessionEvent::TextDelta("half".into()));
        let turn = ChatTurn {
            db: state.db.clone(),
            tx: state.tx.clone(),
            turns: state.active_chat_turns.clone(),
            tid: Some(tid.clone()),
            record: record.clone(),
            ask: None,
            spoken: None,
            offer: None,
            device: None,
            secret_requests: state.secret_requests.clone(),
        };
        let task = tokio::spawn(async { panic!("boom") });
        state.active_chat_turns.write().await.insert(
            tid.clone(),
            ChatTurnSlot {
                abort: task.abort_handle(),
                record,
                ask_id: None,
            },
        );
        let mut rx = state.tx.subscribe();

        turn.supervise(task).await;

        assert_eq!(next_event(&mut rx)["type"], "error");
        let end = next_event(&mut rx);
        assert_eq!(end["type"], "turn_end");
        let saved = state
            .db
            .with_conn(|c| hq_db::chat::get_messages_page(c, &tid, 10, None))
            .unwrap();
        assert_eq!(saved[0].message.content, "half");
        assert_eq!(end["message_id"], saved[0].message.message_id);
        assert!(state.active_chat_turns.read().await.is_empty());
    }

    #[tokio::test]
    async fn a_stopped_turn_is_not_treated_as_a_crash() {
        let state = test_state();
        let turn = ChatTurn {
            db: state.db.clone(),
            tx: state.tx.clone(),
            turns: state.active_chat_turns.clone(),
            tid: Some("t".into()),
            record: Arc::new(std::sync::Mutex::new(TurnRecord::default())),
            ask: None,
            spoken: None,
            offer: None,
            device: None,
            secret_requests: state.secret_requests.clone(),
        };
        let task = tokio::spawn(std::future::pending::<()>());
        task.abort();
        let mut rx = state.tx.subscribe();
        turn.supervise(task).await;
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn thread_title_is_the_first_line_cut_to_size() {
        assert_eq!(
            thread_title("\n  Plan the launch  \nmore"),
            "Plan the launch"
        );
        let long = "é".repeat(80);
        assert_eq!(thread_title(&long), format!("{}...", "é".repeat(60)));
        assert_eq!(thread_title("   "), "");
    }
    /// Lite's server never starts a chat turn: the message is refused over the socket before
    /// anything is saved or any reply is registered, and the full profile still takes it.
    #[tokio::test]
    async fn lite_refuses_a_chat_message_and_saves_nothing() {
        let vault = std::env::temp_dir().join(format!("hq-ws-lite-{}", uuid::Uuid::new_v4()));
        let lite = Arc::new(WsState::new(vault, None).with_profile(hq_core::config::Profile::Lite));
        let mut rx = lite.tx.subscribe();

        dispatch(
            &lite,
            r#"{"type":"chat","content":"run the deploy","thread_id":"t1","client_id":"local-1"}"#,
        )
        .await;

        let ev: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(ev["type"], "chat_rejected");
        assert_eq!(ev["client_id"], "local-1");
        assert_eq!(ev["reason"], LITE_CHAT_REASON);
        assert!(rx.try_recv().is_err(), "no turn_start or reply followed");
        assert!(lite.active_chat_turns.read().await.is_empty());
        let threads = lite
            .db
            .with_conn(|c| hq_db::chat::list_threads(c, 50, 0, None))
            .unwrap_or_default();
        assert!(threads.is_empty(), "nothing was saved: {threads:?}");
    }
    #[tokio::test]
    async fn an_off_the_record_send_is_marked_and_leaves_the_view_at_the_next_ordinary_one() {
        let state = test_state();
        let tid = state
            .db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "t", "user", "user")?.thread_id;
                hq_db::chat::add_message(c, &t, "user", "on the record")?;
                hq_db::chat::add_message(c, &t, "assistant", "noted")?;
                Ok(t)
            })
            .unwrap();
        let first = state
            .db
            .with_conn(|c| hq_db::chat::get_messages(c, &tid, 1))
            .unwrap()[0]
            .message_id
            .clone();
        let mut req = request(&tid, "between us, the salary is 2m", None);
        req.off_record = true;
        req.reply_to = Some(first.clone());
        req.client_id = None;
        handle_chat(&state, req).await;
        state.active_chat_turns.write().await.clear();
        let page = state
            .db
            .with_conn(|c| hq_db::chat::get_messages_page(c, &tid, 10, None))
            .unwrap();
        let secret = page.last().unwrap();
        assert!(secret.marks.off_record);
        assert_eq!(secret.marks.reply_to.as_deref(), Some(first.as_str()));

        let fold = hq_core::config::ContextFoldConfig::default();
        let still = thread_history_before(&state.db, &tid, &fold, true);
        assert!(
            still.messages.iter().any(|m| m.content.contains("salary")),
            "a follow-up off the record still sees the stretch"
        );
        let after = thread_history_before(&state.db, &tid, &fold, false);
        assert!(
            !after.messages.iter().any(|m| m.content.contains("salary")),
            "an ordinary message ends it"
        );
        assert!(after.messages.iter().any(|m| m.content == "noted"));

        // An ordinary reply to the off-the-record message cannot quote it back into view.
        let mut quoting = request(&tid, "what about it?", None);
        quoting.reply_to = Some(secret.message.message_id.clone());
        assert_eq!(with_quote(&state, Some(&tid), &quoting), "what about it?");
        quoting.reply_to = Some(first);
        assert!(with_quote(&state, Some(&tid), &quoting).starts_with("[Replying to: \"noted\"]"));
    }
    #[tokio::test]
    async fn the_announced_copy_of_a_reply_keeps_what_it_answers() {
        let state = test_state();
        let (tid, asked) = state
            .db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "t", "user", "user")?.thread_id;
                let m = hq_db::chat::add_message(c, &t, "assistant", "shall I send it?")?;
                Ok((t, m.message_id))
            })
            .unwrap();
        let mut rx = state.tx.subscribe();
        let mut req = request(&tid, "yes, send it", None);
        req.reply_to = Some(asked.clone());
        req.off_record = true;
        handle_chat(&state, req).await;

        let started = loop {
            let ev = next_event(&mut rx);
            if ev["type"] == "turn_start" {
                break ev;
            }
        };
        // Each app swaps its own copy for this one, so a field missing here vanishes from screen.
        assert_eq!(started["user_message"]["reply_to"], asked);
        assert_eq!(started["user_message"]["off_record"], true);
    }

    #[tokio::test]
    async fn an_edit_of_an_off_the_record_message_stays_off_the_record() {
        let state = test_state();
        let (tid, old) = state
            .db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "t", "user", "user")?.thread_id;
                let m = hq_db::chat::add_message_marked(
                    c,
                    &t,
                    "user",
                    "between us",
                    None,
                    None,
                    &hq_db::chat::Marks {
                        off_record: true,
                        ..Default::default()
                    },
                )?;
                Ok((t, m.message_id))
            })
            .unwrap();
        // An app that does not know the flag edits it.
        let mut req = request(&tid, "between us, changed", Some(&old));
        req.client_id = None;
        handle_chat(&state, req).await;
        let page = state
            .db
            .with_conn(|c| hq_db::chat::get_messages_page(c, &tid, 10, None))
            .unwrap();
        assert_eq!(page.len(), 1);
        assert!(page[0].marks.off_record);
    }
}
