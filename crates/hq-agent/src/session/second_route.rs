//! Keeps a run going past its first dead end.
//!
//! Instructions alone did not do it: a chat that opened a terminal on the wrong computer found an
//! idle shell, said it could not find the session, and never looked on the computer the session
//! was on. So the loop reads the reply a run is about to end on. When it opens by saying something
//! could not be done, the model is asked once to take a route it has not tried, or to say what it
//! tried.
//!
//! The other early ending it reads for is a reply that closes on a step it has not taken, "Let me
//! check that now.": nothing happens after a reply, so the owner would have to say "go ahead".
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

use crate::show_note::{CANVAS, DRAW_NOW, ShowAsk};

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

/// Tools that leave something running or timed, so a reply that says what comes later can be true.
const CARRIES_ON: [&str; 10] = [
    "harness_session_spawn",
    "harness_session_send",
    "harness_session_watch",
    "spawn_subagents",
    "split_work",
    "job_card",
    "pr_watch",
    "routine",
    "watcher",
    "remind_create",
];

/// Ways a reply announces its next step.
const ANNOUNCES: [&str; 5] = [
    "let me ",
    "i'll ",
    "i will ",
    "i'm going to ",
    "i am going to ",
];

/// What the announced step has to start with to be work, not talk ("I'll keep it short").
const STEPS: [&str; 30] = [
    "add", "build", "check", "compare", "compile", "create", "dig", "draft", "draw", "export",
    "fetch", "find", "fix", "gather", "look", "make", "open", "pull", "read", "research", "review",
    "run", "save", "search", "start", "test", "try", "update", "verify", "write",
];

/// Words that put the step off until something else happens, which is the owner's to decide or a
/// later time's to bring.
const PUT_OFF: [&str; 14] = [
    "after", "approve", "if", "later", "once", "then", "tomorrow", "tonight", "unless", "until",
    "when", "whenever", "yes", "soon",
];

tokio::task_local! {
    static HOLDS: Arc<Holds>;
    static GOT_PAST: std::cell::Cell<bool>;
    static UNDONE: std::cell::Cell<bool>;
}

/// Runs one call and says whether the tool did its work. A call that was held, refused, could not
/// run or hit its time limit answers with ordinary text, so its result alone does not tell.
pub(super) async fn observing<F: Future>(call: F) -> (F::Output, bool) {
    UNDONE
        .scope(Default::default(), async {
            let out = call.await;
            (out, !UNDONE.with(std::cell::Cell::get))
        })
        .await
}

/// The gate says the tool is about to be judged (`true`) or that it ran and answered (`false`).
pub(crate) fn set_undone(undone: bool) {
    let _ = UNDONE.try_with(|c| c.set(undone));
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
    /// What the run's message asked to be shown, whether a picture was made, and whether the
    /// picture has been asked for.
    show: Option<ShowAsk>,
    drew: bool,
    asked_picture: bool,
    called: bool,
    owner_asked: bool,
    carries_on: bool,
    computers_used: BTreeSet<String>,
    /// New tries of the model call since the last one that worked.
    pub(super) waited: usize,
}

impl Attempt {
    pub(super) fn showing(show: Option<ShowAsk>) -> Self {
        Self {
            show,
            ..Self::default()
        }
    }

    /// Notes a step's calls.
    pub(super) fn ran(&mut self, calls: &[ToolCall]) {
        self.called = true;
        // Once the picture is asked for, the answer before it is already kept (see
        // `ask_for_picture`), so nothing that follows stands in for it.
        if !self.asked_picture {
            self.answer = None;
        }
        for call in calls {
            self.drew |= draws(call);
            self.owner_asked |= ASKS_THE_OWNER.contains(&call.name.as_str());
            self.carries_on |= carries_on(call);
            if let Some(host) = call.arguments.get("host").and_then(Value::as_str) {
                self.computers_used.insert(host.to_string());
            }
        }
    }

