//! The two questions a brief raises by itself, so the answer is one tap on a phone: put the idle
//! work away (morning), and start the night's work (evening). Model-free: the words are fixed here
//! and the only facts in them are counts.
//!
//! Each is an ordinary `owner-ask` card (`hq_db::owner_asks`), one per kind per day, with no parked
//! call behind it. What an answer does is decided by the key (`brief-ask:<kind>:<day>[:ids]`) in
//! `hq-web/src/brief_asks.rs`; nothing here runs on an answer. An answer to the night ask starts
//! nothing by itself either: it hands the app the one kickoff sentence, and the chat's own card and
//! the owner's Allow start the work.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use hq_core::ask::AskSpec;
use hq_core::briefs::{self, Slot};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::owner_asks::{self, Ask};
use serde_json::json;

pub const KEY_PREFIX: &str = "brief-ask:";
pub const PARK: &str = "park";
pub const NIGHT: &str = "night";
/// The scope a brief's own ask carries; it belongs to no chat.
pub const SCOPE: &str = "brief";
const LIFE_HOURS: i64 = 20;

/// The key for one kind on one day. `ids` ride in the key so an answer needs no second lookup;
/// the kickoff check refuses anything that is not a plain id.
pub fn key(kind: &str, day: &str, ids: &[String]) -> String {
    if ids.is_empty() {
        format!("{KEY_PREFIX}{kind}:{day}")
    } else {
        format!("{KEY_PREFIX}{kind}:{day}:{}", ids.join(","))
    }
}

/// `(kind, ids)` of a brief ask's key, or `None` for any other key.
pub fn parse_key(key: &str) -> Option<(&str, Vec<String>)> {
    let rest = key.strip_prefix(KEY_PREFIX)?;
    let mut parts = rest.splitn(3, ':');
    let kind = parts.next()?;
    let _day = parts.next()?;
    let ids = parts
        .next()
        .map(|s| s.split(',').map(str::to_string).collect())
        .unwrap_or_default();
    Some((kind, ids))
}

fn spec(args: serde_json::Value) -> Result<AskSpec> {
    AskSpec::parse(&args).map_err(|e| anyhow::anyhow!(e))
}

/// "Put away N idle tasks?" Reversible, so the lowest tier.
pub fn park_spec(count: usize) -> Result<AskSpec> {
    spec(json!({
        "title": format!("Put {count} idle tasks away?"),
        "context": format!(
            "{count} tasks have said in progress for two weeks with nobody on them. Putting them away moves them back to to do. Nothing is deleted."
        ),
        "urgency": "whenever",
        "risk": "R0",
        "questions": [{
            "id": "park",
            "header": "Idle tasks",
            "question": format!("Move {count} idle tasks back to to do?"),
            "options": [
                {"id": "park", "label": format!("Put all {count} away"), "recommended": true},
                {"id": "later", "label": "Not now"},
            ],
        }],
    }))
}

/// "Start tonight's work?" It starts nothing by itself.
pub fn night_spec(count: usize) -> Result<AskSpec> {
    let tasks = if count == 1 { "task" } else { "tasks" };
    spec(json!({
        "title": format!("Start {count} {tasks} for tonight?"),
        "context": "HQ would ask for one charter that runs until 07:00. You still confirm that card yourself.",
        "urgency": "today",
        "risk": "R1",
        "questions": [{
            "id": "night",
            "header": "Tonight",
            "question": format!("Start {count} ready {tasks} overnight?"),
            "options": [
                {"id": "go", "label": "Start until 07:00", "recommended": true},
                {"id": "rest", "label": "Rest tonight"},
            ],
        }],
    }))
}

/// How long the night ask stands: until a start would be refused as too late
/// ([`briefs::overnight_minutes`]), so the morning does not open on last night's question.
fn night_life(db: &Database, now: DateTime<Utc>) -> Duration {
    let (_, minute) = super::local_clock(db, now);
    briefs::overnight_minutes(Slot::Evening, minute)
        .map_or(Duration::hours(LIFE_HOURS), |to_seven| {
            Duration::minutes((to_seven - briefs::OVERNIGHT_MIN_MINUTES).max(1))
        })
}

/// Raises the card once for that key. `Ok(false)` when it was raised before today.
pub fn raise(
    db: &Database,
    key: String,
    spec: &AskSpec,
    now: DateTime<Utc>,
    life: Duration,
) -> Result<bool> {
    if owner_asks::get_by_key(db, &key)?.is_some() {
        return Ok(false);
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let expires = now + life;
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
        id,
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

/// Raises what a freshly built brief earns: the idle-work ask on a morning brief that carries the
/// Park all row, and the night ask on an evening brief that offers starts. Failures are logged.
pub fn raise_for(
    db: &Database,
    slot: Slot,
    day: &str,
    stale: usize,
    startable: &[String],
    now: DateTime<Utc>,
) {
    let result = match slot {
        Slot::Morning if stale >= hq_core::briefs::STALE_PARK_MIN => {
            let life = Duration::hours(LIFE_HOURS);
            park_spec(stale).and_then(|s| raise(db, key(PARK, day, &[]), &s, now, life))
        }
        Slot::Evening if !startable.is_empty() => {
            let life = night_life(db, now);
            night_spec(startable.len())
                .and_then(|s| raise(db, key(NIGHT, day, startable), &s, now, life))
        }
        _ => return,
    };
    if let Err(e) = result {
        tracing::warn!(error = %e, "briefs: the brief's question could not be raised");
    }
}

#[cfg(test)]
mod tests;
