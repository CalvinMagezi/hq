//! The agent ledger: an append-only record of what each outside caller did.
//!
//! One row per write an MCP caller makes, per task or note it opens, and per search it runs (the
//! query as a hash, never its words). Every row names the caller as one `actors` id, the agent
//! session and client when the call said them, and a trace id, so "what did this agent touch
//! yesterday" is a query, not a search through twelve tables. The table refuses UPDATE and DELETE
//! (`sql/246_agent_ledger.sql`). Reading the ledger is `query`; the `trace` tool is the way in for
//! an MCP client.
//!
//! The rows hold names and ids, not content: argument names without their values, the id of the
//! task or the path of the note, and a clipped error message. Nothing here is sent anywhere.

use anyhow::{Result, bail};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// What a row records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A tool that changes something ran (or was refused: `ok` says which).
    Write,
    /// A specific task or note was opened.
    Open,
    /// A search ran: only a hash of the query and the number of answers.
    Search,
    /// One field of a task moved: the one place a row holds values, clipped (`detail` has the
    /// field and its before and after).
    FieldChanged,
    /// A note's text or name was handed to a model or an outside agent (`detail.to`).
    Sent,
    /// The owner's folder rule kept a note from one (`detail.to`).
    Withheld,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Write => "write",
            Kind::Open => "open",
            Kind::Search => "search",
            Kind::FieldChanged => "field_changed",
            Kind::Sent => "sent",
            Kind::Withheld => "withheld",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Kind::Write,
            Kind::Open,
            Kind::Search,
            Kind::FieldChanged,
            Kind::Sent,
            Kind::Withheld,
        ]
        .into_iter()
        .find(|k| k.as_str() == text)
    }
}

/// What a row is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubjectKind {
    Task,
    Note,
}

impl SubjectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SubjectKind::Task => "task",
            SubjectKind::Note => "note",
        }
    }
}

/// Longest id or path kept in a row, so one odd argument cannot fill the table.
const MAX_SUBJECT_CHARS: usize = 300;
/// Longest error message kept in a row.
const MAX_ERROR_CHARS: usize = 200;
/// The most rows one query returns, whatever the caller asks for.
pub const MAX_ROWS: usize = 200;
/// Rows returned when the caller names no limit.
pub const DEFAULT_ROWS: usize = 50;
/// How far back a query looks when it names no start.
pub const DEFAULT_SINCE: &str = "24h";

/// One row to add. `trace_id` and `span_id` are the caller's (see [`new_trace_id`]).
#[derive(Debug, Clone)]
pub struct Entry<'a> {
    pub kind: Kind,
    pub actor: &'a str,
    pub agent_session: Option<&'a str>,
    pub client: Option<&'a str>,
    pub trace_id: &'a str,
    pub span_id: &'a str,
    pub parent_span_id: Option<&'a str>,
    pub batch_id: Option<&'a str>,
    pub tool: Option<&'a str>,
    pub subject: Option<(SubjectKind, &'a str)>,
    pub ok: bool,
    pub detail: Option<Value>,
}

/// A new trace id: 32 lowercase hex characters, the W3C Trace Context shape.
pub fn new_trace_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A new span id: 16 lowercase hex characters.
pub fn new_span_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_string()
}

/// A new batch id for one bulk call, so every row it makes can be found with one filter.
pub fn new_batch_id() -> String {
    format!("b_{}", &uuid::Uuid::new_v4().simple().to_string()[..16])
}

/// The hash a search is recorded under: the first 16 hex characters of SHA-256 over the trimmed,
/// lower-cased query. Enough to see the same question asked twice, not to read it back.
pub fn query_hash(query: &str) -> String {
    let digest = Sha256::digest(query.trim().to_lowercase().as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max).collect();
        format!("{cut}…")
    }
}

