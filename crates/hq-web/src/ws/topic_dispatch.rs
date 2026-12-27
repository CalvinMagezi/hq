//! Work the main chat hands to a topic's chat (`send_to_topic`): the prompt is posted there and
//! answered beside the main chat, and one line comes back to the main chat when that reply ends.
//! The line quotes the reply only when the turn that wrote it read no outside text, so nothing
//! untrusted crosses into the main chat with it.

use super::request::ChatRequest;
use super::{ChatTurn, ChatTurnSlot, SharedRecord, TurnRecord, spawn_supervised, thread_history};
use crate::WsState;
use async_trait::async_trait;
use hq_agent::fold::{ReplyTaint, reply_taint};
use hq_core::frames::{TurnEnd, TurnStart};
use hq_db::topics::actions::{self, ActionError, Actor, Ctx};
use hq_db::topics::wire::TopicRef;
use hq_db::topics::{chat as topic_chats, dispatch, note_actions, store};
use hq_tools::send_to_topic::{Refused, Sent, To, TopicSender};
use serde_json::{Value, json};
use std::sync::{Arc, Weak};

/// The longest piece of a reply quoted in the line.
const QUOTE_CHARS: usize = 200;

/// Tools a passed-on turn does not have, whatever the model asks for.
pub(super) fn denied_tools(dispatched: bool) -> Vec<String> {
    if !dispatched {
        return Vec::new();
    }
    hq_core::self_management::withheld_names(hq_core::self_management::Provenance::Automated)
        .into_iter()
        .map(String::from)
        .collect()
}

/// The seam `send_to_topic` uses to reach this server's chat.
pub(crate) struct WebTopicSender {
    state: Weak<WsState>,
}

impl WebTopicSender {
    pub(crate) fn new(state: &Arc<WsState>) -> Self {
        Self {
            state: Arc::downgrade(state),
        }
    }
}

#[async_trait]
impl TopicSender for WebTopicSender {
    async fn send(&self, to: To<'_>, prompt: &str) -> Result<Sent, Refused> {
        let state = self
            .state
            .upgrade()
            .ok_or_else(|| refused("the HQ web server is shutting down"))?;
        match to {
            To::Topic(topic) => send(&state, topic, prompt, Report::Line).await,
            To::New(name) => {
                let (topic, event) = create(&state, name)
                    .map_err(|e| refused(format!("the topic could not be made: {}", e.code())))?;
                let sent = send(&state, &topic.id, prompt, Report::Line).await;
                if sent.is_err() {
                    take_back(&state, event);
                }
                sent
            }
        }
    }
}

/// Makes a topic HQ named, and tells the devices. The event undoes it.
pub(crate) fn create(
    state: &Arc<WsState>,
    name: &str,
) -> Result<(TopicRef, Option<i64>), ActionError> {
    let (topic, event, thread, rev) = state
        .db
        .with_conn(|c| {
            let ctx = Ctx {
                actor: Actor::Hq,
                op: None,
            };
            let out = match note_actions::create_topic(c, name, ctx) {
                Ok(out) => out,
                Err(e) => return Ok(Err(e)),
            };
            let topic = out.topics[0].as_ref();
            let thread = hq_db::chat::main_thread(c)?.thread_id;
            Ok(Ok((topic, out.event_id, thread, store::rev(c)?)))
        })
        .map_err(ActionError::Db)??;
    crate::topics_api::broadcast_sync(state, &thread, rev, vec![topic.id.clone()]);
    Ok((topic, event))
}

/// Undoes [`create`] when the work could not be handed over, so no empty topic is left behind.
pub(crate) fn take_back(state: &Arc<WsState>, event: Option<i64>) {
    let Some(event) = event else { return };
    let undone = state.db.with_conn(|c| {
        let ctx = Ctx {
            actor: Actor::Hq,
            op: None,
        };
        Ok(actions::undo(c, event, ctx).map(|_| ()))
    });
    if !matches!(undone, Ok(Ok(()))) {
        tracing::warn!("an empty topic could not be taken back: {undone:?}");
    }
}

/// Whether the main chat hears when the work ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Report {
    /// One line in the main chat.
    Line,
    /// Nothing: the owner tapped to go there and is reading it.
    Nothing,
}

