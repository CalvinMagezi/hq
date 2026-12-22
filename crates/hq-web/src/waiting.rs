//! One shape for everything that waits on the owner.
//!
//! An approval, a question, a helper stopped at a prompt, a desk at its cap and a task ready to
//! check are different things underneath, and every screen used to work out for itself which one
//! it was holding, which buttons it gets and what the buttons call. They disagreed. Now HQ says it
//! once, as `waiting` on the item: the `kind`, the `buttons` in the order to draw them with the
//! call each one makes, whether the primary one may sit on a closed card (`quick`), the message an
//! approval would send (`quote`), and when the request lapses.
//!
//! Buttons are only what a card may offer. The server still checks every answer on its own route.
//! Where an approval may be answered from is `approval_reach`'s word, which this reads and does not
//! replace.
//!
//! `waiting` is absent for anything that asks for no answer, and for a helper prompt HQ could not
//! read, which a screen still judges from the helper's own terminal.

use std::collections::HashMap;
use std::sync::LazyLock;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};

use crate::approval_reach::{Reach, Surface, reach_of};
use crate::notifications_api::{NotificationItem, NotificationKind, NotificationState};

/// The catalogue the web app and the phone use, so a button reads the same wherever it is drawn.
const CATALOGUE: &str = include_str!("../../../apps/strings/en.yaml");

static WORDS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    CATALOGUE
        .lines()
        .filter_map(|line| {
            let (key, rest) = line.split_once(": \"")?;
            Some((key, rest.strip_suffix('"')?))
        })
        .collect()
});

/// The sentence for a catalogue key. A missing key shows as itself; a test holds every key used.
fn word(key: &'static str) -> String {
    WORDS.get(key).copied().unwrap_or(key).to_string()
}

/// The button of a card that must be read before it is allowed.
const READ_FIRST: &str = "approval_review_allow";

const CONNECTOR_SOURCE: &str = "mcp-connector";
const SANDBOX_GRANTS_SOURCE: &str = "sandbox-grants";
const HELPER_SOURCES: [&str; 2] = ["session-supervisor", "session_chat"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Approval,
    Connector,
    Ask,
    HelperPrompt,
    SandboxGrant,
    Handoff,
    DeskCap,
    PausedHelper,
    TaskReview,
    Secret,
    SignIn,
    Pairing,
    Reminder,
    Other,
}

