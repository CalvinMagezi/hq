//! A macOS notice for something that holds work up until the owner answers, when HQ is not in front
//! of them.
//!
//! The words are HQ's own general ones: the kind of ask and its risk, from `notice_words` on the item
//! (a fixed label such as "Delete a task" and "High risk"), and never the request's arguments, a path or
//! anything a model wrote. So a notice on a shared screen or in the notification history says what kind
//! of thing waits and nothing more. A click opens it in HQ.
//!
//! Buttons follow HQ's word for this computer (`reach.places.desktop`, see
//! `docs/security/OWNER_APPROVAL.md`): Allow and Decline, Decline alone, or none. HQ checks the same
//! rule again when the answer arrives.
//!
//! The list comes from this computer's own HQ or from a paired hub (`crate::waiting`).

use crate::terminals::notices::{Level, Notice};
use crate::waiting::{blocks, general_label, pending, silenced};
use crate::words::word;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// An approval older than this is not announced: it is one that waited while the app was closed, and the
/// banner and the Inbox already show it.
const FRESH_SECS: i64 = 15 * 60;
/// New approvals in one look up to this many get a notice each; more are one line with a count.
const SEPARATE: usize = 2;
/// A click on a group notice shows this page; on a single one, `/inbox/<id>`.
pub const INBOX_PANE: &str = "inbox";
/// What a notice's pane starts with when it names one approval.
pub const ONE_PREFIX: &str = "inbox:";

/// The buttons a notice carries under its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Buttons {
    Decline,
    AllowDecline,
}

/// What one look found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Round {
    pub notices: Vec<Notice>,
    /// Notices (by id) about approvals nobody waits on any more: take them off the screen.
    pub settled: Vec<String>,
    /// The notices (by id) that carry buttons, and which.
    pub buttons: Vec<(String, Buttons)>,
}

/// The approvals announced so far, so one is said once and taken back when it is answered.
#[derive(Default)]
pub struct ApprovalNotices {
    /// Waiting approval -> the id of the notice that mentions it.
    up: HashMap<String, String>,
}

struct Waiting<'a> {
    id: &'a str,
    label: String,
    tier: Option<&'a str>,
    /// A plain approval (it has a `reach`), as against a question, a sign-in and the rest.
    approval: bool,
    buttons: Option<Buttons>,
}

fn tier_words(tier: &str) -> &'static str {
    match tier {
        "R0" => "Low risk",
        "R1" => "Medium risk",
        "R3" => "Security change",
        _ => "High risk",
    }
}

fn waiting(inbox: &Value, now: DateTime<Utc>) -> Vec<Waiting<'_>> {
    let Some(items) = inbox.get("notifications").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|i| {
            pending(i)
                && !silenced(i)
                && (i.get("reach").is_some_and(Value::is_object) || blocks(i))
        })
        .filter_map(|i| {
            let id = i.get("id").and_then(Value::as_str)?;
            let made = i
                .get("created_at")
                .and_then(Value::as_str)
                .and_then(|t| t.parse::<DateTime<Utc>>().ok())?;
            if (now - made).num_seconds() > FRESH_SECS {
                return None;
            }
            let reach = i.get("reach").filter(|r| r.is_object());
            let here = reach
                .and_then(|r| r.get("places")?.get("desktop"))
                .and_then(Value::as_str);
            Some(Waiting {
                id,
                label: general_label(i),
                tier: i
                    .get("notice_words")
                    .and_then(|w| w.get("tier"))
                    .and_then(Value::as_str),
                approval: reach.is_some(),
                buttons: match here {
                    Some("allow") => Some(Buttons::AllowDecline),
                    Some("decline") => Some(Buttons::Decline),
                    _ => None,
                },
            })
        })
        .collect()
}

impl ApprovalNotices {
    /// [`look`](Self::look) at the time it is now.
    pub fn look_now(&mut self, inbox: &Value, level: Level, hq_in_front: bool) -> Round {
        self.look(inbox, level, hq_in_front, Utc::now())
    }

    /// One look at the inbox. `hq_in_front` is true while HQ's own window has the keyboard: the owner is
    /// looking at it, so nothing is said and what is new is said later if it still waits.
    pub fn look(
        &mut self,
        inbox: &Value,
        level: Level,
        hq_in_front: bool,
        now: DateTime<Utc>,
    ) -> Round {
        let all_pending: HashSet<&str> = inbox
            .get("notifications")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter(|i| pending(i))
                    .filter_map(|i| i.get("id").and_then(Value::as_str))
                    .collect()
            })
            .unwrap_or_default();
        // Answered somewhere (the phone, the banner, the bar): drop it, and take its notice away once no waiting approval is left on it.
        let before: HashSet<String> = self.up.values().cloned().collect();
        self.up
            .retain(|item, _| all_pending.contains(item.as_str()));
        let after: HashSet<&String> = self.up.values().collect();
        let mut round = Round {
            notices: Vec::new(),
            settled: before
                .iter()
                .filter(|n| !after.contains(n))
                .cloned()
                .collect(),
            buttons: Vec::new(),
        };
        round.settled.sort();
        if level == Level::Off || hq_in_front {
            return round;
        }
        let fresh: Vec<Waiting<'_>> = waiting(inbox, now)
            .into_iter()
            .filter(|w| !self.up.contains_key(w.id))
            .collect();
        if fresh.is_empty() {
            return round;
        }
        if fresh.len() <= SEPARATE {
            for w in &fresh {
                let id = format!("approval:{}", w.id);
                self.up.insert(w.id.to_string(), id.clone());
                if let Some(buttons) = w.buttons {
                    round.buttons.push((id.clone(), buttons));
                }
                round.notices.push(Notice {
                    title: w.label.clone(),
                    body: match (w.approval, w.tier) {
                        (true, Some(t)) => format!("Needs your OK \u{b7} {}", tier_words(t)),
                        (true, None) => "Open HQ to see it".to_string(),
                        (false, _) => word("hub_wait_open"),
                    },
                    pane: Some(format!("{ONE_PREFIX}{}", w.id)),
                    id,
                });
            }
        } else {
            let id = format!("approval:group:{}", fresh[0].id);
            for w in &fresh {
                self.up.insert(w.id.to_string(), id.clone());
            }
            let title = if fresh.iter().all(|w| w.approval) {
                format!("{} requests need your OK", fresh.len())
            } else {
                word("hub_wait_many").replace("{count}", &fresh.len().to_string())
            };
            round.notices.push(Notice {
                title,
                body: "Open HQ to answer".to_string(),
                pane: Some(INBOX_PANE.to_string()),
                id,
            });
        }
        round
    }
}

#[cfg(test)]
mod tests;
