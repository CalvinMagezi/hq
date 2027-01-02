//! Work streams (`hq_db::streams`, `docs/WORK_STREAMS.md`): a message sent with `new_stream` while
//! the main chat is replying is answered beside it, in a chat of its own that starts from the main
//! chat as it was. The owner's message stays in the main chat with a card on it, and the answer
//! comes back there as its own message when the work is over.

use super::request::{self, ChatRequest, stored_text};
use super::topic_dispatch::{End, helpers_pending};
use super::{ChatTurnSlot, intake, owner_turn, steer, thread_history_before, thread_title};
use crate::WsState;
use hq_core::frames::{StreamUpdate, TurnStart};
use hq_db::chat::{ChatMessage, StoredMessage};
use hq_db::streams::{self, Stream};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::broadcast::Sender;

const FULL_REASON: &str =
    "HQ is already on three jobs beside this one. Try again when one is done.";
const NOT_STARTED_REASON: &str = "HQ could not start that beside the running job. It waits.";

/// What a reply that ended with no words says in the main chat.
const NOTHING_SAID: &str = "This job ended with nothing to say. Open it to see what was done.";
const NOT_FINISHED: &str = "This job did not finish. Open it to see how far it got.";

/// The reply's own details that the answer in the main chat keeps: what it read from outside, what
/// can be tapped under it, the files it made and the steps it took.
const CARRIED: &[&str] = &[
    hq_agent::fold::REPLY_TAINT_KEY,
    hq_agent::fold::REPLY_CARRIED_KEY,
    "quick_replies",
    "quick_kind",
    "files",
    "tool_steps",
];

/// How long a stream must be quiet before the sweep reports it.
const SETTLED_SECS: i64 = 10 * 60;

/// Whether this send starts a stream: the app asked for one and the main chat has a reply running.
/// An off the record message and an edit stay where they were sent.
pub(super) fn wanted(
    state: &WsState,
    turns: &HashMap<String, ChatTurnSlot>,
    req: &ChatRequest,
) -> bool {
    let Some(main) = req.thread_id.as_deref() else {
        return false;
    };
    req.new_stream
        && !req.off_record
        && req.replace_from.is_none()
        && turns.contains_key(main)
        && state
            .db
            .with_conn(|c| hq_db::chat::is_main_thread(c, main))
            .unwrap_or(false)
}

/// How many jobs have a reply running now. One that only waits for its helpers takes no place:
/// a long job must not stop the owner giving HQ the next one.
pub(super) fn replying(db: &hq_db::Database, turns: &HashMap<String, ChatTurnSlot>) -> i64 {
    turns.keys().filter(|t| is_stream(db, t)).count() as i64
}

/// Whether there is more to come in this job: a helper of it still has something to say, or it is
/// a goal's job and the goal is running.
fn still_on_it(c: &rusqlite::Connection, thread_id: &str) -> anyhow::Result<bool> {
    Ok(helpers_pending(c, thread_id)?
        || streams::helper_driven(c, thread_id)?
        || hq_db::goals::running_in(c, thread_id)?)
}

