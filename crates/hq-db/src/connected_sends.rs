//! The rows behind `sent_log` (`hq_tools::connected_work`): what went out through a connected tool,
//! and which file each upload to one holds.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How long both tables keep a row.
const KEEP_DAYS: i64 = 180;
/// Uploads looked through for one that a send names.
const RECENT_FILES: i64 = 500;

/// One file that went with a send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentFile {
    pub name: String,
    /// Vault-relative; `None` when it did not come from the vault.
    pub path: Option<String>,
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Send {
    pub at: String,
    pub server: String,
    #[serde(skip)]
    pub item: Option<String>,
    #[serde(skip)]
    pub actor: Option<String>,
    pub who: String,
    pub action: String,
    pub people: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<SentFile>,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One upload to a connected tool.
#[derive(Debug, Clone, PartialEq)]
pub struct Upload {
    pub at: String,
    pub server: String,
    pub who: String,
    pub name: String,
    pub path: Option<String>,
    pub bytes: u64,
    pub sha256: String,
    pub handle: Value,
}

fn cutoff(days: i64) -> String {
    stamp(chrono::Utc::now() - chrono::Duration::days(days))
}

/// The one spelling of a time in these tables, so text order is time order.
pub fn stamp(at: chrono::DateTime<chrono::Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn record_send(c: &Connection, s: &Send) -> Result<()> {
    c.execute(
        "INSERT INTO connected_sends
           (at, server, item, actor, who, action, people, subject, message_id, files, ok, error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            s.at,
            s.server,
            s.item,
            s.actor,
            s.who,
            s.action,
            s.people.join("\n"),
            s.subject,
            s.message_id,
            serde_json::to_string(&s.files)?,
            s.ok,
            s.error,
        ],
    )?;
    c.execute(
        "DELETE FROM connected_sends WHERE at < ?1",
        params![cutoff(KEEP_DAYS)],
    )?;
    Ok(())
}

/// Newest first, those of the last `days` days, at most `limit`.
pub fn recent(c: &Connection, days: i64, limit: usize) -> Result<Vec<Send>> {
    let mut stmt = c.prepare(
        "SELECT at, server, item, actor, who, action, people, subject, message_id, files, ok, error
         FROM connected_sends WHERE at >= ?1 ORDER BY id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![cutoff(days), limit as i64], |r| {
        let people: String = r.get(6)?;
        let files: String = r.get(9)?;
        Ok(Send {
            at: r.get(0)?,
            server: r.get(1)?,
            item: r.get(2)?,
            actor: r.get(3)?,
            who: r.get(4)?,
            action: r.get(5)?,
            people: people.lines().map(String::from).collect(),
            subject: r.get(7)?,
            message_id: r.get(8)?,
            files: serde_json::from_str(&files).unwrap_or_default(),
            ok: r.get(10)?,
            error: r.get(11)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn record_upload(c: &Connection, u: &Upload) -> Result<()> {
    c.execute(
        "INSERT INTO connected_files (at, server, who, name, path, bytes, sha256, handle)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            u.at,
            u.server,
            u.who,
            u.name,
            u.path,
            u.bytes as i64,
            u.sha256,
            u.handle.to_string(),
        ],
    )?;
    c.execute(
        "DELETE FROM connected_files WHERE at < ?1",
        params![cutoff(KEEP_DAYS)],
    )?;
    Ok(())
}

/// The latest uploads to `server`, newest first.
pub fn uploads(c: &Connection, server: &str) -> Result<Vec<Upload>> {
    let mut stmt = c.prepare(
        "SELECT at, server, who, name, path, bytes, sha256, handle
         FROM connected_files WHERE server = ?1 ORDER BY id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![server, RECENT_FILES], |r| {
        let handle: String = r.get(7)?;
        let bytes: i64 = r.get(5)?;
        Ok(Upload {
            at: r.get(0)?,
            server: r.get(1)?,
            who: r.get(2)?,
            name: r.get(3)?,
            path: r.get(4)?,
            bytes: bytes.max(0) as u64,
            sha256: r.get(6)?,
            handle: serde_json::from_str(&handle).unwrap_or(Value::Null),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
