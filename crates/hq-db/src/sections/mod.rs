//! The section index: one row per heading of each note, so a search can answer with the part of a
//! note that says it. It lives in its own database beside `vault.db`, is made from the notes and
//! can be deleted at any time. Its name starts with `vault.db`, so backups and the standby copy
//! leave it behind.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

use crate::note_index::meta::{parse_front_matter, yaml_str, yaml_str_list};

mod results;
pub mod split;
pub mod state;
#[cfg(test)]
mod tests;
mod vectors;

pub use results::results;
pub use split::{Kind, Section, split};
pub use vectors::{covered, pending, store};

/// Added to the main database's file name.
const SUFFIX: &str = "-sections";
/// Changing what is stored means raising this: the index is emptied and made again.
const SHAPE: i64 = 2;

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
         DROP TABLE IF EXISTS built;
         DROP TABLE IF EXISTS vectors;
         DROP TABLE IF EXISTS state_lines;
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
         CREATE TABLE built (at INTEGER NOT NULL);
         CREATE TABLE vectors (section_id INTEGER PRIMARY KEY, model TEXT NOT NULL, v BLOB NOT NULL);
         CREATE VIRTUAL TABLE sections_fts USING fts5(
             title, heading, body, tokenize='porter unicode61'
         );",
    )?;
    conn.execute_batch(state::TABLE)?;
    conn.pragma_update(None, "user_version", SHAPE)?;
    Ok(())
}

fn drop_note(index: &Connection, path: &str) -> Result<()> {
    index.execute(
        "DELETE FROM sections_fts WHERE rowid IN (SELECT id FROM sections WHERE path = ?1)",
        [path],
    )?;
    index.execute(
        "DELETE FROM vectors WHERE section_id IN (SELECT id FROM sections WHERE path = ?1)",
        [path],
    )?;
    index.execute("DELETE FROM sections WHERE path = ?1", [path])?;
    index.execute("DELETE FROM state_lines WHERE path = ?1", [path])?;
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
    state::store(&tx, path, raw)?;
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
    // Every searchable note, those outside the scanned folders included: they have no
    // `sync_state` row, only the cache's hash.
    let mut stmt = main.prepare(
        "SELECT f.path, COALESCE(s.content_hash, c.hash, '') FROM notes_fts_rows f
           LEFT JOIN sync_state s ON s.path = f.path
           LEFT JOIN vault_cache c ON c.path = f.path
          ORDER BY COALESCE(s.modified_at, c.mtime, 0) DESC, f.path",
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
            // Gone or unreadable: nothing to answer with, and not worth reading again until it
            // changes.
            Err(_) => put(index, path, hash, "")?,
        }
        done.indexed += 1;
    }
    for path in held.keys().filter(|p| !listed.contains(p.as_str())) {
        drop_note(index, path)?;
        done.removed += 1;
    }
    Ok(done)
}

/// Notes a search indexes on its way, about what a few saves leave behind. More is the daemon's
/// work, since it runs only on a charger.
pub const CATCH_UP: usize = 50;

/// One vault's section index: where its file is and where the notes are.
#[derive(Debug, Clone)]
pub struct SectionIndex {
    file: PathBuf,
    vault: PathBuf,
    with_replaced: bool,
}

/// What a search found in the index.
pub struct Answer {
    pub results: Vec<hq_core::types::SearchResult>,
    pub hits: Vec<Hit>,
    /// Replaced notes left out, each with the note that replaced it.
    pub held_back: Vec<(String, String)>,
    pub marks: state::Marks,
}

impl SectionIndex {
    /// The index of the vault at `vault`, beside its database.
    pub fn of_vault(vault: &Path) -> Self {
        Self {
            file: path_beside(&vault.join("_data").join("vault.db")),
            vault: vault.to_path_buf(),
            with_replaced: false,
        }
    }

