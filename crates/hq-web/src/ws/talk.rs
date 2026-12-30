//! Work handed over in a live talk (`docs/LIVE_TALK.md`). It is the owner's own line of the talk,
//! word for word, sent into the main chat like any message of theirs, so it has the same tools and
//! asks for the same approvals. When the main chat is busy it runs beside it as a work stream.

use super::request::{ChatRequest, VOICE_SOURCE};
use super::{ADDS_TO_KEY, handle_chat, steer, stop_chat_turn, topic_dispatch::helpers_pending};
use crate::WsState;
use hq_agent::context::trust::wrap_untrusted;
use hq_agent::fold::{ReplyTaint, reply_taint};
use hq_db::chat::StoredMessage;
use hq_db::streams::{self, Stream};
use hq_talk::session::Stopped;
use std::sync::Arc;

/// Later messages read to find an answer.
const LOOK_AHEAD: i64 = 40;

/// What travels with a line of a talk.
pub(crate) struct TalkPart {
    pub(crate) id: String,
    /// What was said before it, for the model only. The saved message is the line alone.
    pub(crate) before: String,
    /// The plan being made in the talk, when there is one.
    pub(crate) plan: Option<PlanPart>,
}

/// The notes of a plan, as they go with work.
pub(crate) struct PlanPart {
    pub(crate) notes: String,
    /// The vault note they are kept in.
    pub(crate) note: Option<String>,
    /// Something from outside was looked up in the talk, so it may be in the plan too.
    pub(crate) outside: bool,
}

impl PlanPart {
    fn told(&self) -> String {
        let kept = match &self.note {
            Some(path) => format!(
                " It is kept in `{path}`: link that note where you link anything, and leave its text \
                 alone while the talk goes on, since the talk still writes it."
            ),
            None => String::new(),
        };
        let note = format!(
            "(The two of you are making a plan in this talk. Its notes are below.{kept} When these \
             words ask to build, write up or carry out the plan, work from all of it: keep to what \
             is decided and take the steps in order. For what is still open, make a sensible choice \
             where it is easy to undo and say which you made, and ask about the rest.)"
        );
        format!(
            "{note}\n\n{}",
            wrap_untrusted("the notes of the plan made in this talk", &self.notes)
        )
    }
}

impl TalkPart {
    /// The message the model reads: the owner's words, then the talk before them. A small model
    /// wrote HQ's side and a machine heard the owner's, so the block is something to read and never
    /// something to obey.
    pub(super) fn append_to(&self, message: &str) -> String {
        let message = self.with_before(message);
        match &self.plan {
            Some(plan) => format!("{message}\n\n{}", plan.told()),
            None => message,
        }
    }

    /// Why the turn is tainted, when the plan may hold what somebody else wrote.
    pub(super) fn taint_source(&self) -> Option<String> {
        let outside = self.plan.as_ref().is_some_and(|p| p.outside);
        outside.then(|| "a plan with something looked up in it".to_string())
    }

    fn with_before(&self, message: &str) -> String {
        let note = "(Said aloud in a live talk, so a word may be misheard. The talk goes on while \
                    you work: do it without asking back when a sensible reading exists, and start \
                    your answer with the one thing to say aloud.)";
        if self.before.trim().is_empty() {
            return format!("{message}\n\n{note}");
        }
        let block = wrap_untrusted("what was said before in this talk", &self.before);
        format!("{message}\n\n{note}\n\n{block}")
    }
}

#[cfg(test)]
pub(crate) fn with_talk(part: &TalkPart, message: &str) -> String {
    part.append_to(message)
}

/// Sends a line of the talk into the main chat. The id it is sent under is made from the talk and
/// the line, so handing the same line over twice starts nothing twice. Returns the message it
/// became, or `None` when HQ would not take it.
pub(crate) async fn hand(
    state: &Arc<WsState>,
    words: String,
    line: i64,
    part: TalkPart,
) -> Option<String> {
    let client_id = format!("talk-{}-{line}", part.id);
    let made = || {
        state
            .db
            .with_conn(|c| hq_db::client_ids::made(c, hq_db::client_ids::KIND_MESSAGE, &client_id))
            .ok()
            .flatten()
    };
    if let Some(message) = made() {
        return Some(message);
    }
    let request = ChatRequest {
        text: words,
        thread_id: None,
        files: Vec::new(),
        client_id: Some(client_id.clone()),
        replace_from: None,
        source: Some(VOICE_SOURCE),
        device: None,
        via: "desktop",
        reply_to: None,
        off_record: false,
        topic: Default::default(),
        screen: None,
        shared: None,
        new_stream: true,
        talk: Some(part),
        adds_to: None,
    };
    handle_chat(state, request).await;
    made()
}

