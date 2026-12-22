//! The one link index: what each note links to, and the other names each note answers to, kept
//! beside the note index (`sql/235_note_links.sql`, `sql/254_note_aliases.sql`).
//!
//! Links are read by the grammar every other part of HQ uses (`hq_vault::links`): wikilinks and
//! markdown links, not the ones inside code. A row stores the last part of the target, folded and
//! without `.md`, so it says which notes a link *could* mean. What it does mean is decided by the
//! reader, against every note's path and aliases (`hq_tools::vault::linked`), because that changes
//! when a note with the same name appears.
//!
//! The rows are rebuilt from the note's text each time the note index writes the note, and
//! dropped with it. `filled` says a full pass has written them for every note, which matters
//! once: a database filled by an earlier version of this reader must be read again.

use std::collections::HashMap;

use anyhow::Result;
use hq_vault::links::{aliases_of, fold, target_names};
use rusqlite::{Connection, OptionalExtension, params};

/// The key names the reader's version: raising it makes the next full pass read every note again.
const FILLED_KEY: &str = "links_filled_v2";
/// Paths one name or one note may lead to, so a very common name cannot flood a result.
const MAX_PATHS: usize = 12;

/// The name a link target is stored under: its last path part, folded, without `.md`. `None` for
/// an empty or unusable target.
pub fn target_key(target: &str) -> Option<String> {
    let name = target.trim().rsplit('/').next().unwrap_or("").trim();
    let folded = fold(name);
    let name = folded.strip_suffix(".md").unwrap_or(&folded).trim();
    (!name.is_empty() && name.chars().count() <= 200).then(|| name.to_string())
}

/// Every link target in `text` as [`target_key`] stores it, in order of first mention and without
/// repeats.
pub fn targets_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in target_names(text) {
        if let Some(key) = target_key(&name)
            && !out.contains(&key)
        {
            out.push(key);
        }
    }
    out
}

/// Replace the links and aliases of `rel` with those in `text`.
pub fn replace(conn: &Connection, rel: &str, text: &str) -> Result<()> {
    conn.execute("DELETE FROM note_links WHERE source = ?1", [rel])?;
    let mut insert =
        conn.prepare_cached("INSERT OR IGNORE INTO note_links (source, target) VALUES (?1, ?2)")?;
    for name in targets_in(text) {
        insert.execute(params![rel, name])?;
    }
    conn.execute("DELETE FROM note_aliases WHERE path = ?1", [rel])?;
    let mut insert =
        conn.prepare_cached("INSERT OR IGNORE INTO note_aliases (path, alias) VALUES (?1, ?2)")?;
    for alias in aliases_of(text) {
        insert.execute(params![rel, alias])?;
    }
    Ok(())
}

/// The aliases of every indexed note that has any.
pub fn all_aliases(conn: &Connection) -> Result<HashMap<String, Vec<String>>> {
    let mut stmt = conn.prepare("SELECT path, alias FROM note_aliases")?;
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (path, alias) = row?;
        out.entry(path).or_default().push(alias);
    }
    Ok(out)
}

