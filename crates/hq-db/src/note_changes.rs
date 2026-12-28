//! The list of what changed in the notes (`sql/286_note_changes.sql`). The write recorder and the
//! vault watcher add to it; `vault_changes` reads it from where a reader last confirmed.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// The most of a writer's reason that is kept, in characters.
const MAX_REASON_CHARS: usize = 160;
/// A note first seen by the watcher with a file time older than this is not news: it is a
/// first index or a rebuild.
const FIRST_SIGHT_DAYS: i64 = 7;

/// What happened to a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Written,
    Moved,
    Removed,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Written => "written",
            Kind::Moved => "moved",
            Kind::Removed => "removed",
        }
    }
}

/// One change as it happened.
#[derive(Debug, Clone, Default)]
pub struct New<'a> {
    pub path: &'a str,
    pub actor: Option<&'a str>,
    pub hash: Option<&'a str>,
    pub reason: Option<&'a str>,
    pub from_path: Option<&'a str>,
    pub private: bool,
}

/// One change as it was listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub seq: i64,
    pub path: String,
    pub kind: String,
    pub actor: Option<String>,
    pub at: String,
    pub reason: Option<String>,
    pub from_path: Option<String>,
    pub area: String,
    pub private: bool,
}

/// The part of the vault a note belongs to: its folder under `Notebooks`, with the project's name
/// for a project.
pub fn area_of(path: &str) -> String {
    let inside = path.strip_prefix("Notebooks/").unwrap_or(path);
    let mut parts = inside.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("Projects"), Some(project), Some(_)) => format!("Projects/{project}"),
        (Some(folder), Some(_), _) => folder.to_string(),
        _ => "(top)".to_string(),
    }
}

/// Areas HQ writes to as it goes about its own work. They are counted, not listed.
pub fn is_housekeeping(area: &str) -> bool {
    let top = area.split('/').next().unwrap_or(area);
    matches!(
        top,
        "_system" | "_data" | "HQ" | "Exports" | "_trash" | "Models"
    )
}

fn note_like(path: &str) -> bool {
    path.ends_with(".md")
        && !path.starts_with("_data/")
        && !path.split('/').any(|part| part.starts_with('.'))
}

struct Last {
    seq: i64,
    kind: String,
    actor: Option<String>,
    hash: Option<String>,
    private: bool,
}

fn last(conn: &Connection, path: &str) -> Result<Option<Last>> {
    Ok(conn
        .query_row(
            "SELECT seq, kind, actor, hash, private FROM note_changes
              WHERE path = ?1 ORDER BY seq DESC LIMIT 1",
            [path],
            |r| {
                Ok(Last {
                    seq: r.get(0)?,
                    kind: r.get(1)?,
                    actor: r.get(2)?,
                    hash: r.get(3)?,
                    private: r.get(4)?,
                })
            },
        )
        .optional()?)
}

fn insert(conn: &Connection, kind: Kind, new: &New<'_>) -> Result<()> {
    let reason: Option<String> = new.reason.map(|r| {
        r.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(MAX_REASON_CHARS)
            .collect()
    });
    conn.execute(
        "INSERT INTO note_changes (path, kind, actor, at, hash, reason, from_path, area, private)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            new.path,
            kind.as_str(),
            new.actor,
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            new.hash,
            reason.filter(|r| !r.is_empty()),
            new.from_path,
            area_of(new.path),
            new.private,
        ],
    )?;
    Ok(())
}

