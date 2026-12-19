//! The wikilinks between notes, kept beside the note index (`sql/235_note_links.sql`).
//!
//! A wikilink names a note by file name (`[[Plan-2026-12-19]]`, `[[Notebooks/Teams/x/plan|the plan]]`),
//! so a row stores the name, lowercased and without `.md`, and a link is turned into paths only
//! when it is read: every note in the index with that file name. Two notes with one name both
//! answer, which is the same ambiguity a reader of the vault has.
//!
//! The rows are rebuilt from the note's text each time the note index writes the note, and
//! dropped with it. `links_filled` says a full pass has written them for every note, which
//! matters once: a database that had a note index before this table existed has notes whose
//! links nobody has parsed yet.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

const FILLED_KEY: &str = "links_filled_at";
/// Links kept per note: a note that links to hundreds of names is a list, not a trail to follow.
const MAX_LINKS_PER_NOTE: usize = 64;
/// Paths one name or one note may lead to, so a very common name cannot flood a result.
const MAX_PATHS: usize = 12;

/// The name a wikilink points at, as stored: the last path part, without a heading or alias,
/// without `.md`, lowercased. `None` for an empty or unusable link.
pub fn target_name(inner: &str) -> Option<String> {
    let before_alias = inner.split(['|', '#']).next().unwrap_or("");
    let name = before_alias.trim().rsplit('/').next().unwrap_or("").trim();
    let name = name.strip_suffix(".md").unwrap_or(name).trim();
    (!name.is_empty() && name.chars().count() <= 200).then(|| name.to_lowercase())
}

/// Every wikilink target in `text`, in order of first mention and without repeats. Code fences are
/// not skipped: a link written in one is still a name the author typed.
pub fn targets_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("]]") else { break };
        let inner = &after[..close];
        // A link never spans lines; a stray `[[` must not swallow the paragraph after it, so
        // reading goes on just past that opener.
        if inner.contains('\n') || inner.contains("[[") {
            rest = after;
            continue;
        }
        if let Some(name) = target_name(inner)
            && !out.contains(&name)
        {
            out.push(name);
            if out.len() >= MAX_LINKS_PER_NOTE {
                break;
            }
        }
        rest = &after[close + 2..];
    }
    out
}

/// Replace the links of `rel` with those in `text`.
pub fn replace(conn: &Connection, rel: &str, text: &str) -> Result<()> {
    let names = targets_in(text);
    conn.execute("DELETE FROM note_links WHERE source = ?1", [rel])?;
    let mut insert =
        conn.prepare_cached("INSERT OR IGNORE INTO note_links (source, target) VALUES (?1, ?2)")?;
    for name in names {
        insert.execute(params![rel, name])?;
    }
    Ok(())
}

/// Drop the links a note wrote. Links other notes make *to* it stay: they name it by file name
/// and would point at it again if it came back.
pub fn remove(conn: &Connection, rel: &str) -> Result<()> {
    conn.execute("DELETE FROM note_links WHERE source = ?1", [rel])?;
    Ok(())
}

/// The lowercased file name a note answers to.
pub fn stem_of(rel: &str) -> String {
    let file = rel.rsplit('/').next().unwrap_or(rel);
    file.strip_suffix(".md").unwrap_or(file).to_lowercase()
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
                    A stray [[ never closes\nbut [[Other note]] does. [[ ]] is empty.";
        assert_eq!(targets_in(text), ["plan-a", "plan-b", "other note"]);
    }

    #[test]
    fn a_link_that_spans_lines_is_not_a_link() {
        assert!(targets_in("[[one\ntwo]]").is_empty());
    }

    #[test]
    fn links_resolve_both_ways_and_name_clashes_answer_with_every_note() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("../../sql/182_note_index.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../../sql/235_note_links.sql"))
            .unwrap();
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