/// The notes holding a link stored under any of `keys`.
pub fn sources_of(conn: &Connection, keys: &[String]) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached("SELECT source FROM note_links WHERE target = ?1")?;
    let mut out: Vec<String> = Vec::new();
    for key in keys {
        for source in stmt.query_map([key], |r| r.get::<_, String>(0))? {
            out.push(source?);
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// The indexed time and size of every note, to tell which files changed since.
pub fn stamps(conn: &Connection) -> Result<HashMap<String, (i64, i64)>> {
    let mut stmt = conn.prepare("SELECT path, mtime, size FROM note_index")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Drop the links a note wrote. Links other notes make *to* it stay: they name it by file name
/// and would point at it again if it came back.
pub fn remove(conn: &Connection, rel: &str) -> Result<()> {
    conn.execute("DELETE FROM note_links WHERE source = ?1", [rel])?;
    conn.execute("DELETE FROM note_aliases WHERE path = ?1", [rel])?;
    Ok(())
}

/// The file name a note answers to, as [`target_key`] stores it.
pub fn stem_of(rel: &str) -> String {
    target_key(rel).unwrap_or_default()
}

/// Escapes `%`, `_` and the escape character for a `LIKE ... ESCAPE '\'` pattern.
fn like_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The indexed notes a wikilink name leads to.
pub fn paths_named(conn: &Connection, name: &str) -> Result<Vec<String>> {
    let escaped = like_escape(name);
    let mut stmt = conn.prepare_cached(
        "SELECT path FROM note_index
          WHERE lower(path) = ?1 || '.md' OR lower(path) LIKE '%/' || ?2 || '.md' ESCAPE '\\'
          ORDER BY path LIMIT ?3",
    )?;
    let rows = stmt
        .query_map(params![name, escaped, MAX_PATHS as i64], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(rows)
}

/// The notes `rel` links to, resolved to paths.
pub fn outlinks(conn: &Connection, rel: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached("SELECT target FROM note_links WHERE source = ?1")?;
    let names = stmt
        .query_map([rel], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out: Vec<String> = Vec::new();
    for name in names {
        for path in paths_named(conn, &name)? {
            if path != rel && !out.contains(&path) {
                out.push(path);
            }
        }
        if out.len() >= MAX_PATHS {
            break;
        }
    }
    out.truncate(MAX_PATHS);
    Ok(out)
}

/// The notes that link to `rel` by its file name.
pub fn backlinks(conn: &Connection, rel: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT source FROM note_links WHERE target = ?1 AND source <> ?2 ORDER BY source LIMIT ?3",
    )?;
    let rows = stmt
        .query_map(params![stem_of(rel), rel, MAX_PATHS as i64], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(rows)
}

/// Whether a full pass has parsed the links of every note.
pub fn filled(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT 1 FROM note_index_state WHERE key = ?1",
        [FILLED_KEY],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// Record that a full pass finished with every note's links written.
pub fn mark_filled(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT INTO note_index_state (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![FILLED_KEY, chrono::Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_stored_by_file_name_without_alias_heading_or_extension() {
        let text = "See [[Plan-A]], [[Notebooks/Teams/t/Plan-B.md|the plan]] and [[Plan-A#Risks]].\n\
                    A [markdown one](../Other%20note.md) counts, a [site](https://example.com) and \
                    `[[in code]]` do not.";
        assert_eq!(targets_in(text), ["plan-a", "plan-b", "other note"]);
    }

    #[test]
    fn links_resolve_both_ways_and_name_clashes_answer_with_every_note() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        for path in [
            "Notebooks/Teams/t/Plan.md",
            "Notebooks/Teams/t/Report.md",
            "Notebooks/Other/Plan.md",
            "Notebooks/Teams/t/Plan_x.md",
        ] {
            conn.execute(
                "INSERT INTO note_index (path, folder, title, mtime, size, hash, meta)
                 VALUES (?1, '', ?1, 0, 0, '', '{}')",
                [path],
            )
            .unwrap();
        }
        replace(
            &conn,
            "Notebooks/Teams/t/Report.md",
            "Built on [[plan]] and [[Plan_x]].",
        )
        .unwrap();
        let out = outlinks(&conn, "Notebooks/Teams/t/Report.md").unwrap();
        assert_eq!(
            out,
            [
                "Notebooks/Other/Plan.md",
                "Notebooks/Teams/t/Plan.md",
                "Notebooks/Teams/t/Plan_x.md"
            ]
        );
        // `_` is a literal in the name, not a wildcard: `Plan_x` does not answer to `planax`.
        assert!(paths_named(&conn, "planax").unwrap().is_empty());
        assert_eq!(
            backlinks(&conn, "Notebooks/Teams/t/Plan.md").unwrap(),
            ["Notebooks/Teams/t/Report.md"]
        );
        replace(&conn, "Notebooks/Teams/t/Report.md", "No links now.").unwrap();
        assert!(
            outlinks(&conn, "Notebooks/Teams/t/Report.md")
                .unwrap()
                .is_empty()
        );
    }
}