/// Add one change, unless it is the one already at the head of this note's rows: the watcher and
/// the write recorder both see a tool's write.
pub fn record(conn: &Connection, kind: Kind, new: &New<'_>) -> Result<()> {
    if !note_like(new.path) {
        return Ok(());
    }
    let last = last(conn, new.path)?;
    if let Some(last) = &last {
        let same = match kind {
            Kind::Removed => last.kind == Kind::Removed.as_str(),
            _ => last.kind != Kind::Removed.as_str() && last.hash.as_deref() == new.hash,
        };
        if same {
            if last.actor.is_none() && new.actor.is_some() {
                conn.execute(
                    "UPDATE note_changes SET actor = ?2, reason = COALESCE(reason, ?3) WHERE seq = ?1",
                    params![last.seq, new.actor, new.reason],
                )?;
            }
            return Ok(());
        }
    }
    let mut new = new.clone();
    // A note that is gone keeps the mark it had.
    if kind == Kind::Removed {
        new.private |= last.is_some_and(|l| l.private);
    }
    insert(conn, kind, &new)
}

/// What the watcher saw: a note with new text, by nobody it can name. `first_sight` is a note the
/// index never had, and `mtime` the file's own time.
pub fn seen_written(
    conn: &Connection,
    path: &str,
    hash: &str,
    private: bool,
    first_sight: bool,
    mtime: Option<i64>,
) -> Result<()> {
    let old = mtime
        .is_some_and(|at| chrono::Utc::now().timestamp() - at > FIRST_SIGHT_DAYS * 24 * 60 * 60);
    if first_sight && old {
        return Ok(());
    }
    record(
        conn,
        Kind::Written,
        &New {
            path,
            hash: Some(hash),
            private,
            ..New::default()
        },
    )
}

/// What the watcher saw: a note that is gone. A move already listed says where it went.
pub fn seen_removed(conn: &Connection, path: &str) -> Result<()> {
    let moved_away: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM note_changes m
                         WHERE m.kind = 'moved' AND m.from_path = ?1
                           AND m.seq > COALESCE((SELECT MAX(seq) FROM note_changes WHERE path = ?1), 0))",
        [path],
        |r| r.get(0),
    )?;
    if moved_away {
        return Ok(());
    }
    record(
        conn,
        Kind::Removed,
        &New {
            path,
            ..New::default()
        },
    )
}

/// The number of the newest change, or 0 when there is none.
pub fn head(conn: &Connection) -> Result<i64> {
    Ok(
        conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM note_changes", [], |r| {
            r.get(0)
        })?,
    )
}

/// The number to read after to get everything from `cutoff` on.
pub fn before(conn: &Connection, cutoff: chrono::DateTime<chrono::Utc>) -> Result<i64> {
    let cutoff = cutoff.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let first: Option<i64> = conn.query_row(
        "SELECT MIN(seq) FROM note_changes WHERE at >= ?1",
        [cutoff],
        |r| r.get(0),
    )?;
    match first {
        Some(seq) => Ok(seq - 1),
        None => head(conn),
    }
}

