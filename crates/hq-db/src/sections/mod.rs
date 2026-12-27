//! The section index: one row per heading of each note, so a search can answer with the part of a
//! note that says it. It lives in its own database beside `vault.db`, is made from the notes and
//! can be deleted at any time. Its name starts with `vault.db`, so backups and the standby copy
//! leave it behind.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

use crate::note_index::meta::{parse_front_matter, yaml_str, yaml_str_list};

pub mod split;
#[cfg(test)]
mod tests;

pub use split::{Kind, Section, split};

/// Added to the main database's file name.
const SUFFIX: &str = "-sections";
/// Changing what is stored means raising this: the index is emptied and made again.
const SHAPE: i64 = 1;

/// Where the section index of the database at `main` is kept.
pub fn path_beside(main: &Path) -> PathBuf {
    let mut name = main.file_name().unwrap_or_default().to_os_string();
    name.push(SUFFIX);
    main.with_file_name(name)
}

/// Open (and make, when missing or out of date) the section index at `path`.
pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path).context("open the section index")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    prepare(&conn)?;
    Ok(conn)
}

/// Make the tables, dropping an index of another shape.
pub fn prepare(conn: &Connection) -> Result<()> {
    let shape: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if shape == SHAPE {
        return Ok(());
    }
    conn.execute_batch(
        "DROP TABLE IF EXISTS notes;
         DROP TABLE IF EXISTS sections;
         DROP TABLE IF EXISTS sections_fts;
         CREATE TABLE notes (path TEXT PRIMARY KEY, hash TEXT NOT NULL);
         CREATE TABLE sections (
             id INTEGER PRIMARY KEY,
             path TEXT NOT NULL,
             heading TEXT NOT NULL,
             start_line INTEGER NOT NULL,
             end_line INTEGER NOT NULL,
             kind TEXT NOT NULL
         );
         CREATE INDEX sections_path ON sections (path);
         CREATE VIRTUAL TABLE sections_fts USING fts5(
             title, heading, body, tokenize='porter unicode61'
         );",
    )?;
    conn.pragma_update(None, "user_version", SHAPE)?;
    Ok(())
}

fn drop_note(index: &Connection, path: &str) -> Result<()> {
    index.execute(
        "DELETE FROM sections_fts WHERE rowid IN (SELECT id FROM sections WHERE path = ?1)",
        [path],
    )?;
    index.execute("DELETE FROM sections WHERE path = ?1", [path])?;
    index.execute("DELETE FROM notes WHERE path = ?1", [path])?;
    Ok(())
}

/// Put one note's sections in the index, replacing what it held for the note.
pub fn put(index: &Connection, path: &str, hash: &str, raw: &str) -> Result<()> {
    let front = hq_core::frontmatter_utils::split_frontmatter(raw.trim_start()).0;
    let fields = parse_front_matter(front);
    let stem = crate::search::title_from_path(path);
    let title = match yaml_str(&fields, "title") {
        Some(t) if !t.eq_ignore_ascii_case(&stem) => format!("{stem}. {t}"),
        _ => stem,
    };
    let tx = index.unchecked_transaction()?;
    drop_note(&tx, path)?;
    for section in split(raw, &yaml_str_list(&fields, "answers")) {
        tx.execute(
            "INSERT INTO sections (path, heading, start_line, end_line, kind)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                path,
                section.heading,
                i64::try_from(section.start_line)?,
                i64::try_from(section.end_line)?,
                section.kind.as_str(),
            ],
        )?;
        tx.execute(
            "INSERT INTO sections_fts (rowid, title, heading, body) VALUES (?1, ?2, ?3, ?4)",
            params![tx.last_insert_rowid(), title, section.heading, section.text],
        )?;
    }
    tx.execute(
        "INSERT INTO notes (path, hash) VALUES (?1, ?2)",
        params![path, hash],
    )?;
    tx.commit()?;
    Ok(())
}

/// What one pass of [`sync`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Synced {
    pub indexed: usize,
    pub removed: usize,
    /// Notes still out of date because the pass reached its limit.
    pub left: usize,
}