/// Saves the message in the main chat with its card, and starts the reply in a new stream. The
/// caller holds the turn lock, so two sends cannot both take the last place.
pub(super) async fn start(
    state: &Arc<WsState>,
    turns: &mut HashMap<String, ChatTurnSlot>,
    mut req: ChatRequest,
) {
    let Some(main) = req.thread_id.clone() else {
        return;
    };
    if replying(&state.db, turns) >= streams::MAX_RUNNING {
        intake::reject(state, &main, req.client_id.as_deref(), FULL_REASON, true);
        return;
    }
    let Some(claimed) = intake::claim_message(state, &req) else {
        return;
    };
    let asked_at = chrono::Utc::now().timestamp();
    let title = title_of(&req);
    let Some((thread_id, asked)) = open(state, &req, &main, &title, claimed.as_deref()) else {
        if let Some(id) = claimed.as_deref() {
            let _ = state
                .db
                .with_conn(|c| hq_db::client_ids::release(c, hq_db::client_ids::KIND_MESSAGE, id));
        }
        intake::reject(
            state,
            &main,
            req.client_id.as_deref(),
            NOT_STARTED_REASON,
            true,
        );
        return;
    };
    // Read before the message is copied in: a turn's history ends before its own message.
    let history = thread_history_before(&state.db, &thread_id, &super::fold_config(state), false);
    let copy = state
        .db
        .with_conn(|c| {
            hq_db::chat::add_message_marked(
                c,
                &thread_id,
                "user",
                &stored_text(&req),
                request::user_meta(&req).as_ref(),
                Some(req.via),
                &Default::default(),
            )
        })
        .inspect_err(|e| tracing::warn!("work stream: the message was not copied in: {e:#}"))
        .ok();
    state.broadcast(
        &StreamUpdate {
            thread_id: Some(main.clone()),
            stream_thread_id: thread_id.clone(),
            message_id: asked.message.message_id.clone(),
            title,
            status: streams::RUNNING.into(),
            client_id: req.client_id.clone(),
            user_message: json!(asked),
            reply: Value::Null,
        }
        .wire(),
    );
    state.broadcast(
        &TurnStart {
            thread_id: Some(thread_id.clone()),
            user_message: json!(copy),
            recorded_via: Some(req.via.into()),
            ..Default::default()
        }
        .wire(),
    );
    req.thread_id = Some(thread_id.clone());
    let opened = owner_turn::Opened {
        tid: Some(thread_id),
        quote_in: Some(main),
        history,
        topic: None,
        user_message: copy.map(|m| m.message_id),
    };
    owner_turn::start(state, turns, req, asked_at, opened).await;
}

/// The stream's chat, the owner's message in the main chat and the row that ties them.
fn open(
    state: &WsState,
    req: &ChatRequest,
    main: &str,
    title: &str,
    claimed: Option<&str>,
) -> Option<(String, StoredMessage)> {
    let thread_id = state
        .db
        .with_conn(|c| streams::create_chat(c, title))
        .inspect_err(|e| tracing::warn!("work stream: no chat for it: {e:#}"))
        .ok()?;
    let mark = streams::mark(&thread_id, title, streams::RUNNING);
    let (saved, _) = steer::save_user_message(state, req, claimed, Some(&mark));
    let saved = saved?;
    state
        .db
        .with_conn(|c| {
            streams::add(
                c,
                &thread_id,
                main,
                &saved.message.message_id,
                title,
                &chrono::Utc::now().to_rfc3339(),
            )
        })
        .inspect_err(|e| tracing::warn!("work stream: not recorded: {e:#}"))
        .ok()?;
    Some((thread_id, saved))
}

/// The card's name: the message's first line, or what was sent with it.
fn title_of(req: &ChatRequest) -> String {
    let typed = hq_agent::threads::strip_hq_context(&req.text);
    if !typed.trim().is_empty() {
        return thread_title(&typed);
    }
    req.files
        .first()
        .map_or_else(|| "New job".into(), |f| thread_title(&f.meta.name))
}

/// The owner wrote in a stream: it is at work again, and the main chat waits for its answer.
pub(super) fn owner_added(state: &WsState, thread_id: &str) {
    let reopened = state.db.with_conn(|c| {
        let Some(stream) = streams::of(c, thread_id)? else {
            return Ok(None);
        };
        Ok(streams::reopen(c, &stream)?.then_some(stream))
    });
    match reopened {
        Ok(Some(stream)) => tell(&state.tx, &stream, streams::RUNNING, Value::Null),
        Ok(None) => {}
        Err(e) => tracing::warn!(thread_id, "work stream: not reopened: {e:#}"),
    }
}

/// Whether `thread_id` is a stream's chat. Its replies alert through the main chat, not by
/// themselves.
pub(super) fn is_stream(db: &hq_db::Database, thread_id: &str) -> bool {
    db.with_conn(|c| streams::of(c, thread_id))
        .is_ok_and(|s| s.is_some())
}

fn tell(tx: &Sender<String>, stream: &Stream, status: &str, reply: Value) {
    let _ = tx.send(
        StreamUpdate {
            thread_id: Some(stream.home_thread.clone()),
            stream_thread_id: stream.thread_id.clone(),
            message_id: stream.fork_message_id.clone(),
            title: stream.title.clone(),
            status: status.into(),
            reply,
            ..Default::default()
        }
        .wire(),
    );
}

