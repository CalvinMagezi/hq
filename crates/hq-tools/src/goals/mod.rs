//! Goals: the owner says what they are trying to achieve, HQ plans and hands out the work and
//! stops when the goal is met (`docs/GOALS.md`).
//!
//! - [`tools`]: `goal_propose`, `goal_control`, `goal_list`, `goal_get`, `goal_post`.
//! - [`answers`]: what the owner's taps on a goal's cards do. Only they start or widen a goal.
//! - [`file`]: the only writer that puts a task in a goal.
//! - [`checks`]: how evidence and done lines are tested.
//! - [`recall`]: what the notes already answer, before a stuck card asks.
//! - [`pass`]: the loop: check what was handed in, stop when met, plan and hand out.
//! - [`report`]: what the owner is told in chat about a goal, in HQ's own words, with no model.

pub mod answers;
pub mod blockers;
pub mod checks;
pub mod crew;
pub mod file;
pub mod note;
pub mod pass;
pub mod plan;
pub mod reach;
pub mod recall;
pub mod report;
pub mod review;
pub mod tools;
pub mod view;
pub mod weekly;

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use hq_core::ask::AskSpec;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::goals::Goal;
use hq_db::owner_asks::{self, Ask};

pub use tools::create_goal_tools;

pub const KEY_PREFIX: &str = "goal-ask:";
/// The scope a goal's own card carries; it belongs to no chat.
pub const SCOPE: &str = "goal";
pub use hq_db::goals::charter_scope;
/// How long a card waits. No answer is a no.
const CARD_DAYS: i64 = 14;

/// The card key for one kind of question about one version of a goal. `extra` tells two cards of
/// one kind apart (a task, a day).
pub fn key(kind: &str, goal: &Goal, extra: &str) -> String {
    let base = format!("{KEY_PREFIX}{kind}:{}:{}", goal.id, goal.version);
    if extra.is_empty() {
        base
    } else {
        format!("{base}:{extra}")
    }
}

/// `(kind, goal id, version, extra)` of a goal card's key.
pub fn parse_key(key: &str) -> Option<(&str, &str, i64, &str)> {
    // A card raised again for the same thing ends in `-` and the second it was raised.
    let key = match key.rsplit_once('-') {
        Some((head, at)) if at.len() == 10 && at.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => key,
    };
    let mut parts = key.strip_prefix(KEY_PREFIX)?.splitn(4, ':');
    let kind = parts.next()?;
    let goal = parts.next()?;
    let version = parts.next()?.parse().ok()?;
    Some((kind, goal, version, parts.next().unwrap_or_default()))
}

/// The owner's own words about a goal: what they told it to do differently, then what they answered
/// on its cards. Helpers, the planner and the checker all read these.
pub fn owner_said(db: &Database, goal: &Goal) -> Result<Vec<String>> {
    let mut out = goal.spec.steering.clone();
    out.extend(
        db.with_conn(|c| hq_db::goals::latest_of_kind(c, &goal.id, "unblocked", DECISIONS_SHOWN))?,
    );
    Ok(out)
}

/// How many of the owner's answers go to helpers, the planner and the checker.
const DECISIONS_SHOWN: usize = 8;

/// Puts one card in front of the owner, once per key. `Ok(false)` when it was raised before.
pub fn raise(db: &Database, key: String, spec: &AskSpec, now: DateTime<Utc>) -> Result<bool> {
    if owner_asks::get_by_key(db, &key)?.is_some() {
        return Ok(false);
    }
    let expires = now + Duration::days(CARD_DAYS);
    let mut item = ValueItem::new(
        "owner-ask",
        ValueKind::ActionNeeded,
        spec.title.clone(),
        spec.context.clone(),
    )
    .with_dedup_key(key.clone())
    .owner_only(true);
    item.expires_at = Some(expires);
    let ask = Ask {
        id: uuid::Uuid::new_v4().simple().to_string(),
        scope: SCOPE.to_string(),
        dedup_key: key,
        item_id: Some(item.id.clone()),
        title: spec.title.clone(),
        context: spec.context.clone(),
        urgency: spec.urgency.as_str().to_string(),
        risk: spec.risk.as_str().to_string(),
        task_id: None,
        initiative_id: None,
        confidence: None,
        questions_json: serde_json::to_string(&spec.questions)?,
        default_after_json: None,
        answers_json: None,
        snoozed_until: None,
        created_at: now.timestamp(),
        answered_at: None,
        expires_at: expires.timestamp(),
    };
    owner_asks::insert(db, &ask)?;
    hq_db::value_items::insert(db, &item)?;
    Ok(true)
}

/// Questions waiting on the owner, from goals and everything else.
pub fn waiting_on_owner(db: &Database, now: i64) -> Result<usize> {
    Ok(db.with_conn(|c| owner_asks::waiting(c, now))?.len())
}

/// Whether a goal has a card of one kind waiting now.
pub fn has_open_card(db: &Database, goal_id: &str, kind: &str, now: i64) -> Result<bool> {
    let waiting = db.with_conn(|c| owner_asks::waiting(c, now))?;
    Ok(waiting
        .iter()
        .any(|w| parse_key(&w.ask.dedup_key).is_some_and(|(k, g, _, _)| k == kind && g == goal_id)))
}

/// Takes a goal's waiting cards out of the Inbox: those of one kind, or all of them. With
/// `keep_newest` the last one raised stays.
pub fn withdraw_cards(
    db: &Database,
    goal_id: &str,
    kind: Option<&str>,
    keep_newest: bool,
    now: i64,
) -> Result<()> {
    let mut mine = db.with_conn(|c| owner_asks::waiting(c, now))?;
    mine.retain(|w| {
        parse_key(&w.ask.dedup_key)
            .is_some_and(|(k, g, _, _)| g == goal_id && kind.is_none_or(|want| want == k))
    });
    if keep_newest {
        mine.pop();
    }
    for w in mine {
        hq_db::value_items::retire(db, &w.item_id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
