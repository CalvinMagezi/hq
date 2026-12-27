//! The last few versions of a vault note, kept so a change can be read as a diff and a bad edit
//! put back (`sql/250_note_versions.sql`).
//!
//! A version is added by the write path that knows who is writing (the same places that record
//! provenance), and the version an agent is about to replace is seeded first, so the agent's own
//! change always has a "before". Who wrote it is taken from that write path, never from the
//! note. This table decides nothing about trust: `note_provenance` does, and is not read or
//! changed here.
//!
//! Bounded on purpose: 20 versions a note, 90 days, 50 MB of earlier text in all, 64 KB a
//! version. A version over the size cap keeps its hash and size and no text. Two rows of a note
//! outlast the last two limits: its newest, and the newest earlier one that has text, so there is
//! always something to put back however large the vault grows.

use anyhow::Result;
use chrono::{Duration, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use crate::provenance::{Attribution, UNKNOWN};

/// Largest text kept for one version.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
/// Versions kept for one note.
pub const KEEP_VERSIONS: i64 = 20;
/// Days a version older than the newest is kept.
pub const KEEP_DAYS: i64 = 90;
/// Earlier text kept across every note, oldest versions going first.
pub const MAX_TOTAL_BYTES: i64 = 50 * 1024 * 1024;
/// Most bytes of diff text one call returns, so a reply always fits the gateway.
pub const MAX_DIFF_BYTES: usize = 12_000;
/// Lines of unchanged text shown around a change.
const CONTEXT: usize = 2;
/// Above this many cells a line-by-line comparison is not attempted: the whole differing middle
/// is shown as one removal and one addition.
const MAX_CELLS: usize = 2_000_000;

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// One kept version of a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Version {
    pub id: i64,
    pub path: String,
    pub content_hash: String,
    pub actor: String,
    pub source_kind: String,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    pub trace_id: Option<String>,
    pub at: String,
    pub size_bytes: i64,
    /// Whether the text of this version is still kept.
    pub has_text: bool,
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Version> {
    Ok(Version {
        id: row.get(0)?,
        path: row.get(1)?,
        content_hash: row.get(2)?,
        actor: row.get(3)?,
        source_kind: row.get(4)?,
        session_id: row.get(5)?,
        task_id: row.get(6)?,
        trace_id: row.get(7)?,
        at: row.get(8)?,
        size_bytes: row.get(9)?,
        has_text: row.get::<_, i64>(10)? != 0,
    })
}

fn clean(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

fn latest_hash(conn: &Connection, path: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT content_hash FROM note_versions WHERE path = ?1 ORDER BY id DESC LIMIT 1",
            [path],
            |r| r.get(0),
        )
        .optional()?)
}

fn insert(
    conn: &Connection,
    path: &str,
    raw: &str,
    who: &Attribution<'_>,
    trace_id: Option<&str>,
) -> Result<bool> {
    let hash = crate::search::content_hash(raw);
    if latest_hash(conn, path)?.as_deref() == Some(hash.as_str()) {
        return Ok(false);
    }
    let kept = (raw.len() <= MAX_TEXT_BYTES).then_some(raw);
    conn.execute(
        "INSERT INTO note_versions
           (path, content_hash, actor, source_kind, session_id, task_id, trace_id, at, size_bytes, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            path,
            hash,
            clean(who.actor_id).unwrap_or(UNKNOWN),
            who.source_kind.unwrap_or(crate::provenance::SourceKind::Unknown).as_str(),
            clean(who.session_id),
            clean(who.task_id),
            clean(trace_id),
            now(),
            raw.len() as i64,
            kept,
        ],
    )?;
    prune_path(conn, path)?;
    prune_total(conn)?;
    Ok(true)
}