/// A split that just ended and has something to come after it: the chat it belongs to, and what.
pub(super) type Join = Option<(String, streams::Joined)>;

/// Brings the main chat up to date after a reply in `thread_id` ended. Does nothing for a chat
/// that is not an unfinished stream.
pub(super) fn report(
    db: &hq_db::Database,
    tx: &Sender<String>,
    thread_id: &str,
    reply: Option<&ChatMessage>,
    end: End,
) -> Join {
    let reported = db.with_conn(|c| {
        let Some(stream) = streams::of(c, thread_id)?.filter(Stream::open) else {
            return Ok(None);
        };
        // A reply that only started helpers is not the answer: that comes after them. One that asks
        // the owner something is shown in the main chat while the job goes on. Stop ends the reply,
        // not the helpers, so their job stays open to report them.
        if matches!(end, End::Finished { waiting: false } | End::Stopped)
            && still_on_it(c, thread_id)?
        {
            let asks = reply
                .filter(|_| matches!(end, End::Finished { .. }))
                .map(|m| hq_db::chat::get_stored(c, thread_id, &m.message_id))
                .transpose()?
                .flatten()
                .filter(asks_owner);
            let Some(ask) = asks else { return Ok(None) };
            let posted = post(c, &stream, streams::RUNNING, Some(&ask))?;
            return Ok(Some((stream, streams::RUNNING, Some(posted), None)));
        }
        let status = match end {
            End::Finished { waiting: true } => streams::WAITING,
            End::Finished { waiting: false } => streams::DONE,
            End::Failed => streams::FAILED,
            End::Stopped => streams::STOPPED,
        };
        let now = chrono::Utc::now().to_rfc3339();
        // The state and the answer land together: a stream marked done always has its answer.
        let tx_guard = hq_db::write_tx::immediate(c)?;
        if !streams::settle(&tx_guard, &stream, status, &now)? {
            return Ok(None);
        }
        let posted = match status {
            streams::DONE | streams::FAILED => {
                let stored = match reply {
                    Some(m) => hq_db::chat::get_stored(&tx_guard, thread_id, &m.message_id)?,
                    None => None,
                };
                Some(post(&tx_guard, &stream, status, stored.as_ref())?)
            }
            _ => None,
        };
        // A Stop is the owner's word to leave it: nothing is put together on the back of one.
        let joined = match status {
            streams::DONE | streams::FAILED => streams::join_split(&tx_guard, &stream)?,
            _ => None,
        };
        tx_guard.commit()?;
        Ok(Some((stream, status, posted, joined)))
    });
    match reported {
        Ok(Some((stream, status, posted, joined))) => {
            tell(tx, &stream, status, json!(posted));
            joined.map(|j| (stream.home_thread, j))
        }
        Ok(None) => None,
        Err(e) => {
            tracing::warn!(thread_id, "work stream: no report: {e:#}");
            None
        }
    }
}

/// Whether a reply leaves the owner something to answer.
fn asks_owner(reply: &StoredMessage) -> bool {
    crate::reply_notice::proposes_to_owner(&reply.message.content)
        || reply
            .meta
            .as_ref()
            .and_then(|m| m.get("quick_replies"))
            .and_then(Value::as_array)
            .is_some_and(|q| !q.is_empty())
}

/// Writes the stream's answer into the main chat, as a reply to the message that started it.
fn post(
    c: &rusqlite::Connection,
    stream: &Stream,
    status: &str,
    reply: Option<&StoredMessage>,
) -> anyhow::Result<StoredMessage> {
    let mut meta = Map::new();
    if let Some(from) = reply.and_then(|r| r.meta.as_ref()) {
        for key in CARRIED {
            if let Some(value) = from.get(*key) {
                meta.insert((*key).into(), value.clone());
            }
        }
    }
    meta.insert(
        streams::META_KEY.into(),
        streams::mark(&stream.thread_id, &stream.title, status),
    );
    let content = reply
        .map(|r| r.message.content.as_str())
        .filter(|text| !text.trim().is_empty())
        .unwrap_or(if status == streams::DONE {
            NOTHING_SAID
        } else {
            NOT_FINISHED
        });
    let saved = hq_db::chat::add_message_marked(
        c,
        &stream.home_thread,
        "assistant",
        content,
        Some(&Value::Object(meta)),
        None,
        &hq_db::chat::Marks {
            reply_to: Some(stream.fork_message_id.clone()),
            ..Default::default()
        },
    )?;
    hq_db::chat::get_stored(c, &stream.home_thread, &saved.message_id)?
        .ok_or_else(|| anyhow::anyhow!("the answer was not saved"))
}