    /// What to tell the model when `reply` should not be the end of the run yet. `computers` are
    /// the ones that were up. `on_record` is what HQ's own records say is in the way, read only
    /// when the run is about to give up.
    pub(super) fn ask_again(
        &mut self,
        reply: &str,
        computers: &[String],
        on_record: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        if self.asked_again || self.owner_asked || self.holds.any() {
            return None;
        }
        let gave_up = self.called && gives_up(reply);
        let stopped_short = !gave_up && !self.carries_on && stops_short(reply);
        if !gave_up && !stopped_short {
            return None;
        }
        self.asked_again = true;
        self.answer = Some(reply.to_string());
        if stopped_short {
            return Some(STOPPED_SHORT.to_string());
        }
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
        if let Some(record) = on_record() {
            note.push('\n');
            note.push_str(&record);
        }
        Some(note)
    }

    /// What to tell the model when the owner asked to be shown and `reply` would end the run with
    /// no picture. The caller keeps `reply`, so a failure from here on only costs the picture.
    pub(super) fn ask_for_picture(&mut self, reply: &str) -> Option<String> {
        if self.show != Some(ShowAsk::Asked)
            || self.drew
            || self.asked_picture
            || self.owner_asked
            || self.holds.any()
            || reply.trim().is_empty()
            || reply.trim_end().ends_with('?')
            || gives_up(reply)
            // The web and phone apps draw this block themselves.
            || reply.contains("```chart")
        {
            return None;
        }
        self.asked_picture = true;
        self.answer = Some(String::new());
        Some(DRAW_NOW.to_string())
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

const STOPPED_SHORT: &str = "[HQ] Your reply ends on a step you have not taken, and nothing happens \
    after a reply. Take it now, then answer with the result. If it is already done or waits on the \
    owner, say which in a sentence. Do not mention this note.";

/// A call that leaves work running or timed. `run_steps` carries its calls in its arguments.
fn carries_on(call: &ToolCall) -> bool {
    if CARRIES_ON.contains(&call.name.as_str()) {
        return true;
    }
    call.name == "run_steps" && {
        let steps = call.arguments.to_string();
        CARRIES_ON.iter().any(|tool| steps.contains(tool))
    }
}

/// A call that makes a picture, or has tried to. `canvas` `help` and `read` do not.
fn draws(call: &ToolCall) -> bool {
    let canvas_draw = |args: &Value| matches!(args["action"].as_str(), Some("draw" | "edit"));
    match call.name.as_str() {
        CANVAS => canvas_draw(&call.arguments),
        "imagegen" => true,
        "run_steps" => call.arguments.to_string().contains(CANVAS),
        _ => false,
    }
}

/// Whether the reply's last sentence announces work: "Now I'll build the page." Buttons under the
/// reply are not part of it.
fn stops_short(reply: &str) -> bool {
    let Some(line) = reply
        .lines()
        .rev()
        .map(|line| {
            line.replace(['*', '_', '`'], "")
                .replace('’', "'")
                .trim()
                .to_lowercase()
        })
        .find(|line| !line.is_empty() && !line.starts_with("quick replies:"))
    else {
        return false;
    };
    if line.ends_with('?') {
        return false;
    }
    let sentence = line
        .trim_end_matches(['.', '!', ':', '…'])
        .split(". ")
        .flat_map(|s| s.split("! "))
        .last()
        .unwrap_or_default();
    let mut rest = sentence;
    for lead in ["okay, ", "ok, ", "first, ", "next, ", "now, ", "now "] {
        rest = rest.strip_prefix(lead).unwrap_or(rest);
    }
    let Some(step) = ANNOUNCES.iter().find_map(|a| rest.strip_prefix(a)) else {
        return false;
    };
    let mut words = step
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| {
            !w.is_empty()
                && !matches!(
                    *w,
                    "now" | "quickly" | "also" | "first" | "go" | "ahead" | "and"
                )
        });
    words.next().is_some_and(|verb| STEPS.contains(&verb)) && !words.any(|w| PUT_OFF.contains(&w))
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
