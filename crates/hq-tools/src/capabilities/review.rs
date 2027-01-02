//! The last 30 days, capability by capability: what is used, what was tried and did not work,
//! what was never tried and what stands in the way. Worked out on the device from the owner's own
//! call records (`docs/security/ADOPTION_DATA.md`), with no model.
//!
//! It only says what the records show. A successful call is not proof that the result was good,
//! and use on a screen or in a terminal leaves no call record at all. Where the records cannot
//! tell, the capability is listed as unclear instead of unused.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use hq_db::adoption::{
    CallCoverage, CallOutcome, DAY_SECS, NO_OUTCOME, call_coverage, owner_call_outcomes,
    owner_tool_use,
};
use rusqlite::Connection;

use super::usage::{self, Recorded};
use super::{Blocked, Offer, Use};

/// The window the review reads.
pub const REVIEW_DAYS: i64 = 30;

/// What the records show about one capability, most used first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Worked on two or more days.
    Repeated,
    /// Worked on one day, however many times.
    OneDay,
    /// Called, and never got anywhere.
    Unsuccessful,
    /// Something happened that may or may not have been this.
    Unclear,
    NotTried,
    /// Cannot be used on this install as it is.
    Unavailable,
}

impl State {
    pub const ALL: [State; 6] = [
        State::Repeated,
        State::OneDay,
        State::Unsuccessful,
        State::Unclear,
        State::NotTried,
        State::Unavailable,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            State::Repeated => "used_repeatedly",
            State::OneDay => "used_one_day",
            State::Unsuccessful => "unsuccessful",
            State::Unclear => "unclear",
            State::NotTried => "not_tried",
            State::Unavailable => "unavailable",
        }
    }

    pub fn says(self) -> &'static str {
        match self {
            State::Repeated => "Used on two or more days",
            State::OneDay => "Used on one day",
            State::Unsuccessful => "Tried, did not work",
            State::Unclear => "Cannot tell",
            State::NotTried => "Not tried",
            State::Unavailable => "Not available here",
        }
    }
}

/// What stands between the person and the capability, as far as the records show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocker {
    /// No suggestion in a chat can name it.
    Discoverability,
    Setup,
    /// Calls failed.
    Quality,
    /// A limit or a choice: refused, held, hidden, offered and passed over, or not part of this
    /// install.
    Boundary,
    Unknown,
}

impl Blocker {
    pub fn as_str(self) -> &'static str {
        match self {
            Blocker::Discoverability => "discoverability",
            Blocker::Setup => "setup",
            Blocker::Quality => "quality",
            Blocker::Boundary => "boundary",
            Blocker::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub says: String,
    pub state: State,
    pub blocker: Option<Blocker>,
    /// Why, in the owner's words.
    pub note: Option<String>,
    /// Days in the window on which it worked.
    pub days_used: usize,
    /// It worked before the window and not in it.
    pub used_before: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    pub days: i64,
    pub coverage: CallCoverage,
    pub items: Vec<Item>,
}

impl Review {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "days": self.days,
            "recorded_days": self.coverage.recorded_days,
            "owner_calls": self.coverage.owner_calls,
            "other_calls": self.coverage.other_calls,
            "items": self.items.iter().map(|i| serde_json::json!({
                "id": i.id, "capability": i.says, "state": i.state.as_str(),
                "blocker": i.blocker.map(Blocker::as_str), "note": i.note,
                "days_used": i.days_used, "used_before": i.used_before,
            })).collect::<Vec<_>>(),
        })
    }
}

/// What HQ did about one capability on its own in the window.
#[derive(Debug, Clone, Copy, Default)]
struct Raised {
    offered: usize,
    hidden: bool,
}

struct Verdict {
    state: State,
    blocker: Option<Blocker>,
    note: Option<String>,
}

fn verdict(state: State, blocker: Option<Blocker>, note: impl Into<Option<String>>) -> Verdict {
    Verdict {
        state,
        blocker,
        note: note.into(),
    }
}

fn say(text: &str) -> Option<String> {
    Some(text.to_string())
}

/// The calls that are surely a try at this capability that got nowhere. A failed call of a tool
/// that serves several capabilities carries no tag, so it is nobody's in particular.
fn failed_tries<'a>(
    offer: &Offer,
    calls: &'a [CallOutcome],
    served: &BTreeMap<&str, usize>,
) -> Vec<&'a CallOutcome> {
    calls
        .iter()
        .filter(|c| {
            offer
                .counted
                .iter()
                .any(|entry| match entry.split_once('=') {
                    None => {
                        *entry == c.tool
                            && (!c.success || c.operation.as_deref() == Some(NO_OUTCOME))
                    }
                    Some((tool, _)) => tool == c.tool && !c.success && served.get(tool) == Some(&1),
                })
        })
        .collect()
}