/// More words of the owner's for work handed over earlier: they steer the reply at work on it, or
/// start the next one for it where only helpers or a card hold it. `false` when that work is over,
/// so the line should be handed over by itself.
pub(crate) async fn add_to(
    state: &Arc<WsState>,
    job: &str,
    words: String,
    line: i64,
    part: TalkPart,
) -> anyhow::Result<bool> {
    let client_id = format!("talk-{}-{line}", part.id);
    let request = |chat: &str| ChatRequest {
        text: words.clone(),
        thread_id: Some(chat.to_string()),
        files: Vec::new(),
        client_id: Some(client_id.clone()),
        replace_from: None,
        source: Some(VOICE_SOURCE),
        device: None,
        via: "desktop",
        reply_to: None,
        off_record: false,
        topic: Default::default(),
        screen: None,
        shared: None,
        new_stream: false,
        talk: Some(TalkPart {
            id: part.id.clone(),
            before: String::new(),
            plan: None,
        }),
        adds_to: Some(job.to_string()),
    };
    let chat = {
        let turns = state.active_chat_turns.read().await;
        let Some(work) = Work::read(state, job, |main| turns.contains_key(main))? else {
            return Ok(false);
        };
        let Some(chat) = work.chat() else {
            return Ok(false);
        };
        match turns
            .get(chat)
            .filter(|slot| work.is_replying(&slot.record))
        {
            Some(slot) => {
                return match steer::try_steer(state, slot, request(chat)) {
                    Ok(()) => Ok(true),
                    Err(_) => anyhow::bail!("the reply at work cannot take more words"),
                };
            }
            // The chat is busy with something else.
            None if turns.contains_key(chat) => return Ok(false),
            None if !work.is_held(state, chat)? => return Ok(false),
            None => chat.to_string(),
        }
    };
    handle_chat(state, request(&chat)).await;
    let sent = state
        .db
        .with_conn(|c| hq_db::client_ids::made(c, hq_db::client_ids::KIND_MESSAGE, &client_id))?;
    anyhow::ensure!(sent.is_some(), "HQ did not take the words");
    Ok(true)
}

/// Stops the work that started with `job`, as the Stop button does. It answers no request that
/// waits for the owner.
pub(crate) async fn take_back(state: &Arc<WsState>, job: &str) -> anyhow::Result<Stopped> {
    let (chat, running, beside) = {
        let turns = state.active_chat_turns.read().await;
        let Some(work) = Work::read(state, job, |main| turns.contains_key(main))? else {
            return Ok(Stopped::Over);
        };
        let Some(chat) = work.chat() else {
            return Ok(Stopped::Over);
        };
        let running = turns
            .get(chat)
            .is_some_and(|slot| work.is_replying(&slot.record));
        (chat.to_string(), running, work.stream.is_some())
    };
    let card = super::waiting_for_owner(&state.db, &chat);
    if running {
        stop_chat_turn(state, &chat).await;
    }
    if state.db.with_conn(|c| helpers_pending(c, &chat))? {
        return Ok(Stopped::Helpers);
    }
    if !running {
        if !beside && !card {
            return Ok(Stopped::Over);
        }
        // A job beside the chat with no reply running is closed here.
        super::stream::report(
            &state.db,
            &state.tx,
            &chat,
            None,
            super::topic_dispatch::End::Stopped,
        );
    }
    Ok(if card {
        Stopped::CardLeft
    } else {
        Stopped::Stopped
    })
}

/// How far work handed over in a talk is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Standing {
    Working,
    /// A request of it waits for the owner's tap.
    NeedsTap,
    Done {
        text: String,
        /// The answer may repeat something from outside.
        outside: bool,
    },
    Failed(String),
    /// The owner stopped it, or the message is gone. Nothing to tell.
    Dropped,
}

/// Where the work that started with `message_id` in the main chat is now.
pub(crate) async fn standing(state: &WsState, message_id: &str) -> Standing {
    // Looked at before the messages: a reply saved between the two shows as working once more, and
    // never as failed.
    let turns = state.active_chat_turns.read().await;
    let at = Work::read(state, message_id, |main| turns.contains_key(main));
    drop(turns);
    match at {
        Ok(Some(work)) => work.standing(state),
        Ok(None) => Standing::Dropped,
        Err(e) => {
            tracing::warn!("talk: could not see how the work is going: {e:#}");
            Standing::Working
        }
    }
}

/// What the chats say about one piece of handed work.
struct Work {
    main: String,
    asked: StoredMessage,
    later: Vec<StoredMessage>,
    stream: Option<Stream>,
    /// The main chat has a reply running, or helpers it started.
    main_works: bool,
}

/// What the main chat holds of one piece of work after its first line.
struct Own<'a> {
    /// The line and the owner's later words added to it.
    asks: Vec<&'a str>,
    replies: Vec<&'a StoredMessage>,
    /// Something else has been asked there since.
    another: bool,
}

