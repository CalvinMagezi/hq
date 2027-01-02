//! What agents did, as the owner's Activity screen reads it, and the agents that can reach HQ.
//!
//! The record is the agent ledger (`hq_db::ledger`): one row per write, open and search. A screen
//! wants the answer to "what did this agent touch yesterday", not rows, so the rows of the chosen
//! span are folded here into one entry per agent and task or note. Nothing is asked of a model or
//! a computer, and nothing leaves HQ. Owner-only; Lite does not serve it.
//!
//! `GET /api/agent-activity`, `GET /api/agents`, `POST /api/agents/{id}/pause|resume`. A
//! claude.ai connection is ended through the connector's own route.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State},
    response::{IntoResponse, Response},
};
use chrono::{Duration, Utc};
use hq_core::step_words::{self, StepWords};
use hq_db::actors::{self, Kind as ActorKind};
use hq_db::harness_sessions_registry as registry;
use hq_db::ledger::{self, Row};
use hq_db::{mcp_connector, principals, tasks};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

/// Ledger rows read for one screen. A busy day of twenty helpers is well under this; past it the
/// answer says there is more.
const MAX_ROWS_READ: usize = 5_000;
/// Entries sent to the screen, newest first.
const MAX_THINGS: usize = 100;
/// Tasks listed as being worked on now.
const MAX_WORKING: usize = 25;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ActivityQuery {
    /// Start of the span (`90m`, `6h`, `2d` or an RFC 3339 time). The screen sends local midnight.
    since: Option<String>,
    until: Option<String>,
    /// One agent's `id` from `who`.
    who: Option<String>,
}

/// One agent as the screen names it. `via` says how it reaches HQ, so the screen can word it:
/// `key` (its own key), `connection`, `helper`, `shared_key` (a key in HQ's settings), `device`,
/// `owner` or `other`.
#[derive(Debug, Clone, Serialize)]
struct Agent {
    /// What the `who` filter takes. Helpers of one tool share an id.
    id: String,
    /// The agent's own name. Empty when a shared key or a device sent no client name.
    name: String,
    via: &'static str,
}

#[derive(Debug, Serialize)]
struct WhoSummary {
    #[serde(flatten)]
    agent: Agent,
    /// Tasks and notes it changed.
    changed: usize,
    /// Tasks and notes it opened and did not change.
    opened: usize,
    searched: usize,
    failed: usize,
    last_at: String,
}

#[derive(Debug, Serialize)]
struct Step {
    tool: String,
    /// The plain line for it, decided in one place for every screen (`hq_core::step_words`).
    words: StepWords,
    count: usize,
    failed: usize,
}

#[derive(Debug, Serialize)]
struct Change {
    field: String,
    before: Value,
    after: Value,
}

#[derive(Debug, Serialize)]
struct Thing {
    key: String,
    /// `task`, `note`, or `tool` for a change that names neither.
    kind: &'static str,
    /// The task's title or the note's name. Empty for `tool`.
    title: String,
    /// What to open: a task's display id or a note's path.
    #[serde(rename = "ref")]
    target: Option<String>,
    who: String,
    /// The one helper, where `who` is a group of them.
    who_name: String,
    via: &'static str,
    steps: Vec<Step>,
    changes: Vec<Change>,
    opened: usize,
    failed: usize,
    /// The newest refusal or failure, as the tool worded it.
    error: Option<String>,
    last_at: String,
}

#[derive(Debug, Serialize)]
struct Working {
    /// The holder's `id` from `who`, so the screen can filter.
    who: String,
    task: String,
    title: String,
    name: String,
    via: &'static str,
    since: String,
    seen_at: String,
    /// What the holder last said about where the work stands.
    line: Option<String>,
}

#[derive(Debug, Serialize)]
struct Activity {
    who: Vec<WhoSummary>,
    things: Vec<Thing>,
    working: Vec<Working>,
    /// Some of the span is not shown: too many rows or entries.
    more: bool,
}

/// Names actors once per request: the same few agents fill thousands of rows.
struct Names<'c> {
    conn: &'c Connection,
    keys: HashMap<String, String>,
    grants: HashMap<String, String>,
    helpers: HashMap<String, (String, String)>,
}

impl<'c> Names<'c> {
    fn new(conn: &'c Connection) -> anyhow::Result<Self> {
        let keys = principals::list(conn)?
            .into_iter()
            .map(|p| (p.id, p.label))
            .collect();
        let grants = mcp_connector::list_grants(conn, true, Utc::now().timestamp())?
            .into_iter()
            .map(|g| {
                let name = if g.label.trim().is_empty() {
                    g.client_name
                } else {
                    g.label
                };
                (actors::grant(&g.id), name)
            })
            .collect();
        Ok(Self {
            conn,
            keys,
            grants,
            helpers: HashMap::new(),
        })
    }

