//! `hq_presence`: one small read-only reply saying whether HQ is busy and which helpers it has
//! at work, for a screen that polls every few seconds.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, SecondsFormat, Utc};
use hq_core::presence::{Activity, Snapshot, Turns};
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as sessions, HarnessSessionRow};
use hq_db::subagent_runs::{self as runs, RunRow};
use hq_db::tasks as t;
use serde::Serialize;
use serde_json::{Value, json};

use crate::registry::HqTool;

/// How long an ended helper stays listed.
const ENDED_WINDOW_SECS: i64 = 120;
/// A session with no turn seen yet counts as queued for this long.
const NEW_SESSION_SECS: i64 = 120;
const MAX_HELPERS: usize = 40;
const MAX_TITLE_CHARS: usize = 90;
/// Dedup key prefixes of the requests only the owner can answer.
const APPROVAL_PREFIXES: &[&str] = &["owner-approval:", "connector:"];
const STORED_TIME: &str = "%Y-%m-%d %H:%M:%S";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Hash)]
#[serde(rename_all = "snake_case")]
enum State {
    Working,
    Blocked,
    Queued,
    Failed,
    Done,
}

#[derive(Debug, Serialize)]
struct Helper {
    id: String,
    kind: &'static str,
    harness: Option<String>,
    role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    state: State,
    started_at: Option<String>,
    ended_at: Option<String>,
    parent_id: Option<String>,
}

