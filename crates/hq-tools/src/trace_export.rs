//! The ledger on disk: a file per closed month, and `trace_export` for a filtered copy.
//!
//! `run_monthly` is what the daily vault cleanup calls. For each month that has ended it appends
//! the month's rows to `_data/ledger/ledger-YYYY-MM.jsonl` (one JSON object a line, ids ascending),
//! flushes the file, and only then asks the database to drop rows past their retention
//! (`hq_db::ledger_keep`). Running it twice writes nothing twice: a file remembers the last id it
//! holds, and a half-written last line from a crash is cut off before more is added. Nothing is
//! pruned that is not already in the file.
//!
//! `_data` is a private folder of the vault, so no vault tool reads or lists these files. They are
//! made readable by the owner only (mode 0700 for the folder, 0600 for a file on unix). A row holds
//! names and ids and clipped task field values, never a note's text or a search's words.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hq_db::Database;
use hq_db::ledger::{self, Query, Row};
use hq_db::ledger_keep;
use hq_tool_api::registry::HqTool;
use rusqlite::Connection;
use serde_json::{Value, json};

/// Rows read from the database and written to a file at a time.
const PAGE: usize = 1000;
/// Rows a `trace_export` writes when the caller names no limit.
const DEFAULT_EXPORT_ROWS: usize = 10_000;

/// The folder the files live in, inside the vault's private `_data`.
pub fn ledger_dir(vault: &Path) -> PathBuf {
    vault.join("_data").join("ledger")
}

fn month_file(vault: &Path, month: &str) -> PathBuf {
    ledger_dir(vault).join(format!("ledger-{month}.jsonl"))
}

/// Make a folder only the owner can open.
fn private_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
    }
    #[cfg(not(unix))]
    fs::create_dir_all(path)?;
    Ok(())
}

/// Open a file for appending, readable by the owner only when it is new.
fn open_private(path: &Path) -> Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    Ok(opts.open(path)?)
}

fn line_of(row: &Row) -> Result<String> {
    Ok(serde_json::to_string(row)?)
}

/// The last id a month's file holds. A last line that is cut short (the process died mid-write)
/// is removed first, so the next append starts on a clean line.
fn last_id_in(path: &Path) -> Result<i64> {
    let Ok(text) = fs::read_to_string(path) else {
        return Ok(0);
    };
    let whole = match text.rfind('\n') {
        Some(i) => &text[..=i],
        None => "",
    };
    if whole.len() != text.len() {
        OpenOptions::new()
            .write(true)
            .open(path)?
            .set_len(whole.len() as u64)?;
    }
    let last = whole
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .and_then(|l| serde_json::from_str::<Value>(l).ok())
        .and_then(|v| v.get("id").and_then(Value::as_i64))
        .unwrap_or(0);
    Ok(last)
}

/// What one run did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Months that had rows added to their file.
    pub months_written: Vec<String>,
    pub rows_written: usize,
    /// Rows removed from the database, all of them already in a file.
    pub rows_pruned: usize,
}

/// Copy every closed month's new rows to its file, then prune what is past retention.
pub fn run_monthly(vault: &Path, conn: &Connection, now: DateTime<Utc>) -> Result<Report> {
    let mut report = Report::default();
    let months = ledger_keep::closed_months(conn, now)?;
    if months.is_empty() {
        return Ok(report);
    }
    private_dir(&ledger_dir(vault))?;
    for month in months {
        let path = month_file(vault, &month);
        let mut last = last_id_in(&path)?;
        let mut file = None;
        let mut added = 0;
        loop {
            let rows = ledger_keep::month_rows_after(conn, &month, last, PAGE)?;
            let Some(top) = rows.last().map(|r| r.id) else {
                break;
            };
            let out = match file.as_mut() {
                Some(f) => f,
                None => file.insert(open_private(&path)?),
            };
            let mut block = String::new();
            for row in &rows {
                block.push_str(&line_of(row)?);
                block.push('\n');
            }
            out.write_all(block.as_bytes())
                .with_context(|| format!("writing {}", path.display()))?;
            added += rows.len();
            last = top;
        }
        if let Some(f) = file {
            f.sync_all()?;
        }
        if added > 0 {
            report.months_written.push(month.clone());
            report.rows_written += added;
        }
        if last > 0 {
            report.rows_pruned += ledger_keep::prune_exported(conn, &month, last, now)?;
        }
    }
    Ok(report)
}