/// Add one row; returns its id. The time is the database's, in the one ledger format.
pub fn append(conn: &Connection, entry: &Entry<'_>) -> Result<i64> {
    let (subject_kind, subject_id) = match entry.subject {
        Some((kind, id)) => (Some(kind.as_str()), Some(clip(id, MAX_SUBJECT_CHARS))),
        None => (None, None),
    };
    let detail = entry.detail.as_ref().map(Value::to_string);
    conn.execute(
        "INSERT INTO hq_ledger (kind, actor, agent_session, client, trace_id, span_id,
                                parent_span_id, batch_id, tool, subject_kind, subject_id, ok, detail)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            entry.kind.as_str(),
            entry.actor,
            entry.agent_session,
            entry.client,
            entry.trace_id,
            entry.span_id,
            entry.parent_span_id,
            entry.batch_id,
            entry.tool,
            subject_kind,
            subject_id,
            entry.ok as i64,
            detail,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// The `detail` object for a call: the names of the arguments it passed (never their values), and
/// the error when it failed. `extra` is merged in for things such as a search's result count.
pub fn call_detail(args: &Value, error: Option<&str>, extra: Option<Value>) -> Value {
    let mut keys: Vec<&str> = args
        .as_object()
        .map(|o| {
            o.keys()
                .map(String::as_str)
                // The runtime's own markers say nothing about what the caller did.
                .filter(|k| !k.starts_with("_hq_"))
                .collect()
        })
        .unwrap_or_default();
    keys.sort_unstable();
    let mut detail = json!({ "args": keys });
    if let Some(error) = error {
        detail["error"] = json!(clip(error, MAX_ERROR_CHARS));
    }
    if let Some(Value::Object(extra)) = extra {
        for (k, v) in extra {
            detail[k] = v;
        }
    }
    detail
}

/// What to look for. Every field narrows the answer; an empty filter matches everything since
/// `since`.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// An exact actor id (`env:full`, `pr_codex-laptop`, `grant:...`).
    pub actor: Option<String>,
    /// Part of the client's name (`gemini`), matched without regard to case.
    pub client: Option<String>,
    pub agent_session: Option<String>,
    pub trace_id: Option<String>,
    pub batch_id: Option<String>,
    pub tool: Option<String>,
    pub kind: Option<Kind>,
    /// A task id or display id, or a note path, whichever the caller names.
    pub subject: Option<String>,
    /// Either a time (`2026-12-21T08:00:00Z`) or how long ago (`90m`, `6h`, `2d`).
    pub since: Option<String>,
    pub until: Option<String>,
    pub limit: Option<usize>,
}

/// One row as read back.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Row {
    pub id: i64,
    pub at: String,
    pub kind: String,
    pub actor: String,
    pub agent_session: Option<String>,
    pub client: Option<String>,
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub batch_id: Option<String>,
    pub tool: Option<String>,
    pub subject_kind: Option<String>,
    pub subject_id: Option<String>,
    pub ok: bool,
    pub detail: Option<Value>,
}

/// What a query found: the newest rows first, how many matched in all, and a count per actor over
/// the whole match, so a long answer still says who did most of it.
#[derive(Debug, Clone, Serialize)]
pub struct Answer {
    pub since: String,
    pub until: Option<String>,
    pub matched: i64,
    pub shown: usize,
    pub by_actor: Vec<(String, i64)>,
    pub rows: Vec<Row>,
}

/// A time in the ledger's format.
pub fn format_time(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// `90m`, `6h` or `2d` before `now`, or an RFC 3339 time as typed, in the ledger's format.
pub fn parse_time(text: &str, now: DateTime<Utc>) -> Result<String> {
    let text = text.trim();
    let (digits, unit) = text.split_at(text.len().saturating_sub(1));
    if let (Ok(n), Some(unit)) = (digits.parse::<i64>(), unit.chars().next())
        && (1..=3650).contains(&n)
    {
        let span = match unit {
            'm' => Some(Duration::minutes(n)),
            'h' => Some(Duration::hours(n)),
            'd' => Some(Duration::days(n)),
            _ => None,
        };
        if let Some(span) = span {
            return Ok(format_time(now - span));
        }
    }
    match DateTime::parse_from_rfc3339(text) {
        Ok(at) => Ok(format_time(at.with_timezone(&Utc))),
        Err(_) => bail!("a time is `90m`, `6h`, `2d` or like 2026-12-21T08:00:00Z, not {text:?}"),
    }
}

pub(crate) fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    let detail: Option<String> = r.get(14)?;
    Ok(Row {
        id: r.get(0)?,
        at: r.get(1)?,
        kind: r.get(2)?,
        actor: r.get(3)?,
        agent_session: r.get(4)?,
        client: r.get(5)?,
        trace_id: r.get(6)?,
        span_id: r.get(7)?,
        parent_span_id: r.get(8)?,
        batch_id: r.get(9)?,
        tool: r.get(10)?,
        subject_kind: r.get(11)?,
        subject_id: r.get(12)?,
        ok: r.get::<_, i64>(13)? != 0,
        detail: detail.and_then(|d| serde_json::from_str(&d).ok()),
    })
}