/// A note now has the text `raw`, written by `who`. Adds a version unless the newest one already
/// has this exact text. Returns whether a version was added.
pub fn record(
    conn: &Connection,
    path: &str,
    raw: &str,
    who: &Attribution<'_>,
    trace_id: Option<&str>,
) -> Result<bool> {
    if path.trim().is_empty() {
        return Ok(false);
    }
    insert(conn, path, raw, who, trace_id)
}

/// A note with the text `raw` is about to be replaced, and nobody has recorded that text yet
/// (the owner edited it outside HQ's tools, or it predates this table). Keep it as a version
/// whose writer is unknown, so the change that follows has a "before". Does nothing when the
/// newest version already is this text.
pub fn seed(conn: &Connection, path: &str, raw: &str) -> Result<bool> {
    if path.trim().is_empty() {
        return Ok(false);
    }
    insert(conn, path, raw, &Attribution::default(), None)
}

/// The kept versions of a note, newest first.
pub fn list(conn: &Connection, path: &str, limit: usize) -> Result<Vec<Version>> {
    let mut stmt = conn.prepare(concat!(
        "SELECT id, path, content_hash, actor, source_kind, session_id, task_id, trace_id, at, ",
        "size_bytes, text IS NOT NULL FROM note_versions WHERE path = ?1 ORDER BY id DESC LIMIT ?2"
    ))?;
    let rows = stmt.query_map(params![path, limit as i64], from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One version of a note by `reference`: its id, or the start of its hash (at least 6 characters).
pub fn find(conn: &Connection, path: &str, reference: &str) -> Result<Option<Version>> {
    let reference = reference.trim();
    // A short run of digits is an id; six or more characters are the start of a hash.
    if reference.len() < 6
        && let Ok(id) = reference.parse::<i64>()
    {
        return Ok(conn
            .query_row(
                concat!(
                    "SELECT id, path, content_hash, actor, source_kind, session_id, task_id, ",
                    "trace_id, at, size_bytes, text IS NOT NULL FROM note_versions ",
                    "WHERE path = ?1 AND id = ?2"
                ),
                params![path, id],
                from_row,
            )
            .optional()?);
    }
    // A hash is `b3:` and hex, as `vault_read` reports it; the prefix may be left off.
    let reference = reference.strip_prefix("b3:").unwrap_or(reference);
    if reference.len() < 6 || !reference.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let mut stmt = conn.prepare(concat!(
        "SELECT id, path, content_hash, actor, source_kind, session_id, task_id, trace_id, at, ",
        "size_bytes, text IS NOT NULL FROM note_versions WHERE path = ?1 ",
        "AND substr(content_hash, 4, ?2) = ?3 ORDER BY id DESC LIMIT 2"
    ))?;
    let found: Vec<Version> = stmt
        .query_map(
            params![path, reference.len() as i64, reference.to_lowercase()],
            from_row,
        )?
        .collect::<rusqlite::Result<_>>()?;
    // Two different versions starting the same way is not a reference to either.
    Ok(match found.as_slice() {
        [only] => Some(only.clone()),
        [first, second] if first.content_hash == second.content_hash => Some(first.clone()),
        _ => None,
    })
}

/// The text of a version, when it is still kept.
pub fn text_of(conn: &Connection, id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT text FROM note_versions WHERE id = ?1", [id], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional()?
        .flatten())
}

/// The version kept just before `version`.
pub fn before(conn: &Connection, version: &Version) -> Result<Option<Version>> {
    Ok(conn
        .query_row(
            concat!(
                "SELECT id, path, content_hash, actor, source_kind, session_id, task_id, trace_id, ",
                "at, size_bytes, text IS NOT NULL FROM note_versions ",
                "WHERE path = ?1 AND id < ?2 ORDER BY id DESC LIMIT 1"
            ),
            params![version.path, version.id],
            from_row,
        )
        .optional()?)
}

/// Keep at most [`KEEP_VERSIONS`] versions of a note and none older than [`KEEP_DAYS`] days
/// except the newest and the newest earlier one that has text.
pub fn prune_path(conn: &Connection, path: &str) -> Result<usize> {
    let cutoff =
        (Utc::now() - Duration::days(KEEP_DAYS)).to_rfc3339_opts(SecondsFormat::Millis, true);
    let beyond_count = conn.execute(
        "DELETE FROM note_versions WHERE path = ?1 AND id NOT IN
           (SELECT id FROM note_versions WHERE path = ?1 ORDER BY id DESC LIMIT ?2)",
        params![path, KEEP_VERSIONS],
    )?;
    let too_old = conn.execute(
        "DELETE FROM note_versions WHERE path = ?1 AND at < ?2
           AND id != (SELECT MAX(id) FROM note_versions WHERE path = ?1)
           AND id IS NOT (SELECT MAX(id) FROM note_versions WHERE path = ?1 AND text IS NOT NULL
                            AND id < (SELECT MAX(id) FROM note_versions WHERE path = ?1))",
        params![path, cutoff],
    )?;
    Ok(beyond_count + too_old)
}

/// Keep the earlier text of every note under [`MAX_TOTAL_BYTES`], dropping the oldest versions
/// first. Newest versions are the notes as they are and are not counted, and each note keeps one
/// earlier text even when those alone pass the limit.
pub fn prune_total(conn: &Connection) -> Result<usize> {
    prune_to(conn, MAX_TOTAL_BYTES)
}

fn prune_to(conn: &Connection, cap: i64) -> Result<usize> {
    let mut earlier: i64 = conn.query_row(
        "SELECT COALESCE(SUM(size_bytes), 0) FROM note_versions
          WHERE text IS NOT NULL
            AND id NOT IN (SELECT MAX(id) FROM note_versions GROUP BY path)",
        [],
        |r| r.get(0),
    )?;
    if earlier <= cap {
        return Ok(0);
    }
    let mut dropped = 0;
    // What may go: an earlier text with a later earlier text of the same note.
    let mut stmt = conn.prepare(
        "WITH newest AS (SELECT MAX(id) AS id FROM note_versions GROUP BY path),
              earlier AS (SELECT id, path, size_bytes FROM note_versions
                           WHERE text IS NOT NULL AND id NOT IN (SELECT id FROM newest))
         SELECT id, size_bytes FROM earlier
          WHERE id NOT IN (SELECT MAX(id) FROM earlier GROUP BY path)
          ORDER BY id ASC",
    )?;
    let oldest: Vec<(i64, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, size) in oldest {
        if earlier <= cap {
            break;
        }
        dropped += conn.execute("DELETE FROM note_versions WHERE id = ?1", [id])?;
        earlier -= size;
    }
    Ok(dropped)
}

/// A note moved: its versions follow it.
pub fn move_path(conn: &Connection, from: &str, to: &str) -> Result<()> {
    if from == to {
        return Ok(());
    }
    conn.execute(
        "UPDATE note_versions SET path = ?2 WHERE path = ?1",
        [from, to],
    )?;
    Ok(())
}

/// A note was deleted: its text goes with it, as the earlier text kept for Undo does.
pub fn forget_path(conn: &Connection, path: &str) -> Result<usize> {
    Ok(conn.execute("DELETE FROM note_versions WHERE path = ?1", [path])?)
}

/// Who wrote a version was wiped from `note_provenance` on request: wipe it here too. The text
/// stays, as the note itself does.
pub fn redact(conn: &Connection, path: &str, content_hash: &str) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE note_versions
            SET actor = 'redacted', source_kind = 'unknown', session_id = NULL, task_id = NULL,
                trace_id = NULL
          WHERE path = ?1 AND content_hash = ?2",
        [path, content_hash],
    )?)
}

