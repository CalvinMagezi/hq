//! What a work stream's turn is sent (`hq_db::streams`, `docs/WORK_STREAMS.md`): the main chat up
//! to the message that started the job, then the stream's own chat. The main chat is read again
//! each turn and never copied, so what is forgotten or scrubbed there is gone here too, and what
//! it read from outside stays marked.

use hq_core::config::ContextFoldConfig;
use hq_core::types::{ChatMessage, MessageRole};
use hq_db::Database;
use hq_db::streams::Stream;
use hq_db::thread_folds;

use super::{
    History, ThreadView, UNFOLDED_WINDOW, hide_ended_off_record, history_from, is_outsider_source,
    unreadable_history,
};

/// How the line between the main chat and the job opens. HQ wrote it, so it never counts as the
/// owner's words.
pub(super) const SPLIT_OPEN: &str = "[HQ: the chat above is the main chat ";

/// How the instructions of a job HQ split off open (`split_work`). HQ wrote them, so they never
/// count as the owner's words.
pub const PART_OPEN: &str = "[HQ: your part of the job above, split off to run beside it. Do only \
this part, and answer with what the whole job needs from it.]";

const SPLIT: &str = "[HQ: the chat above is the main chat as it was when this job was split off \
to run beside it. Anything left unfinished there belongs to another reply: do not take it up \
unless the owner asks for it here. Answer what follows.]";

/// `own`, the history of the chat in `thread_id`, with the main chat in front of it when that chat
/// is a work stream. Any other chat gets `own` back.
pub fn seeded(db: &Database, thread_id: &str, cfg: &ContextFoldConfig, own: History) -> History {
    match db.with_conn(|c| hq_db::streams::of(c, thread_id)) {
        Ok(Some(stream)) => join(home(db, &stream, cfg), own),
        Ok(None) => own,
        Err(e) => {
            tracing::warn!(thread_id, "could not read the work stream: {e:#}");
            unreadable_history()
        }
    }
}

/// The main chat before the message that started the stream.
fn home(db: &Database, stream: &Stream, cfg: &ContextFoldConfig) -> History {
    let (with_blocks, limit) = if cfg.enabled {
        (true, (cfg.target_messages() * 3) as i64)
    } else {
        (false, UNFOLDED_WINDOW)
    };
    let view = db.with_conn(|c| {
        let (blocks, mut tail) = thread_folds::history_before(
            c,
            &stream.home_thread,
            &stream.fork_message_id,
            with_blocks,
            limit,
        )?;
        hide_ended_off_record(&mut tail, true);
        Ok(ThreadView { blocks, tail })
    });
    history_from(db, &stream.home_thread, view)
}

fn join(mut seed: History, own: History) -> History {
    if !seed.messages.is_empty() {
        seed.messages.push(split_line());
    }
    seed.messages.extend(own.messages);
    // Words from someone other than the owner count for more than a fetched page does.
    seed.taint = match (seed.taint, own.taint) {
        (Some(a), Some(b)) if !is_outsider_source(&a) && is_outsider_source(&b) => Some(b),
        (a, b) => a.or(b),
    };
    seed
}

fn split_line() -> ChatMessage {
    ChatMessage {
        image_parts: Vec::new(),
        role: MessageRole::User,
        content: SPLIT.to_string(),
        tool_calls: Vec::new(),
        tool_call_id: None,
        reasoning_content: None,
    }
}

#[cfg(test)]
mod tests;