/// Why the tries got nowhere. A fault in HQ outranks a missing service, which outranks a no.
fn why_failed(tries: &[&CallOutcome]) -> Verdict {
    let class = |c: &&CallOutcome| c.error_class.clone().unwrap_or_default();
    let stopped = ["refused", "denied", "cancelled", ""];
    let (blocker, note) = if tries
        .iter()
        .any(|c| !c.success && !stopped.contains(&class(c).as_str()) && class(c) != "unavailable")
    {
        (Blocker::Quality, "the calls failed")
    } else if tries.iter().any(|c| class(c) == "unavailable") {
        (Blocker::Setup, "a service it needs did not answer")
    } else {
        (Blocker::Boundary, "held for you, refused or stopped")
    };
    verdict(State::Unsuccessful, Some(blocker), say(note))
}

fn judge(
    offer: &Offer,
    calls: &[CallOutcome],
    served: &BTreeMap<&str, usize>,
    days_used: usize,
    raised: Raised,
) -> Verdict {
    let tries = failed_tries(offer, calls, served);
    if days_used >= 2 {
        return verdict(State::Repeated, None, None);
    }
    if days_used == 1 {
        let blocker = match tries.iter().any(|c| !c.success) {
            true => Blocker::Quality,
            false => Blocker::Unknown,
        };
        return verdict(State::OneDay, Some(blocker), None);
    }
    match offer.blocked_by {
        Some(Blocked::Setup) => {
            return verdict(
                State::Unavailable,
                Some(Blocker::Setup),
                say("something has to be set up first"),
            );
        }
        Some(Blocked::NotHere) => {
            return verdict(
                State::Unavailable,
                Some(Blocker::Boundary),
                say("not part of this install"),
            );
        }
        None => {}
    }
    if !tries.is_empty() {
        return why_failed(&tries);
    }
    // Something was done with one of its tools that the records cannot put a name to.
    let touched = calls.iter().any(|c| {
        offer.counted.iter().any(|entry| {
            entry.split_once('=').is_some_and(|(tool, _)| {
                tool == c.tool
                    && (!c.success
                        || c.operation.is_none()
                        || c.operation.as_deref() == Some(NO_OUTCOME))
            })
        })
    });
    if touched {
        return verdict(
            State::Unclear,
            Some(Blocker::Unknown),
            say("a call may or may not have been this"),
        );
    }
    if raised.hidden {
        return verdict(
            State::NotTried,
            Some(Blocker::Boundary),
            say("you asked HQ not to offer it"),
        );
    }
    if raised.offered > 0 {
        let times = if raised.offered == 1 { "time" } else { "times" };
        return verdict(
            State::NotTried,
            Some(Blocker::Boundary),
            format!("offered {} {times}, not taken", raised.offered),
        );
    }
    // Some are left unoffered on purpose, as what any assistant does without being asked.
    if offer.offer && !offer.raised {
        return verdict(
            State::NotTried,
            Some(Blocker::Discoverability),
            say("no suggestion in a chat ever names it"),
        );
    }
    verdict(State::NotTried, Some(Blocker::Unknown), None)
}

/// The review of the [`REVIEW_DAYS`] before `now`. `offers` is the resolved catalog.
pub fn review(conn: &Connection, now: i64, offers: &[Offer]) -> Result<Review> {
    let from = now - REVIEW_DAYS * DAY_SECS;
    let calls = owner_call_outcomes(conn, from, now + 1)?;
    let ever: Vec<Recorded> = owner_tool_use(conn, 0, now + 1)?
        .into_iter()
        .map(|u| (u.tool, u.operation))
        .collect();

    let mut served: BTreeMap<&str, usize> = BTreeMap::new();
    for offer in offers {
        let tools: BTreeSet<&str> = offer
            .counted
            .iter()
            .map(|e| e.split_once('=').map_or(e.as_str(), |(tool, _)| tool))
            .collect();
        for tool in tools {
            *served.entry(tool).or_default() += 1;
        }
    }

    let hidden = hq_db::offers::muted(conn, now)?;
    let mut offered: BTreeMap<String, usize> = BTreeMap::new();
    for stats in hq_db::offers::stats(conn, from, now + 1)? {
        let id = hq_db::offers::canonical(&stats.offer).to_string();
        *offered.entry(id).or_default() += stats.shown;
    }

    let items = offers
        .iter()
        .map(|offer| {
            let days_used = calls
                .iter()
                .filter(|c| {
                    c.success
                        && c.operation.as_deref() != Some(NO_OUTCOME)
                        && usage::counts(&offer.counted, &c.tool, c.operation.as_deref())
                })
                .map(|c| c.day)
                .collect::<BTreeSet<_>>()
                .len();
            let raised = Raised {
                offered: offered.get(&offer.id).copied().unwrap_or(0),
                hidden: hidden.contains(&offer.id),
            };
            let v = judge(offer, &calls, &served, days_used, raised);
            Item {
                id: offer.id.clone(),
                says: offer.says.clone(),
                state: v.state,
                blocker: v.blocker,
                note: v.note,
                days_used,
                used_before: days_used == 0 && usage::of(&offer.counted, &ever) == Use::Used,
            }
        })
        .collect();
    Ok(Review {
        days: REVIEW_DAYS,
        coverage: call_coverage(conn, now, REVIEW_DAYS)?,
        items,
    })
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
