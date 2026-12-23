//! A run the owner steered answers more than one message. Its result is what surfaces save as
//! the reply, so it keeps what was written before each new message, not only the last step's text.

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
}

impl SteeredReply {
    pub(super) fn wrote(&mut self, text: &str) {
        if !text.trim().is_empty() {
            self.since.push(text.trim().to_string());
        }
    }

    /// Puts what was written before the owner's messages back in front of the run's result.
    pub(super) fn whole(self, result: Result<SessionResult>) -> Result<SessionResult> {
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
