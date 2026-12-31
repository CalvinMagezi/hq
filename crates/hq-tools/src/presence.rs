//! `hq_presence`: one small read-only reply saying whether HQ is busy and which helpers it has
//! at work, for a screen that polls every few seconds.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, SecondsFormat, TimeDelta, Utc};
use hq_core::presence::{Activity, Recent, Snapshot, Turns};
use hq_core::redact::redact_secrets;
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as sessions, StartedByHq};
use hq_db::subagent_runs::{self as runs, RunRow};
use hq_db::tasks as t;
use serde::Serialize;
use serde_json::{Value, json};

use hq_tool_api::registry::HqTool;

/// How long an ended helper stays listed.
const ENDED_WINDOW_SECS: i64 = 120;
/// A session with no turn seen yet counts as queued for this long.
const NEW_SESSION_SECS: i64 = 120;
const MAX_HELPERS: usize = 40;
const MAX_TITLE_CHARS: usize = 90;
/// The last results kept for a poller, and how far back they are looked for.
const FINISHED_KEPT: usize = 3;
const FINISHED_WINDOW_SECS: i64 = 24 * 60 * 60;
const MAX_ACTION_CHARS: usize = 40;
const SHELL_TOOL: &str = "bash";
/// Programs whose second word names an action. Any other word after a program may be data.
const SUBCOMMAND_PROGRAMS: &[&str] = &[
    "git",
    "gh",
    "cargo",
    "npm",
    "bun",
    "pnpm",
    "docker",
    "kubectl",
    "terraform",
    "az",
    "brew",
];
/// Dedup key prefixes of the requests only the owner can answer, and what each is called.
const APPROVAL_PREFIXES: &[(&str, &str)] = &[
    ("owner-approval:", "approve an action"),
    ("connector:", "approve a connector"),
    ("merge-approval:", "approve a merge"),
    ("folder-grant:", "allow a folder"),
    ("sandbox-grant:", "allow more access"),
    ("publish-grant:", "allow publishing"),
    ("publish-workflows:", "allow a workflow push"),
];
/// A running session the supervisor has not reached for this long says nothing about now.
const SEEN_STALE_SECS: i64 = 300;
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
    /// A session's name and its folder's last part, so a poller needs no second call.
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd_name: Option<String>,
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

fn folder_of(cwd: &str) -> Option<String> {
    title_of(&Path::new(cwd).file_name()?.to_string_lossy())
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
        label: None,
        cwd_name: None,
        id: run.run_id,
        kind: "subagent",
        harness: None,
        role: run.role,
        started_at: from_unix(run.started_at),
        ended_at: run.settled_at.and_then(from_unix),
        parent_id: run.parent_run_id,
    }
}

fn exit_failed(detail: Option<&str>) -> bool {
    detail
        .and_then(|d| serde_json::from_str::<Value>(d).ok())
        .and_then(|d| d["exit_code"].as_i64())
        .is_some_and(|code| code != 0)
}

fn age_secs(text: &str, now: DateTime<Utc>) -> Option<i64> {
    stored(text).map(|at| (now - at).num_seconds())
}

fn ended_state(status: &str, kind: &str, detail: Option<&str>) -> State {
    let failed = status == sessions::STATUS_ORPHANED || (kind == "exited" && exit_failed(detail));
    if failed { State::Failed } else { State::Done }
}

/// The state and end time, or `None` for a session with nothing to show.
fn session_state(entry: &StartedByHq, now: DateTime<Utc>) -> Option<(State, Option<String>)> {
    let row = &entry.row;
    let ended = entry
        .ended
        .as_ref()
        .filter(|(at, ..)| age_secs(at, now).is_some_and(|a| a <= ENDED_WINDOW_SECS));
    if row.status != sessions::STATUS_RUNNING {
        let (at, kind, detail) = ended?;
        let state = ended_state(&row.status, kind, detail.as_deref());
        return Some((state, Some(at.clone())));
    }
    let new = age_secs(&row.created_at, now).is_some_and(|a| a < NEW_SESSION_SECS);
    let stale = match row.last_seen_at.as_deref() {
        Some(seen) => age_secs(seen, now).is_none_or(|a| a > SEEN_STALE_SECS),
        None => !new,
    };
    match row.last_agent_status.as_deref() {
        _ if stale => None,
        Some("working") => Some((State::Working, None)),
        Some("blocked") => Some((State::Blocked, None)),
        _ => match ended {
            Some((at, ..)) => Some((State::Done, Some(at.clone()))),
            None => new.then_some((State::Queued, None)),
        },
    }
}