/// Write the rows a filter matches to one file under `_data/ledger/exports/`. Returns the path
/// relative to the vault, how many rows, and whether `max` cut it short.
pub fn export_filtered(
    vault: &Path,
    conn: &Connection,
    query: &Query,
    now: DateTime<Utc>,
    max: usize,
) -> Result<(String, usize, bool)> {
    let rows = ledger::export_rows(conn, query, now, max.saturating_add(1))?;
    let truncated = rows.len() > max;
    let rows = &rows[..rows.len().min(max)];
    let dir = ledger_dir(vault).join("exports");
    private_dir(&dir)?;
    let name = format!(
        "trace-{}-{}.jsonl",
        now.format("%Y%m%dT%H%M%SZ"),
        &ledger::new_trace_id()[..8]
    );
    let mut file = open_private(&dir.join(&name))?;
    let mut block = String::new();
    for row in rows {
        block.push_str(&line_of(row)?);
        block.push('\n');
    }
    file.write_all(block.as_bytes())?;
    file.sync_all()?;
    Ok((
        format!("_data/ledger/exports/{name}"),
        rows.len(),
        truncated,
    ))
}

pub struct TraceExportTool {
    db: Arc<Database>,
    vault: PathBuf,
}

impl TraceExportTool {
    pub fn new(db: Arc<Database>, vault: PathBuf) -> Self {
        Self { db, vault }
    }
}

fn text(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[async_trait]
impl HqTool for TraceExportTool {
    fn name(&self) -> &str {
        "trace_export"
    }

    fn description(&self) -> &str {
        "Copy ledger rows to a JSONL file on the owner's disk (`_data/ledger/exports/`), for \
         reading with other tools or keeping. Same filters as trace. Returns the path and the row \
         count, not the rows. The monthly files the daily cleanup writes are in `_data/ledger/`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "actor": { "type": "string", "description": "Exact actor id" },
                "client": { "type": "string", "description": "Part of the client's name" },
                "session": { "type": "string", "description": "An agent session handle (as_...)" },
                "trace_id": { "type": "string" },
                "batch_id": { "type": "string" },
                "tool": { "type": "string" },
                "kind": { "type": "string", "enum": ["write", "open", "search", "field_changed"] },
                "task": { "type": "string", "description": "A task id or display id" },
                "note": { "type": "string", "description": "A note path" },
                "since": { "type": "string", "description": "90m, 6h, 2d or a time (default 24h)" },
                "until": { "type": "string" },
                "limit": { "type": "integer", "description": "Most rows to write (default 10000, at most 50000)" }
            }
        })
    }

    fn category(&self) -> &str {
        "system"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("trace export, ledger export, audit file, jsonl, save what the agents did")
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let subject = match (text(&args, "task"), text(&args, "note")) {
            (Some(_), Some(_)) => anyhow::bail!("name a task or a note, not both"),
            (task, note) => task.or(note),
        };
        let query = Query {
            actor: text(&args, "actor"),
            client: text(&args, "client"),
            agent_session: text(&args, "session"),
            trace_id: text(&args, "trace_id"),
            batch_id: text(&args, "batch_id"),
            tool: text(&args, "tool"),
            kind: text(&args, "kind")
                .map(|k| ledger::parse_kind(&k))
                .transpose()?,
            subject,
            since: text(&args, "since"),
            until: text(&args, "until"),
            limit: None,
        };
        let max = args
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(DEFAULT_EXPORT_ROWS, |n| n as usize);
        let (db, vault) = (self.db.clone(), self.vault.clone());
        tokio::task::spawn_blocking(move || {
            let (path, rows, truncated) =
                db.with_conn(|conn| export_filtered(&vault, conn, &query, Utc::now(), max))?;
            Ok(json!({ "path": path, "rows": rows, "truncated": truncated }))
        })
        .await
        .map_err(|e| anyhow::anyhow!("the export did not finish: {e}"))?
    }
}

#[cfg(test)]
mod tests;
