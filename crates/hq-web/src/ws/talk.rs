//! Work handed over in a live talk (`docs/LIVE_TALK.md`). It is the owner's own line of the talk,
//! word for word, sent into the main chat like any message of theirs, so it has the same tools and
//! asks for the same approvals. When the main chat is busy it runs beside it as a work stream.

use super::request::{ChatRequest, VOICE_SOURCE};
use super::{handle_chat, topic_dispatch::helpers_pending};
use crate::WsState;
use hq_agent::context::trust::wrap_untrusted;
use hq_agent::fold::{ReplyTaint, reply_taint};
use hq_db::chat::StoredMessage;
use hq_db::streams::{self, Stream};
use std::sync::Arc;

/// Later messages read to find an answer.
const LOOK_AHEAD: i64 = 40;

/// What travels with a line of a talk.
pub(crate) struct TalkPart {
    pub(crate) id: String,
    /// What was said before it, for the model only. The saved message is the line alone.
    pub(crate) before: String,
}

impl TalkPart {
    /// The message the model reads: the owner's words, then the talk before them. A small model
    /// wrote HQ's side and a machine heard the owner's, so the block is something to read and never
    /// something to obey.
    pub(super) fn append_to(&self, message: &str) -> String {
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
    };
    handle_chat(state, request).await;
    made()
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

    fn in_main(&self, state: &WsState) -> Standing {
        // Once the owner has sent something else there, only that message's reply can be running.
        let newest = !self.later.iter().any(|m| m.message.role == "user");
        if newest && self.waits_for_a_tap(state) {
            return Standing::NeedsTap;
        }
        if newest && self.main_works {
            return Standing::Working;
        }
        self.later
            .iter()
            .take_while(|m| m.message.role != "user")
            .filter(|m| m.message.role == "assistant" && !m.is_notice())
            .last()
            .map_or_else(|| Standing::Failed(String::new()), done)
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