/// Bring the index up to what the main database has searchable, reading at most `limit` notes.
/// The main database's hashes say which notes changed, so an unchanged note is not read.
pub fn sync(index: &Connection, main: &Connection, vault: &Path, limit: usize) -> Result<Synced> {
    let held: HashMap<String, String> = index
        .prepare("SELECT path, hash FROM notes")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut stmt = main.prepare(
        "SELECT s.path, s.content_hash FROM sync_state s
           JOIN notes_fts_rows f ON f.path = s.path ORDER BY s.modified_at DESC",
    )?;
    let current: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;

    let mut done = Synced::default();
    let mut listed = std::collections::HashSet::new();
    for (path, hash) in &current {
        listed.insert(path.as_str());
        if held.get(path) == Some(hash) {
            continue;
        }
        if done.indexed >= limit {
            done.left += 1;
            continue;
        }
        match std::fs::read_to_string(vault.join(path)) {
            Ok(raw) => put(index, path, hash, &raw)?,
            // Gone or unreadable: nothing to answer with.
            Err(_) => drop_note(index, path)?,
        }
        done.indexed += 1;
    }
    for path in held.keys().filter(|p| !listed.contains(p.as_str())) {
        drop_note(index, path)?;
        done.removed += 1;
    }
    Ok(done)
}

/// A note's best section for a query.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub heading: String,
    pub start_line: usize,
    pub end_line: usize,
    /// The share of the query's subject words the section, its heading and its title hold.
    pub words: f64,
}

/// How well the best section answers: whether to believe it or say nothing was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strength {
    Strong,
    Weak,
    None,
}

impl Strength {
    pub fn as_str(self) -> &'static str {
        match self {
            Strength::Strong => "strong",
            Strength::Weak => "weak",
            Strength::None => "none",
        }
    }
}

/// The share of a query's words a section must hold to be a strong answer.
const STRONG: f64 = 0.75;

/// Judged over the first few hits, since the closest wording is not always first.
pub fn strength(hits: &[Hit]) -> Strength {
    let best = hits.iter().take(3).map(|h| h.words).fold(0.0, f64::max);
    if best >= STRONG {
        Strength::Strong
    } else if best > 0.0 {
        Strength::Weak
    } else {
        Strength::None
    }
}

/// Each note's best section for `query`, best first. Any word may match; a section with more of
/// them, or with them in the title, heading or a listed question, ranks higher.
pub fn search(index: &Connection, query: &str, limit: usize) -> Result<Vec<Hit>> {
    let asked = crate::search::content_words(query);
    let expression = crate::search::sanitize_fts_query_any(&asked);
    if expression.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let mut stmt = index.prepare(
        "SELECT s.path, s.heading, s.start_line, s.end_line, f.title, f.body
           FROM sections_fts f JOIN sections s ON s.id = f.rowid
          WHERE sections_fts MATCH ?1
          ORDER BY bm25(sections_fts, 4.0, 2.0, 1.0)
                   * (CASE s.kind WHEN 'answers' THEN 1.5 ELSE 1.0 END)
          LIMIT ?2",
    )?;
    // Several sections of one note can crowd the top, so read more rows than notes wanted.
    let rows = stmt.query_map(params![expression, i64::try_from(limit * 8)?], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
        ))
    })?;
    let mut seen = std::collections::HashSet::new();
    let mut hits = Vec::new();
    for row in rows {
        let (path, heading, start, end, title, body) = row?;
        if !seen.insert(path.clone()) {
            continue;
        }
        let words = crate::chat_snippet::coverage(&format!("{title} {heading} {body}"), query);
        hits.push(Hit {
            path,
            heading,
            start_line: usize::try_from(start).unwrap_or(1),
            end_line: usize::try_from(end).unwrap_or(1),
            words,
        });
        if hits.len() == limit {
            break;
        }
    }
    // Records kept for their own sake come after everything else, as in note search.
    hits.sort_by_key(|h| crate::search::is_background(&h.path));
    Ok(hits)
}

/// The hash the index holds for a note, to tell a stale row from a current one.
pub fn held_hash(index: &Connection, path: &str) -> Result<Option<String>> {
    Ok(index
        .query_row("SELECT hash FROM notes WHERE path = ?1", [path], |r| {
            r.get(0)
        })
        .optional()?)
}