/// When the oldest change in the list happened. Nothing before it is known.
pub fn starts(conn: &Connection) -> Result<Option<String>> {
    let first: Option<String> = conn
        .query_row(
            "SELECT at FROM note_changes ORDER BY seq LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(first)
}

/// Whether the note's front matter marks it private.
pub fn is_private(raw: &str) -> bool {
    let front = hq_core::frontmatter_utils::split_frontmatter(raw.trim_start()).0;
    crate::note_index::meta::yaml_str(
        &crate::note_index::meta::parse_front_matter(front),
        "audience",
    )
    .is_some_and(|a| a.eq_ignore_ascii_case("private"))
}

/// The changes after `seq`, oldest first, in `area` (and what is under it) when given. Read in
/// pages of `page` rows.
pub fn after(conn: &Connection, seq: i64, area: Option<&str>, page: usize) -> Result<Vec<Change>> {
    let mut stmt = conn.prepare_cached(
        "SELECT seq, path, kind, actor, at, reason, from_path, area, private FROM note_changes
          WHERE seq > ?1 AND (?2 IS NULL OR area = ?2 OR substr(area, 1, length(?2) + 1) = ?2 || '/')
          ORDER BY seq LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![seq, area, i64::try_from(page)?], |r| {
        Ok(Change {
            seq: r.get(0)?,
            path: r.get(1)?,
            kind: r.get(2)?,
            actor: r.get(3)?,
            at: r.get(4)?,
            reason: r.get(5)?,
            from_path: r.get(6)?,
            area: r.get(7)?,
            private: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Where `reader` last confirmed reading to.
pub fn confirmed(conn: &Connection, reader: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT seen_seq FROM note_change_readers WHERE reader = ?1",
            [reader],
            |r| r.get(0),
        )
        .optional()?)
}

/// Record that `reader` has read up to `seq`. A place already passed is kept.
pub fn confirm(conn: &Connection, reader: &str, seq: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO note_change_readers (reader, seen_seq, confirmed_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(reader) DO UPDATE SET
           seen_seq = max(seen_seq, excluded.seen_seq), confirmed_at = excluded.confirmed_at",
        params![reader, seq, chrono::Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("../sql/286_note_changes.sql"))
            .unwrap();
        conn
    }

    fn write(conn: &Connection, path: &str, hash: &str, actor: Option<&str>) {
        record(
            conn,
            Kind::Written,
            &New {
                path,
                hash: Some(hash),
                actor,
                ..New::default()
            },
        )
        .unwrap();
    }

    #[test]
    fn one_write_seen_twice_is_one_row_and_keeps_its_author() {
        let conn = db();
        let path = "Notebooks/Projects/Lantern/plan.md";
        write(&conn, path, "h1", None);
        write(&conn, path, "h1", Some("scout"));
        write(&conn, path, "h1", None);
        let rows = after(&conn, 0, None, 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].actor.as_deref(), Some("scout"));
        assert_eq!(rows[0].area, "Projects/Lantern");

        write(&conn, path, "h2", None);
        assert_eq!(after(&conn, rows[0].seq, None, 10).unwrap().len(), 1);
    }

    #[test]
    fn a_move_is_one_change_and_a_removal_keeps_the_private_mark() {
        let conn = db();
        record(
            &conn,
            Kind::Moved,
            &New {
                path: "Notebooks/Areas/new.md",
                from_path: Some("Notebooks/old.md"),
                hash: Some("h"),
                ..New::default()
            },
        )
        .unwrap();
        seen_removed(&conn, "Notebooks/old.md").unwrap();
        seen_written(&conn, "Notebooks/Areas/new.md", "h", false, true, None).unwrap();
        assert_eq!(after(&conn, 0, None, 10).unwrap().len(), 1);

        seen_written(&conn, "Notebooks/quiet.md", "q", true, false, None).unwrap();
        seen_removed(&conn, "Notebooks/quiet.md").unwrap();
        let gone = after(&conn, 0, None, 10).unwrap().pop().unwrap();
        assert!(gone.private && gone.kind == "removed", "{gone:?}");
    }

    #[test]
    fn an_old_note_seen_for_the_first_time_is_not_news() {
        let conn = db();
        let long_ago = chrono::Utc::now().timestamp() - 30 * 24 * 60 * 60;
        seen_written(&conn, "Notebooks/a.md", "h", false, true, Some(long_ago)).unwrap();
        assert!(after(&conn, 0, None, 10).unwrap().is_empty());
    }

    #[test]
    fn an_area_takes_what_is_under_it_and_readers_keep_their_own_place() {
        let conn = db();
        write(&conn, "Notebooks/Projects/Lantern/a.md", "1", None);
        write(&conn, "Notebooks/Projects/LanternX/b.md", "2", None);
        assert_eq!(
            after(&conn, 0, Some("Projects/Lantern"), 10).unwrap().len(),
            1
        );
        assert_eq!(after(&conn, 0, Some("Projects"), 10).unwrap().len(), 2);
        confirm(&conn, "one", 2).unwrap();
        confirm(&conn, "one", 1).unwrap();
        assert_eq!(confirmed(&conn, "one").unwrap(), Some(2));
        assert_eq!(confirmed(&conn, "two").unwrap(), None);
    }
}
