//! What a run's reply is made of when it did not come in one piece.
//!
//! A run the owner steered answers more than one message. Its result is what surfaces save as
//! the reply, so it keeps what was written before each new message, not only the last step's text.
//!
//! A reply can also be cut in the middle, by a dropped connection or by the model's output limit.
//! The run then asks the model to carry on from there, and the parts are one text again here.

use anyhow::Result;
use hq_core::types::{SessionEvent, SessionResult};

use super::AgentSession;

/// The text of a run's steps, kept in case a message from the owner arrives.
#[derive(Default)]
pub(super) struct SteeredReply {
    /// Written before a message the owner sent: part of the reply.
    answered: Vec<String>,
    /// Written since. A run nobody steers ends with its last step's text alone, as before.
    since: Vec<String>,
    /// The start of a step's text that was cut off, until the rest of it has come.
    begun: String,
}

/// Said to the model after a reply that was cut off. The owner never sees it.
const CARRY_ON: &str = "[HQ] Your reply above was cut off before its end, and the owner has already \
    read what is there. Carry on from the exact character where it stops. Do not repeat any of it, \
    do not start over and do not mention the cut.";

impl SteeredReply {
    pub(super) fn wrote(&mut self, text: &str) {
        if !text.trim().is_empty() {
            self.since.push(text.trim().to_string());
        }
    }

    /// Makes `text`, the answer the run was about to end on, part of the reply whatever follows.
    pub(super) fn keep(&mut self, text: &str) {
        self.since.clear();
        if !text.trim().is_empty() {
            self.answered.push(text.trim().to_string());
        }
    }

    /// The start of this step's text, when it was cut off and the rest has not come yet.
    pub(super) fn begun(&self) -> &str {
        &self.begun
    }

    /// A step's whole text: what came before a cut, then `rest`.
    pub(super) fn finish_step(&mut self, rest: &str) -> String {
        let mut text = std::mem::take(&mut self.begun);
        text.push_str(rest);
        text
    }

    /// Puts what was written before the owner's messages back in front of the run's result.
    pub(super) fn whole(mut self, result: Result<SessionResult>) -> Result<SessionResult> {
        // The call for the rest of a cut reply failed: the start of it is still the owner's.
        if result.is_err() && !self.begun.trim().is_empty() {
            let begun = std::mem::take(&mut self.begun);
            self.answered.push(begun);
        }
        if self.answered.is_empty() {
            return result;
        }
        let mut before = self.answered.join("\n\n");
        let mut with = |rest: String| {
            if !rest.trim().is_empty() {
                before.push_str("\n\n");
                before.push_str(rest.trim_start());
            }
            std::mem::take(&mut before)
        };
        Ok(match result {
            Ok(SessionResult::Complete(t)) => SessionResult::Complete(with(t)),
            Ok(SessionResult::BudgetExhausted(t)) => SessionResult::BudgetExhausted(with(t)),
            Ok(SessionResult::TimeLimitReached(t)) => SessionResult::TimeLimitReached(with(t)),
            Ok(SessionResult::Failed { partial, error }) => SessionResult::Failed {
                partial: with(partial),
                error,
            },
            Ok(cancelled @ SessionResult::Cancelled(_)) => cancelled,
            // A later call that failed outright must not take the earlier answer with it.
            Err(e) => SessionResult::Failed {
                partial: before,
                error: format!("{e:#}"),
            },
        })
    }
}

impl AgentSession {
    /// Asks the model for the rest of a reply that was cut off after `text`. When nothing the owner
    /// can read had come yet, the step is simply asked again.
    pub(super) fn carry_on(&mut self, text: &str, reply: &mut SteeredReply) {
        if text.trim().is_empty() {
            return;
        }
        reply.begun.push_str(text);
        self.push_assistant(text.to_string(), Vec::new());
        self.push_user_note(CARRY_ON.to_string());
    }

    /// Hands the model the owner's message mid-run, keeping what was already written to them.
    pub(super) fn take_steer(&mut self, message: &str, reply: &mut SteeredReply) {
        let wrote = !reply.since.is_empty();
        reply.answered.append(&mut reply.since);
        self.steer(message);
        // A screen is still showing that text: what comes next starts its own paragraph.
        if wrote {
            self.emit(SessionEvent::TextDelta("\n\n".to_string()));
        }
    }
}