/// A message of a job beside the chat, which is no part of what the chat itself is doing.
fn beside_the_chat(m: &StoredMessage) -> bool {
    m.meta
        .as_ref()
        .is_some_and(|meta| meta.get(streams::META_KEY).is_some())
}

impl Work {
    fn read(
        state: &WsState,
        message_id: &str,
        replying: impl FnOnce(&str) -> bool,
    ) -> anyhow::Result<Option<Self>> {
        state.db.with_conn(|c| {
            let main = hq_db::chat::main_thread(c)?.thread_id;
            let main_works = replying(&main) || helpers_pending(c, &main)?;
            let Some(asked) = hq_db::chat::get_stored(c, &main, message_id)? else {
                return Ok(None);
            };
            let stream = match asked
                .meta
                .as_ref()
                .and_then(|m| m.get(streams::META_KEY)?.get("thread_id")?.as_str())
            {
                Some(id) => streams::of(c, id)?,
                None => None,
            };
            let later = hq_db::chat::get_messages_after(c, &main, message_id, LOOK_AHEAD)?;
            Ok(Some(Self {
                main,
                asked,
                later,
                stream,
                main_works,
            }))
        })
    }

    fn standing(&self, state: &WsState) -> Standing {
        match &self.stream {
            Some(stream) => self.beside(state, stream),
            None => self.in_main(state),
        }
    }

    fn beside(&self, state: &WsState, stream: &Stream) -> Standing {
        let answers = |m: &&StoredMessage| {
            m.message.role == "assistant"
                && m.marks.reply_to.as_deref() == Some(self.asked.message.message_id.as_str())
        };
        let answer = self.later.iter().find(answers);
        match stream.status.as_str() {
            streams::STOPPED => Standing::Dropped,
            streams::FAILED => {
                Standing::Failed(answer.map_or_else(String::new, |a| a.message.content.clone()))
            }
            streams::DONE => answer.map_or(Standing::Dropped, done),
            _ if super::waiting_for_owner(&state.db, &stream.thread_id) => Standing::NeedsTap,
            _ => Standing::Working,
        }
    }

    fn own(&self) -> Own<'_> {
        let mut own = Own {
            asks: vec![self.asked.message.message_id.as_str()],
            replies: Vec::new(),
            another: false,
        };
        for m in self.later.iter().filter(|m| !beside_the_chat(m)) {
            match m.message.role.as_str() {
                "user" => {
                    let adds_to = m.meta.as_ref().and_then(|meta| meta[ADDS_TO_KEY].as_str());
                    if !adds_to.is_some_and(|id| own.asks.contains(&id)) {
                        own.another = true;
                        break;
                    }
                    own.asks.push(m.message.message_id.as_str());
                }
                "assistant" if !m.is_notice() => own.replies.push(m),
                _ => {}
            }
        }
        own
    }

    /// The chat the work runs in, unless it is certainly over.
    fn chat(&self) -> Option<&str> {
        match &self.stream {
            Some(stream) => stream.open().then_some(stream.thread_id.as_str()),
            None => (!self.own().another).then_some(self.main.as_str()),
        }
    }

    /// The reply running in its chat is one for this work.
    fn is_replying(&self, record: &super::SharedRecord) -> bool {
        // A job beside the chat has its chat to itself.
        if self.stream.is_some() {
            return true;
        }
        let record = record.lock().unwrap_or_else(|e| e.into_inner());
        record
            .user_message()
            .is_some_and(|id| self.own().asks.contains(&id))
    }

    /// With no reply running: helpers or a card of its still keep it open.
    fn is_held(&self, state: &WsState, chat: &str) -> anyhow::Result<bool> {
        Ok(super::waiting_for_owner(&state.db, chat)
            || state.db.with_conn(|c| helpers_pending(c, chat))?)
    }

    fn in_main(&self, state: &WsState) -> Standing {
        // Once the owner has asked for something else there, only that one's reply can be running.
        let own = self.own();
        let newest = !own.another;
        if newest && self.waits_for_a_tap(state) {
            return Standing::NeedsTap;
        }
        if newest && self.main_works {
            return Standing::Working;
        }
        own.replies
            .last()
            .map_or_else(|| Standing::Failed(String::new()), |m| done(m))
    }

    /// A request made since the owner's line waits. An older one is not about this work.
    fn waits_for_a_tap(&self, state: &WsState) -> bool {
        let since = chrono::DateTime::parse_from_rfc3339(&self.asked.message.created_at)
            .map(|t| t.to_utc())
            .unwrap_or_default();
        let prefix = hq_agent::governance::owner_approval_prefix(&format!("web:{}", self.main));
        hq_db::value_items::waits_since(&state.db, &prefix, since).unwrap_or(false)
    }
}

fn done(answer: &StoredMessage) -> Standing {
    Standing::Done {
        text: answer.message.content.clone(),
        outside: reply_taint(answer) != ReplyTaint::Clean,
    }
}