fn refused(why: impl Into<String>) -> Refused {
    Refused(why.into())
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Posts the prompt in the topic's chat and starts HQ's reply there, or adds it to the reply
/// already running. The row and the turn are made under the turn lock, so the reply cannot end
/// between them and leave the row open.
pub(crate) async fn send(
    state: &Arc<WsState>,
    topic: &str,
    prompt: &str,
    report: Report,
) -> Result<Sent, Refused> {
    let opened = state
        .db
        .with_conn(|c| {
            let Some(opened) = topic_chats::open(c, topic)? else {
                return Ok(None);
            };
            let topic = topic_chats::topic_of(c, &opened.thread_id)?.map(|t| t.as_ref());
            Ok(topic.map(|topic| (opened, topic)))
        })
        .map_err(|e| {
            tracing::warn!("send_to_topic: could not open the topic chat: {e:#}");
            refused("the topic's chat could not be opened")
        })?;
    let Some((opened, topic)) = opened else {
        return Err(refused(
            "no topic has that tag: use one from the topic list",
        ));
    };
    let thread_id = opened.thread_id;
    let record_row = |state: &WsState| {
        if report == Report::Nothing {
            return;
        }
        if let Err(e) = state
            .db
            .with_conn(|c| dispatch::record(c, &opened.topic_id, &thread_id, &now()))
        {
            tracing::warn!(
                thread_id,
                "a passed-on prompt will not be reported back: {e:#}"
            );
        }
    };

    let mut turns = state.active_chat_turns.write().await;
    if let Some(slot) = turns.get(&thread_id) {
        super::steer::try_steer(state, slot, as_request(&thread_id, prompt)).map_err(|_| {
            refused("that topic chat is busy and cannot take more now; try again when it is done")
        })?;
        record_row(state);
        return Ok(Sent {
            topic,
            steered: true,
        });
    }

    let config = super::load_config(state, &Some(thread_id.clone()))
        .ok_or_else(|| refused("HQ's config could not be read"))?;
    let history = thread_history(&state.db, &thread_id, &config.context_fold);
    let meta = json!({"source": {"kind": "hq", "from": "main"}});
    let message = state
        .db
        .with_conn(|c| {
            hq_db::chat::add_message_with_meta(c, &thread_id, "user", prompt, Some(&meta))
        })
        .map_err(|e| {
            tracing::warn!(thread_id, "send_to_topic: could not save the prompt: {e:#}");
            refused("the prompt could not be saved in the topic's chat")
        })?;
    record_row(state);
    let saved = hq_db::chat::StoredMessage {
        message,
        meta: Some(meta),
        recorded_via: None,
        marks: Default::default(),
    };
    let started = TurnStart {
        thread_id: Some(thread_id.clone()),
        user_message: serde_json::json!(saved),
        topic_chat: super::topic_chat::of(&state.db, Some(&thread_id)),
        ..Default::default()
    };
    state.broadcast(&started.wire());

    let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::dispatched()));
    record
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_vault(state.vault_path.clone());
    super::steer::bind(&record, state);
    super::journal::keep(state, &thread_id, &record);
    let turn = ChatTurn {
        db: state.db.clone(),
        tx: state.tx.clone(),
        turns: state.active_chat_turns.clone(),
        tid: Some(thread_id.clone()),
        record: record.clone(),
        ask: None,
        spoken: None,
        offer: None,
        device: None,
        secret_requests: state.secret_requests.clone(),
    };
    let abort = spawn_supervised(turn, config, prompt.to_string(), history, Vec::new());
    turns.insert(
        thread_id.clone(),
        ChatTurnSlot {
            abort,
            record,
            ask_id: None,
        },
    );
    Ok(Sent {
        topic,
        steered: false,
    })
}

