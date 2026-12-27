//! The note index: what the Vault's lists show about each note, kept in `vault.db` so a list is
//! a query, not a walk of every file.
//!
//! The files are the truth. The reconcile pass (`search::reconcile`, driven by the vault watcher
//! and the scheduled full scan) writes a row whenever a note's text, size or time differs from
//! its row, and removes it when the note goes. Readers use the index only while
//! [`is_complete`] says a full pass has finished at least once; before that (a fresh upgrade, a
//! rebuilt database) they walk the disk as they always did.
//!
//! Who wrote a note is not stored here (see `sql/182_note_index.sql`).

mod answers;
pub mod guesses;
pub mod links;
pub mod meta;
pub mod moves;

use anyhow::Result;
use chrono::DateTime;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde_json::Value;

const COMPLETE_KEY: &str = "complete_at";

/// Words that put a note in the work and review lists, owned by the caller (the Vault API), so
/// the index query and the walk it replaces cannot drift apart.
#[derive(Debug, Clone, Copy)]
pub struct Buckets<'a> {
    pub review_statuses: &'a [&'a str],
    pub work_types: &'a [&'a str],
    pub done_statuses: &'a [&'a str],
}

fn folder_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Write the row for a note whose text is `raw`. `mtime` is the file's, in seconds.
pub fn upsert(conn: &Connection, rel: &str, raw: &str, mtime: i64, hash: &str) -> Result<()> {
    let fields = meta::fields_from_text(rel, raw);
    let meta_json = serde_json::to_string(&fields.value)?;
    conn.execute(
        "INSERT INTO note_index
            (path, folder, title, mtime, size, hash, pinned, note_type, status, visibility,
             decision_needed, listed, meta)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(path) DO UPDATE SET
           folder = excluded.folder, title = excluded.title, mtime = excluded.mtime,
           size = excluded.size, hash = excluded.hash, pinned = excluded.pinned,
           note_type = excluded.note_type, status = excluded.status,
           visibility = excluded.visibility, decision_needed = excluded.decision_needed,
           listed = excluded.listed, meta = excluded.meta",
        params![
            rel,
            folder_of(rel),
            fields.title,
            mtime,
            raw.len() as i64,
            hash,
            fields.pinned,
            fields.note_type,
            fields.status,
            fields.visibility,
            fields.decision_needed,
            !meta::is_unlisted(rel),
            meta_json,
        ],
    )?;
    links::replace(conn, rel, raw)?;
    Ok(())
}

/// Like [`upsert`], but only when the row is missing or differs from the file in text or time.
/// What a scan calls for a note whose search rows are already current: it fills the table the
/// first time and picks up a touched file without re-parsing the rest.
pub fn ensure(conn: &Connection, rel: &str, raw: &str, mtime: i64, hash: &str) -> Result<()> {
    let row: Option<(String, i64)> = conn
        .query_row(
            "SELECT hash, mtime FROM note_index WHERE path = ?1",
            [rel],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match row {
        // Until a full pass has parsed every note's links, a current row may still lack them.
        Some((h, m)) if h == hash && m == mtime => {
            if !links::filled(conn) {
                links::replace(conn, rel, raw)?;
            }
            Ok(())
        }
        _ => upsert(conn, rel, raw, mtime, hash),
    }
}

/// Remove a note's row. Returns how many rows went.
pub fn remove(conn: &Connection, rel: &str) -> Result<usize> {
    links::remove(conn, rel)?;
    guesses::remove(conn, rel)?;
    Ok(conn.execute("DELETE FROM note_index WHERE path = ?1", [rel])?)
}

/// Record that a pass over the whole of `Notebooks` finished with nothing left unread.
pub fn mark_complete(conn: &Connection) -> Result<()> {
    links::mark_filled(conn)?;
    conn.execute(
        "INSERT INTO note_index_state (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![COMPLETE_KEY, chrono::Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

/// Whether a full pass has finished, so the table holds every note.
pub fn is_complete(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT 1 FROM note_index_state WHERE key = ?1",
        [COMPLETE_KEY],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// Listed notes, all of them.
pub fn count(conn: &Connection) -> Result<usize> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM note_index WHERE listed = 1",
        [],
        |r| r.get::<_, i64>(0),
    )? as usize)
}

/// Listed notes in `folder` and everything below it.
pub fn count_under(conn: &Connection, folder: &str) -> Result<usize> {
    let folder = folder.trim_matches('/');
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM note_index
          WHERE listed = 1 AND (folder = ?1 OR (folder >= ?2 AND folder < ?3))",
        params![folder, format!("{folder}/"), format!("{folder}0")],
        |r| r.get(0),
    )?;
    Ok(n as usize)
}