/// The one WHERE clause the reads share. Every value is bound; the clause is a fixed literal, so
/// the statements below are built with `concat!` and no value is ever formatted into SQL text.
macro_rules! filter {
    () => {
        "at >= ?1 AND (?2 IS NULL OR at < ?2)
     AND (?3 IS NULL OR actor = ?3)
     AND (?4 IS NULL OR instr(lower(COALESCE(client, '')), lower(?4)) > 0)
     AND (?5 IS NULL OR agent_session = ?5)
     AND (?6 IS NULL OR trace_id = ?6)
     AND (?7 IS NULL OR batch_id = ?7)
     AND (?8 IS NULL OR tool = ?8)
     AND (?9 IS NULL OR kind = ?9)
     AND (?9 IS NOT NULL OR kind NOT IN ('sent', 'withheld'))
     AND (?10 IS NULL OR subject_id = ?10)"
    };
}

/// Read the ledger, newest first.
pub fn query(conn: &Connection, q: &Query, now: DateTime<Utc>) -> Result<Answer> {
    let since = parse_time(q.since.as_deref().unwrap_or(DEFAULT_SINCE), now)?;
    let until = q.until.as_deref().map(|u| parse_time(u, now)).transpose()?;
    let limit = q.limit.unwrap_or(DEFAULT_ROWS).clamp(1, MAX_ROWS) as i64;
    let kind = q.kind.map(Kind::as_str);
    let matched: i64 = conn.query_row(
        concat!("SELECT COUNT(*) FROM hq_ledger WHERE ", filter!()),
        params![
            since,
            until,
            q.actor,
            q.client,
            q.agent_session,
            q.trace_id,
            q.batch_id,
            q.tool,
            kind,
            q.subject
        ],
        |r| r.get(0),
    )?;
    let by_actor = conn
        .prepare(concat!(
            "SELECT actor, COUNT(*) AS n FROM hq_ledger WHERE ",
            filter!(),
            " GROUP BY actor ORDER BY n DESC, actor LIMIT 20"
        ))?
        .query_map(
            params![
                since,
                until,
                q.actor,
                q.client,
                q.agent_session,
                q.trace_id,
                q.batch_id,
                q.tool,
                kind,
                q.subject
            ],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let rows = conn
        .prepare(concat!(
            "SELECT id, at, kind, actor, agent_session, client, trace_id, span_id, parent_span_id,
                    batch_id, tool, subject_kind, subject_id, ok, detail
               FROM hq_ledger WHERE ",
            filter!(),
            " ORDER BY id DESC LIMIT ?11"
        ))?
        .query_map(
            params![
                since,
                until,
                q.actor,
                q.client,
                q.agent_session,
                q.trace_id,
                q.batch_id,
                q.tool,
                kind,
                q.subject,
                limit
            ],
            row_of,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Answer {
        since,
        until,
        matched,
        shown: rows.len(),
        by_actor,
        rows,
    })
}

/// The most rows one export reads.
pub const MAX_EXPORT_ROWS: usize = 50_000;

/// Every row a filter matches, oldest first, up to `max` (at most [`MAX_EXPORT_ROWS`]). The same
/// filter as [`query`]; `limit` is ignored. For writing a file, not for an answer.
pub fn export_rows(
    conn: &Connection,
    q: &Query,
    now: DateTime<Utc>,
    max: usize,
) -> Result<Vec<Row>> {
    let since = parse_time(q.since.as_deref().unwrap_or(DEFAULT_SINCE), now)?;
    let until = q.until.as_deref().map(|u| parse_time(u, now)).transpose()?;
    let max = max.clamp(1, MAX_EXPORT_ROWS) as i64;
    let rows = conn
        .prepare(concat!(
            "SELECT id, at, kind, actor, agent_session, client, trace_id, span_id, parent_span_id,
                    batch_id, tool, subject_kind, subject_id, ok, detail
               FROM hq_ledger WHERE ",
            filter!(),
            " ORDER BY id ASC LIMIT ?11"
        ))?
        .query_map(
            params![
                since,
                until,
                q.actor,
                q.client,
                q.agent_session,
                q.trace_id,
                q.batch_id,
                q.tool,
                q.kind.map(Kind::as_str),
                q.subject,
                max
            ],
            row_of,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The newest rows in a span of time, newest first, for a screen that sums them up: at most `max`
/// (never over [`MAX_EXPORT_ROWS`]). `since` and `until` are in the ledger's own format
/// (see [`parse_time`]). One actor's rows only when `actor` is named. Heartbeats are left out: a
/// helper sends one every few minutes and they would crowd everything else out.
pub fn window(
    conn: &Connection,
    since: &str,
    until: Option<&str>,
    actor: Option<&str>,
    max: usize,
) -> Result<Vec<Row>> {
    let max = max.clamp(1, MAX_EXPORT_ROWS) as i64;
    let mut stmt = conn.prepare(
        "SELECT id, at, kind, actor, agent_session, client, trace_id, span_id, parent_span_id,
                batch_id, tool, subject_kind, subject_id, ok, detail
           FROM hq_ledger
          WHERE at >= ?1 AND (?2 IS NULL OR at < ?2) AND (?3 IS NULL OR actor = ?3)
            AND COALESCE(tool, '') <> 'task_heartbeat'
          ORDER BY id DESC LIMIT ?4",
    )?;
    let rows = stmt
        .query_map(params![since, until, actor, max], row_of)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Parse a kind a caller typed.
pub fn parse_kind(text: &str) -> Result<Kind> {
    Kind::parse(text.trim()).ok_or_else(|| {
        anyhow::anyhow!("kind is write, open, search, field_changed, sent or withheld")
    })
}

/// One note handed over, or kept back.
pub struct Egress<'a> {
    /// Who did the reading: an actor id, or `hq` for HQ's own chat and helpers.
    pub actor: &'a str,
    pub trace_id: &'a str,
    /// The tool that read it, or `prompt` for a pinned note.
    pub tool: &'a str,
    /// Where it went, or would have: `anthropic`, `copilot, openrouter`.
    pub to: &'a str,
    pub path: &'a str,
    pub withheld: bool,
}

/// Paths of the notes opened in the last 90 days, the most often opened first.
pub fn most_opened_notes(conn: &Connection, limit: usize) -> Result<Vec<String>> {
    let paths = conn
        .prepare(
            "SELECT subject_id FROM hq_ledger
              WHERE subject_kind = 'note' AND kind = 'open' AND subject_id IS NOT NULL
                AND at >= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-90 days')
              GROUP BY subject_id ORDER BY COUNT(*) DESC, MAX(at) DESC LIMIT ?1",
        )?
        .query_map(params![limit as i64], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(paths)
}

/// Add one `sent` or `withheld` row.
pub fn append_egress(conn: &Connection, row: &Egress<'_>) -> Result<i64> {
    append(
        conn,
        &Entry {
            kind: if row.withheld {
                Kind::Withheld
            } else {
                Kind::Sent
            },
            actor: row.actor,
            agent_session: None,
            client: None,
            trace_id: row.trace_id,
            span_id: &new_span_id(),
            parent_span_id: None,
            batch_id: None,
            tool: Some(row.tool),
            subject: Some((SubjectKind::Note, row.path)),
            ok: !row.withheld,
            detail: Some(json!({ "to": row.to })),
        },
    )
}

/// Whether `row` is already recorded since `since` (ledger time): the same note, destination,
/// tool and outcome. A pinned note goes out with every turn and needs one row a day, not hundreds.
pub fn egress_recorded(conn: &Connection, row: &Egress<'_>, since: &str) -> Result<bool> {
    let kind = if row.withheld {
        Kind::Withheld
    } else {
        Kind::Sent
    };
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM hq_ledger WHERE subject_kind = 'note' AND subject_id = ?1
            AND kind = ?2 AND tool = ?3 AND at >= ?4 AND json_extract(detail, '$.to') = ?5)",
        params![
            clip(row.path, MAX_SUBJECT_CHARS),
            kind.as_str(),
            row.tool,
            since,
            row.to
        ],
        |r| r.get(0),
    )?)
}

/// One note's traffic to one destination over a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressRow {
    pub to: String,
    pub path: String,
    pub withheld: bool,
    pub times: i64,
    pub last_at: String,
}