    /// The tool that runs a helper and the helper's own label.
    fn helper(&mut self, actor: &str) -> (String, String) {
        let conn = self.conn;
        self.helpers
            .entry(actor.to_string())
            .or_insert_with(|| {
                let id = actor.split_once(':').map(|(_, id)| id).unwrap_or(actor);
                match registry::get(conn, id) {
                    Ok(Some(row)) => (row.harness, row.label),
                    _ => (String::new(), String::new()),
                }
            })
            .clone()
    }

    /// The agent behind one actor and client, and the name of the single run within it.
    fn agent(&mut self, actor: &str, client: Option<&str>) -> (Agent, String) {
        // A task lease taken through a key or a connection names it `mcp:connector/<that>`.
        let leased = ["mcp:connector/", "mcp:tasks/"]
            .iter()
            .find_map(|prefix| actor.strip_prefix(prefix));
        if let Some(inner) = leased {
            if self.keys.contains_key(inner) {
                return self.agent(inner, client);
            }
            let agent = Agent {
                id: actor.to_string(),
                name: inner.to_string(),
                via: "connection",
            };
            return (agent, inner.to_string());
        }
        let family = client_family(client);
        let one = |id: String, name: String, via| {
            let row_name = name.clone();
            (Agent { id, name, via }, row_name)
        };
        match actors::kind_of(actor) {
            Some(ActorKind::AgentKey) => {
                let name = self.keys.get(actor).cloned().unwrap_or(actor.to_string());
                one(actor.to_string(), name, "key")
            }
            Some(ActorKind::Grant) => {
                let name = self.grants.get(actor).cloned().unwrap_or_default();
                one(actor.to_string(), name, "connection")
            }
            Some(ActorKind::Helper) => {
                let (tool, label) = self.helper(actor);
                let agent = Agent {
                    id: format!("helper:{tool}"),
                    name: tool,
                    via: "helper",
                };
                (agent, label)
            }
            // A shared key or a device says nothing about which program used it, so the client's
            // own name tells two of them apart.
            Some(ActorKind::Env) => one(format!("{actor}|{family}"), family, "shared_key"),
            Some(ActorKind::OwnerDevice) => one(format!("{actor}|{family}"), family, "device"),
            None if actor == "owner" => one(actor.to_string(), String::new(), "owner"),
            None => one(actor.to_string(), actor.to_string(), "other"),
        }
    }
}

