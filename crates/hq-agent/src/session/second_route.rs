//! Keeps a run going past its first dead end.
//!
//! Instructions alone did not do it: a chat that opened a terminal on the wrong computer found an
//! idle shell, said it could not find the session, and never looked on the computer the session
//! was on. So the loop reads the reply a run is about to end on. When it opens by saying something
//! could not be done, the model is asked once to take a route it has not tried, or to say what it
//! tried.
//!
//! A refusal is not a dead end to get round. The run is left to end as it was when a call in it
//! did not get past the gate (a rule refused it, or it waits on or was declined by the owner), or
//! when the owner was already asked something.
//!
//! The same file holds the other way a long run used to end early: a model call that fails for a
//! reason that passes (no signal, a busy service) after work has been done is made again.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashSet};
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use hq_core::types::{SessionResult, ToolCall};
use serde_json::Value;

/// How long to wait before each new try of a model call that failed mid-run.
pub(super) const WAITS: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(20),
    Duration::from_secs(60),
];

/// Only the start of a reply is read: a caveat far down a long answer is not the run giving up.
const OPENING_CHARS: usize = 500;

/// Tools that put something to the owner. After one, what is left is the owner's to decide.
const ASKS_THE_OWNER: [&str; 3] = ["ask_owner", "owner_ask", "sign_in_wait"];

tokio::task_local! {
    static HOLDS: Arc<Holds>;
    static GOT_PAST: std::cell::Cell<bool>;
}

/// The calls of a run that did not get past the gate and have not run since.
#[derive(Default)]
pub(crate) struct Holds(Mutex<HashSet<u64>>);

impl Holds {
    fn any(&self) -> bool {
        !self.0.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }
}

/// Runs `calls` with a record of the ones held back.
pub(super) async fn watching<F: Future>(holds: Arc<Holds>, calls: F) -> F::Output {
    HOLDS.scope(holds, calls).await
}

/// Runs one call through the gate and notes whether it got past. The same call running later,
/// as after an approval, takes it off the record.
pub(crate) async fn gated<F: Future>(tool: &str, args: &Value, call: F) -> F::Output {
    let mut hasher = DefaultHasher::new();
    (tool, args.to_string()).hash(&mut hasher);
    let key = hasher.finish();
    let (out, ran) = GOT_PAST
        .scope(Default::default(), async {
            let out = call.await;
            (out, GOT_PAST.with(std::cell::Cell::get))
        })
        .await;
    let _ = HOLDS.try_with(|holds| {
        let mut held = holds.0.lock().unwrap_or_else(|e| e.into_inner());
        if ran {
            held.remove(&key);
        } else {
            held.insert(key);
        }
    });
    out
}

/// The call being gated was not held back: it ran, or failed as a call rather than being refused.
pub(crate) fn got_past() {
    let _ = GOT_PAST.try_with(|c| c.set(true));
}

/// What one run has done, for the decisions above.
#[derive(Default)]
pub(super) struct Attempt {
    pub(super) holds: Arc<Holds>,
    /// The answer the run would have ended on, until the run does something more.
    answer: Option<String>,
    asked_again: bool,
    called: bool,
    owner_asked: bool,
    computers_used: BTreeSet<String>,
    /// New tries of the model call since the last one that worked.
    pub(super) waited: usize,
}

impl Attempt {
    /// Notes a step's calls.
    pub(super) fn ran(&mut self, calls: &[ToolCall]) {
        self.called = true;
        self.answer = None;
        for call in calls {
            self.owner_asked |= ASKS_THE_OWNER.contains(&call.name.as_str());
            if let Some(host) = call.arguments.get("host").and_then(Value::as_str) {
                self.computers_used.insert(host.to_string());
            }
        }
    }

    /// What to tell the model when `reply` should not be the end of the run yet. `computers` are
    /// the ones that were up.
    pub(super) fn ask_again(&mut self, reply: &str, computers: &[String]) -> Option<String> {
        if self.asked_again
            || !self.called
            || self.owner_asked
            || self.holds.any()
            || !gives_up(reply)
        {
            return None;
        }
        self.asked_again = true;
        self.answer = Some(reply.to_string());
        let mut note = String::from(
            "[HQ] Before that answer is final: it says something could not be done. If a route is \
             still untried, take it now without asking: another computer, the owner's own sign-ins \
             there (`host_run`), their browser or screen, a helper, another tool (`tool_search`), or \
             how an earlier chat did it (`session_search`). A refusal by the owner or a safety rule \
             stands and is not to be got round. Then write the whole answer again. If nothing else is \
             left, say what you tried and what is in the way. Do not mention this note.",
        );
        if !computers.is_empty() {
            note.push_str(&format!("\nComputers up: {}.", computers.join(", ")));
            if !self.computers_used.is_empty() {
                let used: Vec<&str> = self.computers_used.iter().map(String::as_str).collect();
                note.push_str(&format!(" This run has used: {}.", used.join(", ")));
            }
        }
        Some(note)
    }

    /// The first answer stands when asking again got nothing: the call failed or came back empty
    /// before anything more was done.
    pub(super) fn or_first_answer(self, result: Result<SessionResult>) -> Result<SessionResult> {
        let Some(first) = self.answer else {
            return result;
        };
        match result {
            Err(_) | Ok(SessionResult::Failed { .. }) => Ok(SessionResult::Complete(first)),
            Ok(SessionResult::Complete(text)) if text.trim().is_empty() => {
                Ok(SessionResult::Complete(first))
            }
            other => other,
        }
    }
}

/// Whether the reply opens by saying that HQ could not do something.
fn gives_up(reply: &str) -> bool {
    let opening: String = reply
        .chars()
        .take(OPENING_CHARS)
        .filter(|c| !matches!(c, '*' | '_' | '`'))
        .map(|c| if c == '’' { '\'' } else { c })
        .collect::<String>()
        .to_lowercase();
    opening
        .split(['.', '!', '?', '\n', ':', ';'])
        .any(sentence_gives_up)
}

/// "I couldn't", "I still can't", "I tried again, but wasn't able": a first person, then soon
/// after it a word for not managing that is not about something else ("a page that couldn't load").
fn sentence_gives_up(sentence: &str) -> bool {
    const REACH: usize = 8;
    let words: Vec<&str> = sentence
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .collect();
    let someone_else = |w: &str| matches!(w, "that" | "which" | "it" | "you" | "they" | "who");
    words.iter().enumerate().any(|(i, word)| {
        if !matches!(*word, "i" | "i'm" | "i've") {
            return false;
        }
        (i..words.len().min(i + REACH + 1)).any(|at| {
            let next = |n: usize| words.get(at + n).copied().unwrap_or_default();
            let failed = match words[at] {
                "couldn't" | "can't" | "cannot" | "unable" => true,
                "could" | "can" => next(1) == "not" && next(2) != "only",
                "not" | "wasn't" => next(1) == "able",
                _ => false,
            };
            failed && (at == 0 || !someone_else(words[at - 1]))
        })
    })
}

#[cfg(test)]
#[path = "second_route_tests.rs"]
mod tests;