/// What was sent and what was kept back since `since` (ledger time), one row per destination and
/// note, the newest first.
pub fn egress_since(conn: &Connection, since: &str) -> Result<Vec<EgressRow>> {
    let rows = conn
        .prepare(
            "SELECT COALESCE(json_extract(detail, '$.to'), '?'), COALESCE(subject_id, '?'),
                    kind = 'withheld', COUNT(*), MAX(at)
               FROM hq_ledger
              WHERE at >= ?1 AND kind IN ('sent', 'withheld')
              GROUP BY 1, 2, 3 ORDER BY 5 DESC",
        )?
        .query_map(params![since], |r| {
            Ok(EgressRow {
                to: r.get(0)?,
                path: r.get(1)?,
                withheld: r.get(2)?,
                times: r.get(3)?,
                last_at: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Longest text kept for one side of a field change.
const MAX_VALUE_CHARS: usize = 300;

/// A value as the ledger keeps it: text cut short, a list cut to its first entries.
fn clip_value(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(clip(s, MAX_VALUE_CHARS)),
        Value::Array(a) => Value::Array(a.iter().take(20).map(clip_value).collect()),
        other => other.clone(),
    }
}

/// Who made a change, and the run it belongs to, as the rows need them.
pub struct Run<'a> {
    pub actor: &'a str,
    pub agent_session: Option<&'a str>,
    pub client: Option<&'a str>,
    /// The call's trace id; `None` starts a trace of its own.
    pub trace_id: Option<&'a str>,
    pub batch_id: Option<&'a str>,
    pub tool: &'a str,
}

/// One `field_changed` row per field a write moved on a task, all in the run's trace. `task` is
/// the task's display id.
pub fn append_field_changes(
    conn: &Connection,
    run: &Run<'_>,
    task: &str,
    changes: &[crate::tasks::FieldChange],
) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let fresh = new_trace_id();
    let trace_id = run.trace_id.unwrap_or(&fresh);
    for change in changes {
        append(
            conn,
            &Entry {
                kind: Kind::FieldChanged,
                actor: run.actor,
                agent_session: run.agent_session,
                client: run.client,
                trace_id,
                span_id: &new_span_id(),
                parent_span_id: None,
                batch_id: run.batch_id,
                tool: Some(run.tool),
                subject: Some((SubjectKind::Task, task)),
                ok: true,
                detail: Some(json!({
                    "field": change.field,
                    "before": clip_value(&change.before),
                    "after": clip_value(&change.after),
                })),
            },
        )?;
    }
    Ok(())
}

/// The field changes of one task, newest first.
pub fn task_changes(conn: &Connection, task: &str, limit: usize) -> Result<Vec<Row>> {
    let mut stmt = conn.prepare(
        "SELECT id, at, kind, actor, agent_session, client, trace_id, span_id, parent_span_id,
                batch_id, tool, subject_kind, subject_id, ok, detail
           FROM hq_ledger
          WHERE kind = 'field_changed' AND subject_kind = 'task' AND subject_id = ?1
          ORDER BY id DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![task, limit as i64], row_of)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn entry<'a>(kind: Kind, actor: &'a str, tool: &'a str) -> Entry<'a> {
        Entry {
            kind,
            actor,
            agent_session: None,
            client: None,
            trace_id: "0af7651916cd43dd8448eb211c80319c",
            span_id: "b7ad6b7169203331",
            parent_span_id: None,
            batch_id: None,
            tool: Some(tool),
            subject: None,
            ok: true,
            detail: None,
        }
    }

    #[test]
    fn a_row_cannot_be_changed_or_removed() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let id = append(conn, &entry(Kind::Write, "env:full", "task_create"))?;
            let update = conn.execute("UPDATE hq_ledger SET actor = 'owner@x' WHERE id = ?1", [id]);
            assert!(update.unwrap_err().to_string().contains("append-only"));
            let delete = conn.execute("DELETE FROM hq_ledger WHERE id = ?1", [id]);
            assert!(delete.unwrap_err().to_string().contains("append-only"));
            let actor: String =
                conn.query_row("SELECT actor FROM hq_ledger WHERE id = ?1", [id], |r| {
                    r.get(0)
                })?;
            assert_eq!(actor, "env:full");
            Ok(())
        })
    }

    #[test]
    fn rows_come_back_for_one_actor_newest_first_with_counts() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let mut a = entry(Kind::Write, "pr_codex-laptop", "task_update");
            a.subject = Some((SubjectKind::Task, "WRK-1"));
            a.client = Some("codex/1.2");
            append(conn, &a)?;
            let mut b = entry(Kind::Open, "pr_codex-laptop", "vault_read");
            b.subject = Some((SubjectKind::Note, "Notebooks/a.md"));
            append(conn, &b)?;
            append(conn, &entry(Kind::Write, "grant:g1", "vault_note"))?;

            let all = query(conn, &Query::default(), Utc::now())?;
            assert_eq!(all.matched, 3);
            assert_eq!(all.by_actor[0], ("pr_codex-laptop".to_string(), 2));

            let one = query(
                conn,
                &Query {
                    actor: Some("pr_codex-laptop".into()),
                    ..Default::default()
                },
                Utc::now(),
            )?;
            assert_eq!(one.shown, 2);
            assert_eq!(
                one.rows[0].tool.as_deref(),
                Some("vault_read"),
                "newest first"
            );
            assert_eq!(one.rows[1].client.as_deref(), Some("codex/1.2"));

            let task = query(
                conn,
                &Query {
                    subject: Some("WRK-1".into()),
                    kind: Some(Kind::Write),
                    ..Default::default()
                },
                Utc::now(),
            )?;
            assert_eq!(task.shown, 1);
            let by_client = query(
                conn,
                &Query {
                    client: Some("CODEX".into()),
                    ..Default::default()
                },
                Utc::now(),
            )?;
            assert_eq!(by_client.shown, 1);
            Ok(())
        })
    }

    #[test]
    fn since_and_until_bound_the_answer_and_limit_is_capped() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            append(conn, &entry(Kind::Write, "env:full", "task_create"))?;
            let later = Utc::now() + Duration::hours(3);
            let none = query(
                conn,
                &Query {
                    since: Some(format_time(later)),
                    ..Default::default()
                },
                Utc::now(),
            )?;
            assert_eq!(none.matched, 0);
            let past = query(
                conn,
                &Query {
                    until: Some("1h".into()),
                    ..Default::default()
                },
                Utc::now(),
            )?;
            assert_eq!(past.matched, 0, "the row is newer than an hour ago");
            let capped = query(
                conn,
                &Query {
                    limit: Some(10_000),
                    ..Default::default()
                },
                Utc::now(),
            )?;
            assert_eq!(capped.matched, 1);
            Ok(())
        })
    }

    #[test]
    fn times_are_read_in_one_format_and_bad_ones_are_refused() {
        let now = DateTime::parse_from_rfc3339("2026-12-21T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(parse_time("90m", now).unwrap(), "2026-12-21T10:30:00.000Z");
        assert_eq!(parse_time("2d", now).unwrap(), "2026-12-19T12:00:00.000Z");
        assert_eq!(
            parse_time("2026-12-21T15:00:00+03:00", now).unwrap(),
            "2026-12-21T12:00:00.000Z"
        );
        for bad in ["", "yesterday", "0h", "5x", "-3h"] {
            assert!(parse_time(bad, now).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_call_is_recorded_by_argument_names_and_never_values() {
        let args =
            json!({"path": "People/private.md", "content": "secret words", "_hq_actor": "x"});
        let detail = call_detail(&args, Some("nope"), Some(json!({"results": 3})));
        assert_eq!(detail["args"], json!(["content", "path"]));
        assert_eq!(detail["error"], "nope");
        assert_eq!(detail["results"], 3);
        assert!(!detail.to_string().contains("secret"));
        assert!(!detail.to_string().contains("private"));
    }

    #[test]
    fn a_search_is_kept_as_a_hash_that_ignores_case_and_edges() {
        assert_eq!(query_hash("Milk prices"), query_hash("  milk PRICES "));
        assert_ne!(query_hash("milk"), query_hash("cheese"));
        assert_eq!(query_hash("x").len(), 16);
    }

    #[test]
    fn long_subjects_and_errors_are_clipped() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let long = "a".repeat(1_000);
            let mut e = entry(Kind::Write, "env:full", "vault_note");
            e.subject = Some((SubjectKind::Note, &long));
            e.detail = Some(call_detail(&json!({}), Some(&long), None));
            append(conn, &e)?;
            let row = &query(conn, &Query::default(), Utc::now())?.rows[0];
            assert!(row.subject_id.as_ref().unwrap().chars().count() <= MAX_SUBJECT_CHARS + 1);
            let err = row.detail.as_ref().unwrap()["error"].as_str().unwrap();
            assert!(err.chars().count() <= MAX_ERROR_CHARS + 1);
            Ok(())
        })
    }

    #[test]
    fn ids_have_the_trace_context_shape() {
        let (t, s) = (new_trace_id(), new_span_id());
        assert_eq!((t.len(), s.len()), (32, 16));
        assert!(t.bytes().chain(s.bytes()).all(|b| b.is_ascii_hexdigit()));
        assert_ne!(new_trace_id(), new_trace_id());
    }
}