/// `gemini-cli/0.9.1` is `gemini-cli`: a new version is not a new agent.
fn client_family(client: Option<&str>) -> String {
    client
        .unwrap_or("")
        .split('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

#[derive(Default)]
struct ThingAcc {
    agent_id: String,
    who_name: String,
    via: &'static str,
    subject: Option<(&'static str, String)>,
    steps: BTreeMap<String, (usize, usize)>,
    /// Field to (oldest before, newest after).
    changes: BTreeMap<String, (Value, Value)>,
    opened: usize,
    failed: usize,
    error: Option<String>,
    last_at: String,
}

impl ThingAcc {
    fn changed(&self) -> bool {
        !self.changes.is_empty() || self.steps.values().any(|(count, failed)| count > failed)
    }
}

/// The one key a task has, whether a row named it by id or by display id.
struct TaskNames<'c> {
    conn: &'c Connection,
    seen: HashMap<String, (String, String)>,
}

impl TaskNames<'_> {
    /// Display id and title. A task that is gone keeps the id the row used.
    fn get(&mut self, named: &str) -> (String, String) {
        let conn = self.conn;
        self.seen
            .entry(named.to_string())
            .or_insert_with(|| match tasks::get_task(conn, named) {
                Ok(Some(t)) => (t.display_id, t.title),
                _ => (named.to_string(), named.to_string()),
            })
            .clone()
    }
}

fn note_name(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(".md").unwrap_or(file).to_string()
}

/// Folds rows (newest first) into the screen's summary and entries.
fn fold(
    conn: &Connection,
    rows: &[Row],
    only: Option<&str>,
) -> anyhow::Result<(Vec<WhoSummary>, Vec<Thing>, bool)> {
    let mut names = Names::new(conn)?;
    let mut task_names = TaskNames {
        conn,
        seen: HashMap::new(),
    };
    let mut agents: HashMap<String, (Agent, usize, usize, String)> = HashMap::new();
    let mut order: Vec<(String, String)> = Vec::new();
    let mut things: HashMap<(String, String), ThingAcc> = HashMap::new();

    for row in rows {
        let (agent, who_name) = names.agent(&row.actor, row.client.as_deref());
        let seen = agents
            .entry(agent.id.clone())
            .or_insert_with(|| (agent.clone(), 0, 0, row.at.clone()));
        if !row.ok {
            seen.2 += 1;
        }
        if row.kind == "search" {
            seen.1 += 1;
            continue;
        }
        let tool = row.tool.clone().unwrap_or_default();
        let subject = match (row.subject_kind.as_deref(), row.subject_id.as_deref()) {
            (Some("task"), Some(id)) => Some(("task", task_names.get(id).0)),
            (Some("note"), Some(path)) => Some(("note", path.to_string())),
            _ => None,
        };
        let thing_key = match &subject {
            Some((kind, id)) => format!("{kind}:{id}"),
            None => format!("tool:{tool}"),
        };
        // Within a group of helpers, each helper keeps its own entry.
        let key = (format!("{}\u{1}{who_name}", agent.id), thing_key);
        let acc = things.entry(key.clone()).or_insert_with(|| {
            order.push(key);
            ThingAcc {
                agent_id: agent.id.clone(),
                who_name,
                via: agent.via,
                subject,
                last_at: row.at.clone(),
                ..ThingAcc::default()
            }
        });
        if !row.ok {
            acc.failed += 1;
            if acc.error.is_none() {
                acc.error = row
                    .detail
                    .as_ref()
                    .and_then(|d| d.get("error"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
        }
        match row.kind.as_str() {
            "open" if row.ok => acc.opened += 1,
            "write" => {
                let step = acc.steps.entry(tool).or_default();
                step.0 += 1;
                if !row.ok {
                    step.1 += 1;
                }
            }
            "field_changed" => {
                let Some(detail) = row.detail.as_ref() else {
                    continue;
                };
                let Some(field) = detail.get("field").and_then(Value::as_str) else {
                    continue;
                };
                let before = detail.get("before").cloned().unwrap_or(Value::Null);
                let after = detail.get("after").cloned().unwrap_or(Value::Null);
                // Rows come newest first: the first seen is where it ended, the last where it began.
                acc.changes
                    .entry(field.to_string())
                    .and_modify(|c| c.0 = before.clone())
                    .or_insert((before, after));
            }
            _ => {}
        }
    }

    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    for acc in things.values() {
        let c = counts.entry(acc.agent_id.as_str()).or_default();
        if acc.changed() {
            c.0 += 1;
        } else if acc.opened > 0 {
            c.1 += 1;
        }
    }
    let mut who: Vec<WhoSummary> = agents
        .into_values()
        .map(|(agent, searched, failed, last_at)| {
            let (changed, opened) = counts.get(agent.id.as_str()).copied().unwrap_or_default();
            WhoSummary {
                agent,
                changed,
                opened,
                searched,
                failed,
                last_at,
            }
        })
        .collect();
    who.sort_by(|a, b| b.last_at.cmp(&a.last_at));

    let mut out = Vec::new();
    let mut cut = false;
    for key in order {
        let Some(acc) = things.remove(&key) else {
            continue;
        };
        if only.is_some_and(|id| id != acc.agent_id) {
            continue;
        }
        if out.len() == MAX_THINGS {
            cut = true;
            break;
        }
        let (kind, title, target) = match &acc.subject {
            Some(("task", id)) => ("task", task_names.get(id).1, Some(id.clone())),
            Some((_, path)) => ("note", note_name(path), Some(path.clone())),
            None => ("tool", String::new(), None),
        };
        out.push(Thing {
            key: format!("{}\u{1}{}", key.0, key.1),
            kind,
            title,
            target,
            who: acc.agent_id,
            who_name: acc.who_name,
            via: acc.via,
            steps: acc
                .steps
                .into_iter()
                .map(|(tool, (count, failed))| Step {
                    words: step_words::words(&tool, &Value::Null),
                    tool,
                    count,
                    failed,
                })
                .collect(),
            changes: acc
                .changes
                .into_iter()
                .map(|(field, (before, after))| Change {
                    field,
                    before,
                    after,
                })
                .collect(),
            opened: acc.opened,
            failed: acc.failed,
            error: acc.error,
            last_at: acc.last_at,
        });
    }
    Ok((who, out, cut))
}

fn working(conn: &Connection, ttl_secs: i64) -> anyhow::Result<Vec<Working>> {
    let board = tasks::work_board(
        conn,
        &tasks::BoardQuery {
            actor: None,
            since_hours: 1,
            limit: MAX_WORKING,
            ttl_secs,
        },
    )?;
    let mut names = Names::new(conn)?;
    Ok(board
        .holding
        .into_iter()
        .filter_map(|row| {
            let holder = row.holder?;
            let (agent, who_name) = names.agent(&holder.actor, None);
            let name = if who_name.is_empty() {
                agent.name.clone()
            } else {
                who_name
            };
            Some(Working {
                who: agent.id,
                task: row.task.display_id,
                title: row.task.title,
                name,
                via: agent.via,
                since: rfc3339(&holder.started_at),
                seen_at: rfc3339(&holder.last_heartbeat_at),
                line: row.checkpoint.map(|c| c.summary).filter(|s| !s.is_empty()),
            })
        })
        .collect())
}

/// SQLite's `YYYY-MM-DD HH:MM:SS` is UTC; say so, or a browser reads it as its own local time.
fn rfc3339(stamp: &str) -> String {
    match stamp.split_once(' ') {
        Some((day, time)) => format!("{day}T{time}Z"),
        None => stamp.to_string(),
    }
}

fn activity(conn: &Connection, q: &ActivityQuery, ttl_secs: i64) -> anyhow::Result<Activity> {
    let now = Utc::now();
    let since = match q.since.as_deref() {
        Some(since) => ledger::parse_time(since, now)?,
        None => ledger::format_time(now - Duration::hours(24)),
    };
    let until = q
        .until
        .as_deref()
        .map(|u| ledger::parse_time(u, now))
        .transpose()?;
    let rows = ledger::window(conn, &since, until.as_deref(), None, MAX_ROWS_READ)?;
    let only = q.who.as_deref().filter(|w| !w.is_empty());
    let (who, things, cut) = fold(conn, &rows, only)?;
    Ok(Activity {
        who,
        things,
        working: working(conn, ttl_secs)?,
        more: cut || rows.len() == MAX_ROWS_READ,
    })
}

fn answer<T: Serialize>(result: Result<anyhow::Result<T>, tokio::task::JoinError>) -> Response {
    match result {
        Ok(Ok(body)) => Json(body).into_response(),
        Ok(Err(e)) => ApiError::internal(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// `GET /api/agent-activity`.
pub(crate) async fn activity_handler(
    State(state): State<Arc<WsState>>,
    Query(q): Query<ActivityQuery>,
) -> Response {
    let now = Utc::now();
    for time in [q.since.as_deref(), q.until.as_deref()]
        .into_iter()
        .flatten()
    {
        if let Err(e) = ledger::parse_time(time, now) {
            return ApiError::bad_request(e.to_string()).into_response();
        }
    }
    let db = state.db.clone();
    let ttl = hq_tools::tasks::lease_ttl_secs();
    answer(tokio::task::spawn_blocking(move || db.with_conn(|c| activity(c, &q, ttl))).await)
}

fn agents(conn: &Connection) -> anyhow::Result<Value> {
    let keys: Vec<Value> = principals::list(conn)?
        .into_iter()
        .filter(|p| p.state != "revoked")
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.label,
                "can": p.profile,
                "paused": p.state == "paused",
                "held": p.held,
                "key_hint": p.key_hint,
                "last_used_at": p.last_used_at.as_deref().map(rfc3339),
            })
        })
        .collect();
    let connections: Vec<Value> = mcp_connector::list_grants(conn, false, Utc::now().timestamp())?
        .into_iter()
        .map(|g| {
            let name = if g.label.trim().is_empty() {
                g.client_name
            } else {
                g.label
            };
            json!({
                "id": g.id,
                "name": name,
                "can": g.grant_scope,
                "held": g.held,
                "last_used_at": g.last_used_at.and_then(|at| {
                    chrono::DateTime::from_timestamp(at, 0).map(ledger::format_time)
                }),
            })
        })
        .collect();
    Ok(json!({ "keys": keys, "connections": connections }))
}

/// `GET /api/agents`: the agent keys and claude.ai connections that can reach HQ now.
pub(crate) async fn agents_handler(State(state): State<Arc<WsState>>) -> Response {
    let db = state.db.clone();
    answer(tokio::task::spawn_blocking(move || db.with_conn(agents)).await)
}

/// Pause or resume one agent key. Saying it again changes nothing and is not an error.
async fn set_paused(state: Arc<WsState>, id: String, paused: bool) -> Response {
    let found = state.db.with_conn(|c| {
        let Some(key) = principals::get(c, &id)?.filter(|p| p.state != "revoked") else {
            return Ok(false);
        };
        if paused {
            principals::pause(c, &key.id)?;
        } else {
            principals::resume(c, &key.id)?;
        }
        Ok(true)
    });
    match found {
        Ok(true) => {
            tracing::warn!(agent = %id, paused, "an agent key was changed from the owner's screen");
            Json(json!({ "paused": paused })).into_response()
        }
        Ok(false) => ApiError::NotFound("no such agent key".into()).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// `POST /api/agents/{id}/pause`.
pub(crate) async fn pause_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
) -> Response {
    set_paused(state, id, true).await
}

/// `POST /api/agents/{id}/resume`.
pub(crate) async fn resume_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
) -> Response {
    set_paused(state, id, false).await
}

#[cfg(test)]
mod tests;