/// What changed between two texts, as a compact line diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diff {
    pub added: usize,
    pub removed: usize,
    /// Hunks, each led by `@@ line N @@` (the line in the older text). `-` lines left, `+` lines
    /// arrived, two lines of context around each.
    pub text: String,
    /// The text was cut at [`MAX_DIFF_BYTES`].
    pub clipped: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Same,
    Del,
    Ins,
}

/// The line-by-line difference of two texts. A text with no difference returns no hunks.
pub fn diff(older: &str, newer: &str) -> Diff {
    let a: Vec<&str> = older.lines().collect();
    let b: Vec<&str> = newer.lines().collect();
    let ops = ops(&a, &b);
    let added = ops.iter().filter(|(op, _)| *op == Op::Ins).count();
    let removed = ops.iter().filter(|(op, _)| *op == Op::Del).count();

    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, (op, _))| *op != Op::Same)
        .map(|(i, _)| i)
        .collect();
    let mut shown = vec![false; ops.len()];
    for i in &changed {
        let from = i.saturating_sub(CONTEXT);
        let to = (i + CONTEXT + 1).min(ops.len());
        for slot in &mut shown[from..to] {
            *slot = true;
        }
    }

    // The line in the older text each op sits at (1-based).
    let mut old_line = Vec::with_capacity(ops.len());
    let mut n = 1;
    for (op, _) in &ops {
        old_line.push(n);
        if *op != Op::Ins {
            n += 1;
        }
    }

    let mut text = String::new();
    let mut clipped = false;
    let mut i = 0;
    'out: while i < ops.len() {
        if !shown[i] {
            i += 1;
            continue;
        }
        let header = format!("@@ line {} @@\n", old_line[i]);
        if text.len() + header.len() > MAX_DIFF_BYTES {
            clipped = true;
            break;
        }
        text.push_str(&header);
        while i < ops.len() && shown[i] {
            let (op, line) = ops[i];
            let mark = match op {
                Op::Same => ' ',
                Op::Del => '-',
                Op::Ins => '+',
            };
            let row = format!("{mark}{line}\n");
            if text.len() + row.len() > MAX_DIFF_BYTES {
                clipped = true;
                break 'out;
            }
            text.push_str(&row);
            i += 1;
        }
    }
    Diff {
        added,
        removed,
        text,
        clipped,
    }
}