/// A prompt as a plain typed message, for a reply already running.
fn as_request(thread_id: &str, prompt: &str) -> ChatRequest {
    ChatRequest {
        text: prompt.to_string(),
        thread_id: Some(thread_id.to_string()),
        files: Vec::new(),
        client_id: None,
        replace_from: None,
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

/// How the topic chat's reply ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// `waiting`: it left an approval for the owner, so the work is not over.
    Finished {
        waiting: bool,
    },
    Failed,
    Stopped,
}

/// Whether a helper of this chat is at work or still waiting for a slot.
pub(super) fn helpers_pending(c: &rusqlite::Connection, thread_id: &str) -> anyhow::Result<bool> {
    Ok(dispatch::helpers_working(c, thread_id)? > 0 || hq_db::helper_waits::waiting(c, thread_id)?)
}

/// Posts the line in the main chat if the chat that just ended a reply had a prompt open.
pub(super) fn report(
    db: &hq_db::Database,
    tx: &tokio::sync::broadcast::Sender<String>,
    thread_id: &str,
    reply: Option<&hq_db::chat::ChatMessage>,
    end: End,
) {
    let posted = db.with_conn(|c| {
        if !dispatch::is_open(c, thread_id)? {
            return Ok(None);
        }
        // A reply that only started helpers is not the answer: the line waits for the reply that
        // comes after them.
        if matches!(end, End::Finished { waiting: false }) && helpers_pending(c, thread_id)? {
            return Ok(None);
        }
        let Some(topic) = topic_chats::topic_of(c, thread_id)? else {
            // The topic was removed meanwhile; there is nothing to name.
            dispatch::close(c, thread_id, dispatch::STOPPED, &now())?;
            return Ok(None);
        };
        let body = match end {
            End::Finished { waiting: true } => "waiting for your OK.".to_string(),
            End::Finished { waiting: false } => {
                let stored = match reply {
                    Some(m) => hq_db::chat::get_stored(c, thread_id, &m.message_id)?,
                    None => None,
                };
                finished_line(stored.as_ref())
            }
            End::Failed => "the reply did not finish. Open the topic to see how far it got.".into(),
            End::Stopped => "stopped before it finished.".into(),
        };
        let status = match end {
            End::Finished { waiting: true } => None,
            End::Finished { waiting: false } => Some(dispatch::DONE),
            End::Failed => Some(dispatch::FAILED),
            End::Stopped => Some(dispatch::STOPPED),
        };
        if let Some(status) = status
            && dispatch::close(c, thread_id, status, &now())? == 0
        {
            return Ok(None);
        }
        let main = hq_db::chat::main_thread(c)?.thread_id;
        let meta = json!({
            "topic_rollup": {
                "topic_id": topic.id,
                "tag": topic.tag,
                "name": topic.name,
                "thread_id": thread_id,
                "message_id": reply.map(|m| m.message_id.clone()),
            },
            "for_owner": true,
            "taint": Value::Null,
        });
        let line = format!("#{}: {body}", topic.tag);
        let saved = hq_db::chat::add_message_with_meta(c, &main, "assistant", &line, Some(&meta))?;
        Ok(Some((main, saved.message_id)))
    });
    match posted {
        Ok(Some((main, message_id))) => {
            let _ = tx.send(
                TurnEnd {
                    thread_id: Some(main),
                    message_id: Some(message_id),
                    for_owner: Some(true),
                    needs_owner: Some(false),
                    ..Default::default()
                }
                .wire(),
            );
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(thread_id, "no report from a topic chat: {e:#}"),
    }
}

/// How long a topic chat must be quiet before the sweep reports it.
const SETTLED_SECS: i64 = 10 * 60;

/// Reports the prompts whose helpers ended without another reply in the topic chat (a helper in
/// update mode only posts a notice). Runs in the session driver's pass.
pub(crate) async fn sweep(state: &WsState) {
    let before = (chrono::Utc::now() - chrono::Duration::seconds(SETTLED_SECS)).to_rfc3339();
    let due = state
        .db
        .with_conn(|c| {
            let mut due = Vec::new();
            for thread_id in dispatch::open_threads(c)? {
                if !helpers_pending(c, &thread_id)?
                    && dispatch::quiet_since(c, &thread_id, &before)?
                {
                    let last = hq_db::chat::get_messages(c, &thread_id, 1)?.pop();
                    due.push((thread_id, last.filter(|m| m.role == "assistant")));
                }
            }
            Ok(due)
        })
        .unwrap_or_else(|e| {
            tracing::warn!("could not look for finished topic work: {e:#}");
            Vec::new()
        });
    for (thread_id, reply) in due {
        let busy = state
            .active_chat_turns
            .read()
            .await
            .contains_key(&thread_id);
        if !busy && !super::waiting_for_owner(&state.db, &thread_id) {
            report(
                &state.db,
                &state.tx,
                &thread_id,
                reply.as_ref(),
                End::Finished { waiting: false },
            );
        }
    }
}

/// The quote for a reply that finished.
fn finished_line(reply: Option<&hq_db::chat::StoredMessage>) -> String {
    let Some(reply) = reply else {
        return "finished with nothing to say.".to_string();
    };
    if reply_taint(reply) != ReplyTaint::Clean {
        return "finished. Its answer used outside text, so open the topic to read it.".to_string();
    }
    let first = reply
        .message
        .content
        .lines()
        .map(|l| {
            l.trim()
                .trim_start_matches(['#', '>', '-', '*', ' '])
                .trim()
        })
        .find(|l| !l.is_empty());
    match first {
        None => "finished with nothing to say.".to_string(),
        Some(line) if line.chars().count() > QUOTE_CHARS => {
            let cut: String = line.chars().take(QUOTE_CHARS).collect();
            format!("{}...", cut.trim_end())
        }
        Some(line) => line.to_string(),
    }
}

/// Reports the prompts a previous process left open. At startup no reply is running, so each one
/// that is not waiting on an approval died with that process.
pub(crate) fn report_after_restart(state: &WsState) {
    let open = state
        .db
        .with_conn(dispatch::open_threads)
        .unwrap_or_else(|e| {
            tracing::warn!("could not read the prompts left open by the last run: {e:#}");
            Vec::new()
        });
    for thread_id in open {
        if !super::waiting_for_owner(&state.db, &thread_id) {
            report(&state.db, &state.tx, &thread_id, None, End::Failed);
        }
    }
}