    /// Who wrote each of these notes as it reads now. A note changed outside HQ, or never
    /// recorded, has no one to name and is left out.
    pub fn writers<'a>(
        &self,
        main: &Connection,
        paths: impl Iterator<Item = &'a str>,
    ) -> std::collections::HashMap<String, String> {
        paths
            .filter_map(|path| {
                let raw = std::fs::read_to_string(self.vault.join(path)).ok()?;
                let hash = crate::search::content_hash(&raw);
                let written = crate::provenance::current(main, path, &hash).ok()??;
                (written.actor_id != crate::provenance::UNKNOWN)
                    .then(|| (path.to_string(), written.actor_id))
            })
            .collect()
    }

    /// Whether a first build has finished.
    pub fn is_built(&self) -> Result<bool> {
        Ok(self.file.exists() && Self::built(&open(&self.file)?)?)
    }

    fn built(index: &Connection) -> Result<bool> {
        Ok(index.query_row("SELECT EXISTS (SELECT 1 FROM built)", [], |r| r.get(0))?)
    }

    /// Index up to `limit` changed notes, making the index when there is none.
    pub fn build(&self, main: &Connection, limit: usize) -> Result<Synced> {
        let index = open(&self.file)?;
        let done = sync(&index, main, &self.vault, limit)?;
        if done.left == 0 && !Self::built(&index)? {
            index.execute("INSERT INTO built (at) VALUES (unixepoch())", [])?;
        }
        Ok(done)
    }

    /// Sections with no vector from `model`, with the text to embed.
    pub fn unembedded(&self, model: &str, limit: usize) -> Result<Vec<(i64, String)>> {
        pending(&open(&self.file)?, model, limit)
    }

    /// Keep the vectors `model` made for sections.
    pub fn keep_vectors(&self, model: &str, made: &[(i64, Vec<f32>)]) -> Result<()> {
        let index = open(&self.file)?;
        let tx = index.unchecked_transaction()?;
        for (id, vector) in made {
            store(&tx, *id, model, vector)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Notes for `query` with each note's best section, the whole of what a reader needs, or
    /// `None` until the index is built. `meaning` is the query's vector and the model that made it.
    pub fn answer(
        &self,
        main: &Connection,
        query: &str,
        meaning: Option<(&[f32], &str)>,
        limit: usize,
    ) -> Result<Option<Answer>> {
        let Some(index) = self.ready(main)? else {
            return Ok(None);
        };
        let wide = limit.saturating_mul(2);
        // Sections carry their own vectors once nearly all have one; until then whole notes do.
        let by_section = match meaning {
            Some((_, model)) => covered(&index, model)?,
            None => false,
        };
        let hits = search(&index, query, meaning.filter(|_| by_section), wide)?;
        let by_note = match meaning.filter(|_| !by_section) {
            Some((vector, model)) => crate::search::semantic_search(main, vector, model, wide)?,
            None => Vec::new(),
        };
        let marks = state::marks(&index)?;
        let mut found = results(main, query, &hits, by_note, limit)?;
        let mut hits = hits;
        let mut held_back = Vec::new();
        if !self.with_replaced {
            found.retain(|r| match marks.replaced.get(&r.note_path) {
                Some(by) => {
                    held_back.push((r.note_path.clone(), by.clone()));
                    false
                }
                None => true,
            });
            hits.retain(|h| !marks.replaced.contains_key(&h.path));
        }
        Ok(Some(Answer {
            results: found,
            hits,
            held_back,
            marks,
        }))
    }

    /// The same index, answering with replaced notes too.
    pub fn with_replaced(mut self) -> Self {
        self.with_replaced = true;
        self
    }

    /// The state lines of the given kinds, with what they say about each note. `None` until the
    /// index is built.
    pub fn state(
        &self,
        main: &Connection,
        kinds: &[state::StateKind],
    ) -> Result<Option<state::Said>> {
        let Some(index) = self.ready(main)? else {
            return Ok(None);
        };
        Ok(Some((state::lines(&index, kinds)?, state::marks(&index)?)))
    }

    /// What the state lines say about the vault's notes. Empty until the index is built.
    pub fn marks(&self, main: &Connection) -> Result<state::Marks> {
        match self.ready(main)? {
            Some(index) => state::marks(&index),
            None => Ok(state::Marks::default()),
        }
    }

    /// The index to search, brought a little further up to date. `None` until a first build has
    /// finished, so no search answers from part of the vault.
    pub fn ready(&self, main: &Connection) -> Result<Option<Connection>> {
        if !self.file.exists() {
            return Ok(None);
        }
        let index = open(&self.file)?;
        if !Self::built(&index)? {
            return Ok(None);
        }
        // Catching up writes, and another search or the daemon may be writing. The index as it
        // is still answers, so a lost race never fails the search.
        if let Err(e) = sync(&index, main, &self.vault, CATCH_UP) {
            tracing::warn!(error = %e, "section index: searching without the latest saves");
        }
        Ok(Some(index))
    }
}

/// A note's best section for a query.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub heading: String,
    pub start_line: usize,
    pub end_line: usize,
    /// The section's text, or the listed question that matched.
    pub text: String,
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

/// Each note's best row of one kind for an FTS expression, best first.
fn ranked(
    index: &Connection,
    expression: &str,
    query: &str,
    kind: Kind,
    limit: usize,
) -> Result<Vec<Hit>> {
    // No column weights: in tests they changed nothing.
    let mut stmt = index.prepare(
        "SELECT s.path, s.heading, s.start_line, s.end_line, f.title, f.body
           FROM sections_fts f JOIN sections s ON s.id = f.rowid
          WHERE sections_fts MATCH ?1 AND s.kind = ?2
          ORDER BY bm25(sections_fts), s.path, s.start_line
          LIMIT ?3",
    )?;
    // Several sections of one note can crowd the top, so read more rows than notes wanted.
    let rows = stmt.query_map(
        params![expression, kind.as_str(), i64::try_from(limit * 8)?],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        },
    )?;
    let mut seen = std::collections::HashSet::new();
    let mut hits = Vec::new();
    for row in rows {
        let (path, heading, start, end, title, text) = row?;
        if !seen.insert(path.clone()) {
            continue;
        }
        let words = crate::chat_snippet::coverage(&format!("{title} {heading} {text}"), query);
        hits.push(Hit {
            path,
            heading,
            start_line: usize::try_from(start).unwrap_or(1),
            end_line: usize::try_from(end).unwrap_or(1),
            text,
            words,
        });
        if hits.len() == limit {
            break;
        }
    }
    Ok(hits)
}