/// The edit script from `a` to `b`: common start and end are trimmed, the middle is compared by
/// longest common subsequence, or taken whole when it is too large to compare.
fn ops<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<(Op, &'a str)> {
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let max_end = a.len().min(b.len()) - start;
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take(max_end)
        .take_while(|(x, y)| x == y)
        .count();
    let (mid_a, mid_b) = (&a[start..a.len() - end], &b[start..b.len() - end]);

    let mut out: Vec<(Op, &str)> = a[..start].iter().map(|l| (Op::Same, *l)).collect();
    if (mid_a.len() + 1) * (mid_b.len() + 1) > MAX_CELLS {
        out.extend(mid_a.iter().map(|l| (Op::Del, *l)));
        out.extend(mid_b.iter().map(|l| (Op::Ins, *l)));
    } else {
        let (n, m) = (mid_a.len(), mid_b.len());
        let width = m + 1;
        // lcs[i * width + j]: longest common subsequence of mid_a[i..] and mid_b[j..].
        let mut lcs = vec![0u32; (n + 1) * width];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i * width + j] = if mid_a[i] == mid_b[j] {
                    lcs[(i + 1) * width + j + 1] + 1
                } else {
                    lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && mid_a[i] == mid_b[j] {
                out.push((Op::Same, mid_a[i]));
                i += 1;
                j += 1;
            } else if i < n && (j == m || lcs[(i + 1) * width + j] >= lcs[i * width + j + 1]) {
                out.push((Op::Del, mid_a[i]));
                i += 1;
            } else {
                out.push((Op::Ins, mid_b[j]));
                j += 1;
            }
        }
    }
    out.extend(a[a.len() - end..].iter().map(|l| (Op::Same, *l)));
    out
}

#[cfg(test)]
mod tests;