/// The unfinished streams, each with what it is doing now (`GET /api/work`).
pub(crate) async fn at_work(state: &WsState) -> anyhow::Result<Vec<Value>> {
    let streams = state.db.with_conn(streams::unfinished)?;
    let turns = state.active_chat_turns.read().await;
    streams
        .into_iter()
        .map(|s| {
            let waiting = s.status == streams::WAITING;
            let slot = turns.get(&s.thread_id);
            let steps = slot.map_or_else(Vec::new, |slot| {
                slot.record
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .latest_steps()
            });
            let latest =
                |finished: bool| steps.iter().rev().find(|s| s.1 == finished).map(|s| &s.0);
            let listed: Vec<Value> = steps
                .iter()
                .map(|(words, done)| json!({ "words": words, "done": done }))
                .collect();
            // No reply of its own is running: it started a helper and waits to hear from it.
            let on_helper = !waiting
                && slot.is_none()
                && state.db.with_conn(|c| still_on_it(c, &s.thread_id))?;
            Ok(json!({
                "kind": "job",
                "id": s.thread_id,
                "message_id": s.fork_message_id,
                "title": s.title,
                "state": if waiting { "waiting" } else { "working" },
                "since": s.created_at,
                "now": latest(false),
                "last": latest(true),
                "steps": listed,
                "on_helper": on_helper,
            }))
        })
        .collect()
}

/// The unfinished streams no reply is working on, with each one's last reply.
fn idle(state: &WsState, quiet_before: Option<&str>) -> Vec<(String, Option<ChatMessage>)> {
    state
        .db
        .with_conn(|c| {
            let mut due = Vec::new();
            for stream in streams::unfinished(c)? {
                let id = stream.thread_id;
                if let Some(before) = quiet_before
                    && (still_on_it(c, &id)? || !streams::quiet_since(c, &id, before)?)
                {
                    continue;
                }
                let last = hq_db::chat::get_messages(c, &id, 1)?.pop();
                due.push((id, last.filter(|m| m.role == "assistant")));
            }
            Ok(due)
        })
        .unwrap_or_else(|e| {
            tracing::warn!("could not look for finished work streams: {e:#}");
            Vec::new()
        })
}

/// Reports the streams whose helpers ended without another reply. Runs in the session driver's
/// pass.
pub(crate) async fn sweep(state: &Arc<WsState>) {
    let before = (chrono::Utc::now() - chrono::Duration::seconds(SETTLED_SECS)).to_rfc3339();
    for (thread_id, reply) in idle(state, Some(&before)) {
        let busy = state
            .active_chat_turns
            .read()
            .await
            .contains_key(&thread_id);
        if !busy && !super::waiting_for_owner(&state.db, &thread_id) {
            let end = End::Finished { waiting: false };
            if let Some((home, joined)) =
                report(&state.db, &state.tx, &thread_id, reply.as_ref(), end)
            {
                super::split::join(state.clone(), home, joined);
            }
        }
    }
}

/// Reports the streams a previous process left open. At startup no reply is running, so each one
/// that is not waiting on an approval or a helper died with that process.
pub(crate) fn report_after_restart(state: &WsState) {
    for (thread_id, reply) in idle(state, None) {
        let pending = state
            .db
            .with_conn(|c| still_on_it(c, &thread_id))
            .unwrap_or(false);
        if !pending && !super::waiting_for_owner(&state.db, &thread_id) {
            report(
                &state.db,
                &state.tx,
                &thread_id,
                reply.as_ref(),
                End::Failed,
            );
        }
    }
}