/// The usual reciprocal rank fusion constant, as note search uses.
const RRF_K: f64 = 60.0;

/// Each note's best section for `query`, best first. Any word may match. Sections and listed
/// questions are ranked apart and a note takes the better of its two places, so listing questions
/// lets a note be found by them without outranking one that says the thing itself. With `meaning`,
/// closeness adds its own place. A note's section text is preferred to its question when both
/// matched, since it is what the reader wants to see.
pub fn search(
    index: &Connection,
    query: &str,
    meaning: Option<(&[f32], &str)>,
    limit: usize,
) -> Result<Vec<Hit>> {
    let asked = crate::search::content_words(query);
    let expression = crate::search::sanitize_fts_query_any(&asked);
    if expression.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let share = |place: usize| 1.0 / (RRF_K + place as f64 + 1.0);
    let mut merged: HashMap<String, (f64, Hit)> = HashMap::new();
    // A listed question counts one place below text that says the thing, so a tie goes to the text.
    for (kind, below) in [(Kind::Body, 0), (Kind::Answers, 1)] {
        for (place, hit) in ranked(index, &expression, query, kind, limit)?
            .into_iter()
            .enumerate()
        {
            let place = place + below;
            merged
                .entry(hit.path.clone())
                .and_modify(|(score, held)| {
                    *score = score.max(share(place));
                    held.words = held.words.max(hit.words);
                })
                .or_insert((share(place), hit));
        }
    }
    if let Some((vector, model)) = meaning {
        for (place, id) in vectors::nearest(index, vector, model, limit)?
            .into_iter()
            .enumerate()
        {
            let hit = vectors::hit(index, id, query)?;
            merged
                .entry(hit.path.clone())
                .and_modify(|(score, held)| {
                    *score += share(place);
                    held.words = held.words.max(hit.words);
                })
                .or_insert((share(place), hit));
        }
    }
    let mut scored: Vec<(f64, Hit)> = merged.into_values().collect();
    // Records kept for their own sake come after everything else, as in note search.
    scored.sort_by(|a, b| {
        crate::search::is_background(&a.1.path)
            .cmp(&crate::search::is_background(&b.1.path))
            .then_with(|| b.0.total_cmp(&a.0))
            .then_with(|| b.1.words.total_cmp(&a.1.words))
            .then_with(|| a.1.path.cmp(&b.1.path))
    });
    Ok(scored.into_iter().take(limit).map(|(_, hit)| hit).collect())
}

/// The hash the index holds for a note, to tell a stale row from a current one.
pub fn held_hash(index: &Connection, path: &str) -> Result<Option<String>> {
    Ok(index
        .query_row("SELECT hash FROM notes WHERE path = ?1", [path], |r| {
            r.get(0)
        })
        .optional()?)
}