impl Kind {
    /// Work is held until the owner answers, so this raises the tray on whatever screen they are on.
    /// The rest (finished work to look over, a reminder) waits in Needs you.
    fn blocks(self) -> bool {
        !matches!(
            self,
            Kind::Handoff | Kind::TaskReview | Kind::Reminder | Kind::Other
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Tone {
    Primary,
    Secondary,
    Danger,
}

/// What pressing a button does.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Call {
    /// `POST /api/notifications/{id}/action`.
    Action { action: &'static str },
    /// `POST /api/notifications/{id}/answer`, for a helper's prompt HQ read.
    Dialog { choice: &'static str },
    /// `POST /api/asks/{ask_id}/answer`.
    Ask { ask_id: String, answers: Value },
    /// `DELETE /api/auth/devices/{device_id}`, after asking.
    SignOut { device_id: String },
    /// Show the item: the card or page that has the rest of it.
    Open,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Button {
    pub(crate) label: String,
    pub(crate) tone: Tone,
    pub(crate) call: Call,
}

/// The message an approval would send: who it goes to and its first two lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Quote {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) to: Option<String>,
    pub(crate) lines: Vec<String>,
    /// The message goes on past the lines.
    pub(crate) more: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Waiting {
    pub(crate) kind: Kind,
    /// In the order to draw them: the safe answer first.
    pub(crate) buttons: Vec<Button>,
    /// A closed card may carry the buttons that answer. When false it offers Open, and the answer
    /// is given after reading.
    pub(crate) quick: bool,
    /// See [`Kind::blocks`].
    pub(crate) blocks: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) quote: Option<Quote>,
    pub(crate) expires_at: Option<String>,
    /// The topic chat it belongs to. Always null until topic chats exist.
    pub(crate) topic_id: Option<String>,
}

fn button(key: &'static str, tone: Tone, call: Call) -> Button {
    Button {
        label: word(key),
        tone,
        call,
    }
}

fn action(key: &'static str, tone: Tone, action: &'static str) -> Button {
    button(key, tone, Call::Action { action })
}

fn open(key: &'static str) -> Button {
    button(key, Tone::Primary, Call::Open)
}

fn decline() -> Button {
    action("notice_action_decline", Tone::Secondary, "reject")
}

/// The yes of an approval or a helper prompt. A call that loses something says what, in red.
fn allow(loses: bool, verb: Option<&str>, call: Call) -> Button {
    let label = match verb {
        Some(verb) if loses => word("approval_allow_verb").replace("{verb}", verb),
        _ => word("notice_action_allow_once"),
    };
    Button {
        label,
        tone: if loses { Tone::Danger } else { Tone::Primary },
        call,
    }
}

/// The waiting shape of `item`, or `None` when it asks the owner for no answer.
pub(crate) fn of(
    item: &NotificationItem,
    expires_at: Option<String>,
    now: DateTime<Utc>,
) -> Option<Waiting> {
    if item.state != NotificationState::Pending {
        return None;
    }
    let (kind, buttons, quick) = shape(item, now)?;
    let quote = item
        .metadata
        .approval
        .as_ref()
        .filter(|_| kind == Kind::Approval)
        .and_then(|a| quote_of(a.get("tool")?.as_str()?, a.get("args")?));
    Some(Waiting {
        kind,
        buttons,
        quick,
        blocks: kind.blocks(),
        quote,
        expires_at,
        topic_id: None,
    })
}

fn shape(item: &NotificationItem, now: DateTime<Utc>) -> Option<(Kind, Vec<Button>, bool)> {
    let source = item
        .metadata
        .extra
        .get("source_task")
        .map(String::as_str)
        .unwrap_or_default();
    let can = |a: &str| item.actions.iter().any(|x| x == a);

    if let Some(device_id) = item
        .metadata
        .sign_in
        .as_ref()
        .and_then(|s| s.get("device_id"))
        .and_then(Value::as_str)
    {
        let buttons = vec![
            action("it_was_me", Tone::Secondary, "approve"),
            button(
                "sign_it_out",
                Tone::Danger,
                Call::SignOut {
                    device_id: device_id.to_string(),
                },
            ),
        ];
        return Some((Kind::SignIn, buttons, true));
    }
    if let Some(card) = item.metadata.ask.as_ref() {
        return can("ask_answer").then(|| ask_shape(card));
    }
    if let Some(dialog) = item.metadata.dialog.as_ref() {
        return (dialog["answered"] == Value::Bool(false)).then(|| dialog_shape(dialog));
    }
    if source == hq_core::types::REMINDER_SOURCE {
        return can("done").then(|| {
            let buttons = vec![
                action("reminders_snooze", Tone::Secondary, "snooze"),
                action("notice_action_done", Tone::Primary, "done"),
            ];
            (Kind::Reminder, buttons, true)
        });
    }
    if source == crate::pairing_pending::PAIRING_SOURCE {
        return Some((Kind::Pairing, vec![open("notice_action_open")], false));
    }
    if item.kind != NotificationKind::ActionNeeded || item.notice {
        return None;
    }

    if source == hq_tools::secret_intake::SECRET_REQUEST_SOURCE {
        // Approving the notice would hand over no secret: the value is typed on its own prompt.
        return Some((Kind::Secret, vec![open("notice_action_open")], false));
    }
    if source == hq_tools::tasks::TASK_REVIEW_SOURCE {
        // Saying yes here only clears the notice, so the owner is asked to look at the task.
        let buttons = vec![
            action("waiting_not_now", Tone::Secondary, "reject"),
            open("tasks_check_it"),
        ];
        return Some((Kind::TaskReview, buttons, false));
    }
    if source == SANDBOX_GRANTS_SOURCE {
        let buttons = vec![
            action("notice_action_decline", Tone::Secondary, "dismiss"),
            allow(false, None, Call::Action { action: "approve" }),
        ];
        return Some((Kind::SandboxGrant, buttons, true));
    }
    if source == hq_core::handoff::SOURCE {
        let buttons = vec![decline(), open(READ_FIRST)];
        return Some((Kind::Handoff, buttons, false));
    }
    if can(hq_tools::desk_cap::RAISE_ACTION) {
        let buttons = vec![
            action(
                "desk_cap_stop",
                Tone::Danger,
                hq_tools::desk_cap::STOP_ACTION,
            ),
            action(
                "desk_cap_raise",
                Tone::Primary,
                hq_tools::desk_cap::RAISE_ACTION,
            ),
        ];
        return Some((Kind::DeskCap, buttons, true));
    }
    if can(crate::envelope_api::RESUME_ACTION) {
        let buttons = vec![
            action(
                "paused_helper_stop",
                Tone::Danger,
                crate::envelope_api::STOP_ACTION,
            ),
            action(
                "paused_helper_resume",
                Tone::Primary,
                crate::envelope_api::RESUME_ACTION,
            ),
        ];
        return Some((Kind::PausedHelper, buttons, true));
    }
    let approval = item.metadata.approval.as_ref();
    if approval.is_none() && HELPER_SOURCES.contains(&source) {
        return None;
    }
    if !(can("approve") && can("reject")) {
        return None;
    }
    let kind = if approval.is_some() {
        Kind::Approval
    } else if source == CONNECTOR_SOURCE {
        Kind::Connector
    } else {
        Kind::Other
    };
    if reach_of(item, Surface::App, now) == Some(Reach::Allow) && kind != Kind::Other {
        let loses = approval.is_some_and(|a| a["loses"] == Value::Bool(true));
        let verb = approval.and_then(|a| a["verb"].as_str());
        let yes = allow(loses, verb, Call::Action { action: "approve" });
        return Some((kind, vec![decline(), yes], true));
    }
    Some((kind, vec![decline(), open(READ_FIRST)], false))
}

/// A question's own options are its buttons when HQ says one tap can answer it (`quick`).
fn ask_shape(card: &Value) -> (Kind, Vec<Button>, bool) {
    let quick = (|| {
        let ask_id = card.get("ask_id")?.as_str()?;
        let quick = card.get("quick")?;
        let question = quick.get("question_id")?.as_str()?;
        let buttons: Vec<Button> = quick
            .get("options")?
            .as_array()?
            .iter()
            .filter_map(|o| Some((o.get("id")?.as_str()?, o.get("label")?.as_str()?)))
            .enumerate()
            .map(|(i, (id, label))| Button {
                label: label.to_string(),
                tone: if i == 0 {
                    Tone::Primary
                } else {
                    Tone::Secondary
                },
                call: Call::Ask {
                    ask_id: ask_id.to_string(),
                    answers: json!({ question: { "options": [id] } }),
                },
            })
            .collect();
        (!buttons.is_empty()).then_some(buttons)
    })();
    match quick {
        Some(buttons) => (Kind::Ask, buttons, true),
        None => (Kind::Ask, vec![open("waiting_answer")], false),
    }
}

/// A helper's prompt HQ read. Yes is offered only when HQ found a plain yes-once answer.
fn dialog_shape(dialog: &Value) -> (Kind, Vec<Button>, bool) {
    if dialog["approve"].is_null() {
        return (Kind::HelperPrompt, vec![open("inbox_open_helper")], false);
    }
    let loses = dialog["loses"] == Value::Bool(true);
    let buttons = vec![
        button(
            "notice_action_decline",
            Tone::Secondary,
            Call::Dialog { choice: "decline" },
        ),
        allow(
            loses,
            dialog["verb"].as_str(),
            Call::Dialog { choice: "approve" },
        ),
    ];
    (Kind::HelperPrompt, buttons, true)
}

const QUOTE_LINES: usize = 2;
/// A tool whose name has one of these sends words to somebody.
const SEND_HINTS: [&str; 7] = ["send", "reply", "mail", "message", "notify", "sms", "post"];
const TEXT_KEYS: [&str; 5] = ["body", "message", "text", "content", "prompt"];
const TO_KEYS: [&str; 6] = ["to", "recipient", "recipients", "email", "channel", "chat"];
/// Objects that usually wrap a call's own arguments.
const NESTED: [&str; 6] = ["args", "arguments", "params", "input", "json", "message"];

/// What a request to send something quotes: the message itself, not the call that would send it.
/// A prompt is quoted whatever the tool is called, since it is what a new helper is told.
fn quote_of(tool: &str, args: &Value) -> Option<Quote> {
    let name = tool.to_lowercase();
    let sends = SEND_HINTS.iter().any(|h| name.contains(h));
    let text = if sends {
        find(args, &TEXT_KEYS, true)?
    } else {
        find(args, &["prompt"], false)?
    };
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let shown: Vec<String> = lines
        .by_ref()
        .take(QUOTE_LINES)
        .map(str::to_string)
        .collect();
    if shown.is_empty() {
        return None;
    }
    Some(Quote {
        to: sends.then(|| find(args, &TO_KEYS, true)).flatten(),
        more: lines.next().is_some(),
        lines: shown,
    })
}

/// The first of `keys` that holds words (a list of them reads as "a, b"), looking one level into
/// the objects that wrap them when `nested`.
fn find(value: &Value, keys: &[&str], nested: bool) -> Option<String> {
    let object = value.as_object()?;
    for key in keys {
        match object.get(*key) {
            Some(Value::String(s)) if !s.trim().is_empty() => return Some(s.clone()),
            Some(Value::Array(items)) => {
                let words: Vec<&str> = items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|w| !w.is_empty())
                    .collect();
                if !words.is_empty() {
                    return Some(words.join(", "));
                }
            }
            _ => {}
        }
    }
    if !nested {
        return None;
    }
    NESTED
        .iter()
        .filter_map(|key| object.get(*key))
        .find_map(|inner| find(inner, keys, false))
}

#[cfg(test)]
mod tests;