fn from_session(entry: StartedByHq, titles: bool, now: DateTime<Utc>) -> Option<Helper> {
    let (state, ended) = session_state(&entry, now)?;
    let row = entry.row;
    let heading = row.goal.as_deref().unwrap_or(&row.label);
    Some(Helper {
        title: titles.then(|| title_of(heading)).flatten(),
        label: titles.then(|| title_of(&row.label)).flatten(),
        cwd_name: titles.then(|| folder_of(&row.cwd)).flatten(),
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
        // A run far past its deadline lost its owner and would otherwise stay listed.
        .filter(|r| r.liveness(now.timestamp()) != runs::Liveness::Hung)
        .map(|r| from_run(r, titles))
        .chain(
            session_rows
                .into_iter()
                .filter_map(|entry| from_session(entry, titles, now)),
        )
        .collect();
    // Live helpers first, so a cut drops the ended ones.
    all.sort_by_key(|h| h.state);
    Ok(all)
}

fn done_since(db: &Database, since: &str) -> Result<i64> {
    db.with_conn(|c| t::count_completed_since(c, since))
}

/// A word that can only name a program or an action: no paths, values or punctuation.
fn plain_word(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_lowercase())
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == '-' || c == '_')
}

/// The program a shell command runs and, for a few programs, its action. Never its arguments.
fn command_action(command: &str) -> Option<String> {
    let mut words = command.split_whitespace();
    let program = words.next()?.rsplit('/').next().filter(|w| plain_word(w))?;
    let action = words
        .next()
        .filter(|w| SUBCOMMAND_PROGRAMS.contains(&program) && plain_word(w));
    Some(match action {
        Some(action) => format!("{program} {action}"),
        None => program.to_string(),
    })
}

fn action_title(db: &Database, item_id: &str, fallback: &str) -> Result<String> {
    let line = match hq_db::owner_approvals::call_of(db, item_id)? {
        Some((tool, args, _)) if tool == SHELL_TOOL => {
            args["command"].as_str().and_then(command_action)
        }
        Some((tool, ..)) => Some(tool.replace('_', " ")),
        None => None,
    };
    let line = redact_secrets(line.as_deref().unwrap_or(fallback));
    Ok(line.chars().take(MAX_ACTION_CHARS).collect())
}

/// The request that has waited longest for the owner.
fn oldest_approval(db: &Database, titles: bool) -> Result<Option<Value>> {
    let mut waiting = Vec::new();
    for (prefix, name) in APPROVAL_PREFIXES {
        let oldest = hq_db::value_items::oldest_waiting_with_prefix(db, prefix)?;
        waiting.extend(oldest.map(|(at, id)| (at, id, *name)));
    }
    let Some((at, id, name)) = waiting.into_iter().min() else {
        return Ok(None);
    };
    let since = DateTime::parse_from_rfc3339(&at)
        .ok()
        .map(|t| instant(t.with_timezone(&Utc)));
    let mut approval = json!({ "inbox_id": id, "since": since });
    if titles {
        approval["title"] = json!(action_title(db, &id, name)?);
    }
    Ok(Some(approval))
}

#[derive(Debug, Serialize)]
struct Finished {
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    state: State,
    ended_at: String,
}

fn finished_run(run: &RunRow, titles: bool) -> Option<Finished> {
    Some(Finished {
        title: titles.then(|| title_of(&run.goal)).flatten(),
        state: run_state(run),
        ended_at: from_unix(run.settled_at?)?,
    })
}

