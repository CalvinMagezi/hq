//! What is holding a running goal up right now, one line for each step or part: what is wrong,
//! what happens next, and whether that is on the owner. Read off the goal's own record, so it
//! costs no model call. The goal page, `goal_get` and the chat report all say the same thing.

use anyhow::Result;
use hq_core::goal::MAX_SEND_BACKS;
use hq_db::Database;
use hq_db::goals::{self, Goal, GoalTask};
use hq_db::tasks as t;
use rusqlite::Connection;
use serde::Serialize;

use super::report::{clip, plain, titled};

/// A start that failed this long ago or less still says why nothing is on the step. The same
/// failure is written down once an hour.
const START_FAIL_FRESH_SECS: i64 = 5400;
const WHY_CHARS: usize = 220;
const TITLE_CHARS: usize = 80;
const MAX_BLOCKERS: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Blocker {
    /// The step's title, or "Part N" for a check of a whole part.
    pub step: String,
    pub why: String,
    /// What happens from here, or what the owner can do.
    pub next: String,
    /// Whether it waits on the owner doing something.
    pub you: bool,
}

/// The reason HQ wrote for itself, as said to a person: no session ids, no task ids.
fn said(text: &str, tasks: &[GoalTask]) -> String {
    let mut out = plain(text);
    if let Some((before, rest)) = out.split_once("session `")
        && let Some((_, after)) = rest.split_once("` (")
        && let Some((agent, tail)) = after.split_once(") ")
    {
        out = format!("{before}the {agent} helper {tail}");
    }
    let out = clip(&titled(&out, tasks), WHY_CHARS);
    let mut chars = out.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// A blocker for something that failed on a computer or elsewhere and is tried again.
fn retried(step: String, why: String, retry: &str) -> Blocker {
    let away = why.contains("can't be reached") || why.contains("unreachable");
    let next = match away {
        true => format!("Wake that computer and keep it online. {retry}"),
        false => retry.to_string(),
    };
    Blocker {
        step,
        why,
        next,
        you: away,
    }
}

/// What is holding `goal` up. Empty when it is not running or nothing is in the way.
pub fn of(db: &Database, goal: &Goal, now: i64) -> Result<Vec<Blocker>> {
    let asked = super::has_open_card(db, &goal.id, "blocked", now)?;
    db.with_conn(|c| read(c, goal, asked, now))
}

/// [`of`] on a connection already held. `asked` says whether the goal's card about a stuck step
/// is waiting.
pub(super) fn read(c: &Connection, goal: &Goal, asked: bool, now: i64) -> Result<Vec<Blocker>> {
    if !goal.state.is_running() {
        return Ok(Vec::new());
    }
    let tasks = goals::tasks(c, &goal.id)?;
    let helpers = goals::helpers(c, &goal.id)?;
    let events = goals::events(c, &goal.id, 300)?;
    let mut out = Vec::new();
    for task in tasks
        .iter()
        .filter(|t| !t.dropped && t.verified_at.is_none())
    {
        if helpers.iter().any(|h| h.task_id == task.task_id) {
            continue;
        }
        let step = clip(&task.title, TITLE_CHARS);
        let mine = format!("{}: ", task.display_id);
        let last = |kinds: &[&str]| {
            events
                .iter()
                .find(|e| kinds.contains(&e.kind.as_str()) && e.text.starts_with(&mine))
        };
        if task.status == t::STATUS_BLOCKED {
            let why = t::get_task(c, &task.task_id)?
                .and_then(|full| full.blocked_reason)
                .unwrap_or_else(|| "it is stuck".into());
            let next = match asked {
                true => "Answer the card for this goal.",
                false => "HQ tries another way.",
            };
            out.push(Blocker {
                step,
                why: said(&why, &tasks),
                next: next.into(),
                you: asked,
            });
            continue;
        }
        if task.status != t::STATUS_TO_DO {
            continue;
        }
        let failed = last(&["not_started", "working"])
            .filter(|e| e.kind == "not_started" && now - e.at < START_FAIL_FRESH_SECS);
        if let Some(event) = failed {
            let why = said(event.text.trim_start_matches(&mine), &tasks);
            out.push(retried(
                step,
                format!("No helper could start. {why}"),
                "HQ keeps trying every minute.",
            ));
            continue;
        }
        if task.send_backs > 0
            && task.send_backs < MAX_SEND_BACKS
            && let Some(event) = last(&["sent_back"])
        {
            let why = said(event.text.trim_start_matches(&mine), &tasks);
            out.push(Blocker {
                step,
                why: format!("Its check did not pass. {why}"),
                next: "HQ gives it to a helper again to show what is missing.".into(),
                you: false,
            });
        }
    }
    for line in goals::lines(c, &goal.id)? {
        if line.passed {
            continue;
        }
        let step = format!("Part {}", line.line);
        if line.paused {
            let why = format!("HQ could not check it. {}", said(&line.detail, &tasks));
            out.push(retried(step, why, "HQ tries again later."));
            continue;
        }
        // Every step of it passed and it is still not met: say what the judge missed.
        let mut steps = tasks
            .iter()
            .filter(|t| t.line == line.line && !t.dropped)
            .peekable();
        if line.checked_at.is_some()
            && !line.detail.is_empty()
            && steps.peek().is_some()
            && steps.all(|t| t.verified_at.is_some())
        {
            out.push(Blocker {
                step,
                why: said(&line.detail, &tasks),
                next: "HQ plans the next step for it.".into(),
                you: false,
            });
        }
    }
    // What waits on the owner first, so a long list never cuts it off.
    out.sort_by_key(|b| !b.you);
    out.truncate(MAX_BLOCKERS);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_said_without_session_ids() {
        assert_eq!(
            said(
                "session `hs-a1` (cursor) stopped because it ran into a usage or rate limit",
                &[]
            ),
            "The cursor helper stopped because it ran into a usage or rate limit"
        );
        assert_eq!(said("the key is missing.", &[]), "The key is missing");
    }

    #[test]
    fn a_computer_that_is_away_is_the_owners_to_wake() {
        let away = retried("A".into(), "box can't be reached".into(), "Later.");
        assert!(away.you);
        assert!(away.next.starts_with("Wake that computer"));
        let other = retried("A".into(), "no such folder".into(), "Later.");
        assert_eq!((other.you, other.next.as_str()), (false, "Later."));
    }
}