fn instant(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn from_unix(secs: i64) -> Option<String> {
    DateTime::from_timestamp(secs, 0).map(instant)
}

fn stored(text: &str) -> Option<DateTime<Utc>> {
    NaiveDateTime::parse_from_str(text, STORED_TIME)
        .ok()
        .map(|t| t.and_utc())
}

fn title_of(text: &str) -> Option<String> {
    let first = text.lines().next().unwrap_or_default().trim();
    (!first.is_empty()).then(|| first.chars().take(MAX_TITLE_CHARS).collect())
}

fn run_state(run: &RunRow) -> State {
    if run.settled_at.is_some() {
        return match run.exec_status.as_str() {
            runs::EXEC_COMPLETED | runs::EXEC_CANCELLED => State::Done,
            _ => State::Failed,
        };
    }
    match run.exec_status.as_str() {
        runs::EXEC_QUEUED => State::Queued,
        runs::EXEC_BLOCKED => State::Blocked,
        _ => State::Working,
    }
}

fn from_run(run: RunRow, titles: bool) -> Helper {
    Helper {
        state: run_state(&run),
        title: titles.then(|| title_of(&run.goal)).flatten(),
        id: run.run_id,
        kind: "subagent",
        harness: None,
        role: run.role,
        started_at: from_unix(run.started_at),
        ended_at: run.settled_at.and_then(from_unix),
        parent_id: run.parent_run_id,
    }
}

/// `None` for a session that is only waiting around: nothing to show.
fn session_state(
    row: &HarnessSessionRow,
    finished: Option<&str>,
    now: DateTime<Utc>,
) -> Option<(State, Option<String>)> {
    if row.status != sessions::STATUS_RUNNING {
        let state = match row.status.as_str() {
            sessions::STATUS_ORPHANED => State::Failed,
            _ => State::Done,
        };
        return Some((state, Some(row.updated_at.clone())));
    }
    let new = stored(&row.created_at).is_some_and(|at| (now - at).num_seconds() < NEW_SESSION_SECS);
    match row.last_agent_status.as_deref() {
        Some("working") => Some((State::Working, None)),
        Some("blocked") => Some((State::Blocked, None)),
        _ => match finished {
            Some(at) => Some((State::Done, Some(at.to_string()))),
            None => new.then_some((State::Queued, None)),
        },
    }
}

fn from_session(
    row: HarnessSessionRow,
    finished: Option<String>,
    titles: bool,
    now: DateTime<Utc>,
) -> Option<Helper> {
    let (state, ended) = session_state(&row, finished.as_deref(), now)?;
    let heading = row.goal.as_deref().unwrap_or(&row.label);
    Some(Helper {
        title: titles.then(|| title_of(heading)).flatten(),
        id: row.id,
        kind: "session",
        harness: Some(row.harness),
        role: row.purpose,
        state,
        started_at: stored(&row.created_at).map(instant),
        ended_at: ended.as_deref().and_then(stored).map(instant),
        parent_id: row.parent_session_id,
    })
}

fn helpers(db: &Database, titles: bool, now: DateTime<Utc>) -> Result<Vec<Helper>> {
    let since = now.timestamp() - ENDED_WINDOW_SECS;
    let (run_rows, session_rows) = db.with_conn(|c| {
        Ok((
            runs::list_open_or_settled_since(c, since)?,
            sessions::list_started_by_hq(c, ENDED_WINDOW_SECS)?,
        ))
    })?;
    let mut all: Vec<Helper> = run_rows
        .into_iter()
        .map(|r| from_run(r, titles))
        .chain(
            session_rows
                .into_iter()
                .filter_map(|(row, finished)| from_session(row, finished, titles, now)),
        )
        .collect();
    // Live helpers first, so a cut drops the ended ones.
    all.sort_by_key(|h| h.state);
    Ok(all)
}

fn done_since(db: &Database, since: &str) -> Result<i64> {
    let filter = t::TaskFilter {
        status: Some(t::STATUS_COMPLETE.to_string()),
        updated_since: Some(t::normalize_since(since)?),
        ..Default::default()
    };
    db.with_conn(|c| t::count_tasks(c, &filter))
}

fn approval_waiting(db: &Database) -> Result<bool> {
    for prefix in APPROVAL_PREFIXES {
        if hq_db::value_items::count_waiting_with_prefix(db, prefix)? > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn turn_value(snapshot: Option<Snapshot>, waiting: bool) -> Value {
    let activity = match snapshot {
        _ if waiting => Some(Activity::WaitingApproval),
        Some(s) => Some(s.activity),
        None => None,
    };
    json!({
        "active": snapshot.is_some(),
        "since": snapshot.map(|s| instant(s.since)),
        "activity": activity,
    })
}

pub struct PresenceTool {
    db: Arc<Database>,
    turns: Turns,
}

impl PresenceTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self {
            db,
            turns: Turns::global().clone(),
        }
    }

    fn reply(&self, args: &Value, now: DateTime<Utc>) -> Result<Value> {
        let titles = args.get("title").and_then(Value::as_bool).unwrap_or(false);
        let midnight = now.format("%Y-%m-%d 00:00:00").to_string();
        let since = args
            .get("since")
            .and_then(Value::as_str)
            .unwrap_or(&midnight);
        let mut listed = helpers(&self.db, titles, now)?;
        let omitted = listed.len().saturating_sub(MAX_HELPERS);
        listed.truncate(MAX_HELPERS);
        let mut body = json!({
            "turn": turn_value(self.turns.snapshot(), approval_waiting(&self.db)?),
            "helpers": listed,
            "helpers_omitted": omitted,
            "done_today": done_since(&self.db, since)?,
        });
        let mut hasher = DefaultHasher::new();
        body.to_string().hash(&mut hasher);
        body["cursor"] = json!(format!("{:016x}", hasher.finish()));
        body["as_of"] = json!(instant(now));
        Ok(body)
    }
}

#[async_trait]
impl HqTool for PresenceTool {
    fn name(&self) -> &str {
        "hq_presence"
    }
    fn description(&self) -> &str {
        "Whether HQ is busy with a chat turn and what kind of thing it is doing, the helpers it has at work (sub-agent runs and sessions HQ started, ended ones for two minutes) and how many tasks were completed. Small and cheap to poll. Turns are seen only by the process that runs them (the web app or daemon), not by a separate stdio server."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "since": { "type": "string", "description": "Count tasks completed since this time, such as the caller's midnight in RFC 3339. Default: midnight UTC." },
                "title": { "type": "boolean", "description": "Also return each helper's one-line title (at most 90 characters). Default false." }
            }
        })
    }
    fn category(&self) -> &str {
        "agents"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        self.reply(&args, Utc::now())
    }
}

#[cfg(test)]
mod tests;