fn finished_session(entry: &StartedByHq, titles: bool) -> Option<Finished> {
    let (at, kind, detail) = entry.ended.as_ref()?;
    let row = &entry.row;
    let busy = matches!(
        row.last_agent_status.as_deref(),
        Some("working" | "blocked")
    );
    if row.status == sessions::STATUS_RUNNING && busy {
        return None;
    }
    let heading = row.goal.as_deref().unwrap_or(&row.label);
    Some(Finished {
        title: titles.then(|| title_of(heading)).flatten(),
        state: ended_state(&row.status, kind, detail.as_deref()),
        ended_at: instant(stored(at)?),
    })
}

/// The latest results, newest first.
fn finished(db: &Database, titles: bool, now: DateTime<Utc>) -> Result<Vec<Finished>> {
    let since = now.timestamp() - FINISHED_WINDOW_SECS;
    let (run_rows, session_rows) = db.with_conn(|c| {
        Ok((
            runs::list_open_or_settled_since(c, since)?,
            sessions::list_started_by_hq(c, FINISHED_WINDOW_SECS)?,
        ))
    })?;
    let mut all: Vec<Finished> = run_rows
        .iter()
        .filter_map(|r| finished_run(r, titles))
        .chain(
            session_rows
                .iter()
                .filter_map(|e| finished_session(e, titles)),
        )
        .collect();
    all.sort_by(|a, b| b.ended_at.cmp(&a.ended_at));
    all.truncate(FINISHED_KEPT);
    Ok(all)
}

fn turn_value(snapshot: Option<Snapshot>, recent: Vec<Recent>, waiting: bool) -> Value {
    let activity = match snapshot {
        _ if waiting => Some(Activity::WaitingApproval),
        Some(s) => Some(s.activity),
        None => None,
    };
    json!({
        "active": snapshot.is_some(),
        "since": snapshot.map(|s| instant(s.since)),
        "activity": activity,
        "recent": recent,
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
        let approval = oldest_approval(&self.db, titles)?;
        let recent = self
            .turns
            .recent(now, TimeDelta::seconds(ENDED_WINDOW_SECS));
        let mut body = json!({
            "turn": turn_value(self.turns.snapshot(), recent, approval.is_some()),
            "approval": approval,
            "finished": finished(&self.db, titles, now)?,
            "helpers": listed,
            "helpers_omitted": omitted,
            "done_today": done_since(&self.db, since)?,
        });
        let mut hasher = DefaultHasher::new();
        body.to_string().hash(&mut hasher);
        body["cursor"] = json!(format!("{:016x}", hasher.finish()));
        body["as_of"] = json!(instant(now));
        // Not in the cursor: it moves every minute the owner is around, which is no change in the work.
        body["owner_last_seen"] = self
            .db
            .with_conn(hq_db::owner_presence::last_seen)
            .ok()
            .flatten()
            .and_then(|at| DateTime::<Utc>::from_timestamp(at, 0))
            .map_or(Value::Null, |at| json!(instant(at)));
        Ok(body)
    }
}

#[async_trait]
impl HqTool for PresenceTool {
    fn name(&self) -> &str {
        "hq_presence"
    }
    fn description(&self) -> &str {
        "Whether HQ is busy with a chat turn and what kind of thing it is doing, the helpers it has at work (sub-agent runs and sessions HQ started, ended ones for two minutes) the request waiting on the owner, the last three results and how many tasks were completed. Small and cheap to poll. Turns are seen only by the process that runs them (the web app or daemon), not by a separate stdio server."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "since": { "type": "string", "description": "Count tasks completed since this time, such as the caller's midnight in RFC 3339. Default: midnight UTC." },
                "title": { "type": "boolean", "description": "Also return one-line titles for helpers and results (at most 90 characters), a session's label and folder name, and a short name for the waiting action. Default false." }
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