fn rows(conn: &Connection, where_sql: &str, args: Vec<String>, limit: usize) -> Result<Vec<Value>> {
    let sql = format!(
        "SELECT meta, mtime FROM note_index WHERE listed = 1 AND {where_sql}
          ORDER BY mtime DESC, path ASC LIMIT {}",
        limit.min(i64::MAX as usize)
    );
    let mut stmt = conn.prepare(&sql)?;
    let found = stmt.query_map(params_from_iter(args), |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut out = Vec::new();
    for row in found {
        let (meta_json, mtime) = row?;
        let Ok(Value::Object(mut value)) = serde_json::from_str::<Value>(&meta_json) else {
            continue;
        };
        let at = DateTime::from_timestamp(mtime, 0).unwrap_or_default();
        value.insert("mtime".into(), Value::String(at.to_rfc3339()));
        out.push(Value::Object(value));
    }
    Ok(out)
}

fn marks(n: usize) -> String {
    vec!["?"; n].join(", ")
}

/// The newest listed notes.
pub fn recent(conn: &Connection, limit: usize) -> Result<Vec<Value>> {
    rows(conn, "1 = 1", Vec::new(), limit)
}

/// The path of every note with `pinned: true`, or `None` until a full pass has finished, so a
/// caller knows to look at the files instead.
pub fn pinned_paths(conn: &Connection) -> Result<Option<Vec<String>>> {
    if !is_complete(conn) {
        return Ok(None);
    }
    let mut stmt = conn.prepare("SELECT path FROM note_index WHERE pinned = 1")?;
    let paths = stmt.query_map([], |r| r.get(0))?;
    Ok(Some(paths.collect::<rusqlite::Result<_>>()?))
}

/// The newest notes with `pinned: true`.
pub fn pinned(conn: &Connection, limit: usize) -> Result<Vec<Value>> {
    rows(conn, "pinned = 1", Vec::new(), limit)
}

fn review_sql(b: &Buckets) -> (String, Vec<String>) {
    let sql = format!(
        "(IFNULL(visibility, '') <> 'activity' AND (IFNULL(status, '') IN ({}) \
          OR decision_needed = 1 OR note_type = 'review'))",
        marks(b.review_statuses.len())
    );
    (
        sql,
        b.review_statuses.iter().map(|s| s.to_string()).collect(),
    )
}

/// The newest notes that wait on the owner: a review status, a decision asked for, or type
/// `review`, and not an activity note.
pub fn review(conn: &Connection, b: &Buckets, limit: usize) -> Result<Vec<Value>> {
    let (sql, args) = review_sql(b);
    rows(conn, &sql, args, limit)
}

/// The newest open work: a task or decision that is not done and not waiting on review.
pub fn work(conn: &Connection, b: &Buckets, limit: usize) -> Result<Vec<Value>> {
    let (review, mut args) = review_sql(b);
    let sql = format!(
        "IFNULL(visibility, '') <> 'activity' AND note_type IN ({}) \
         AND IFNULL(status, '') NOT IN ({}) AND NOT {review}",
        marks(b.work_types.len()),
        marks(b.done_statuses.len())
    );
    let mut all: Vec<String> = b.work_types.iter().map(|s| s.to_string()).collect();
    all.extend(b.done_statuses.iter().map(|s| s.to_string()));
    all.append(&mut args);
    rows(conn, &sql, all, limit)
}

#[cfg(test)]
mod tests;
