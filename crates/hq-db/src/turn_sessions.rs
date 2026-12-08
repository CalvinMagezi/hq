//! From a changed note to the chat turn that changed it, and back.
//!
//! A typed chat turn runs in one agent session, and every note HQ writes in it is recorded in
//! `note_provenance` against that session's id. This table adds the one missing link: which of the
//! owner's messages started the session. Nothing here guesses from times or text: a note whose
//! writer had no recorded turn has no link, and a message that was deleted since breaks it.

use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};

/// How long a link is kept. A note's own record lives as long as the note; a link older than this
/// is only a convenience that has outlived its use.
pub const RETENTION_DAYS: i64 = 365;

/// Most notes one turn's receipt lists, and the most it counts.
pub const MAX_LISTED: usize = 50;

/// Notes a turn changed, as the reply shows them: the count and the first few paths.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Receipt {
    pub count: usize,
    pub paths: Vec<String>,
}

/// Remember that `message_id` started `session_id`. A second call for the same session keeps the
/// first.
pub fn record(conn: &Connection, session_id: &str, message_id: &str) -> Result<()> {
    let (session_id, message_id) = (session_id.trim(), message_id.trim());
    if session_id.is_empty() || message_id.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO turn_sessions (session_id, message_id, started_at)
         VALUES (?1, ?2, ?3)",
        params![session_id, message_id, Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

/// The message that started `session_id`, when it still exists.
pub fn message_for_session(conn: &Connection, session_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT t.message_id FROM turn_sessions t
               JOIN chat_messages m ON m.message_id = t.message_id
              WHERE t.session_id = ?1",
            params![session_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// The sessions that ran the turn `message_id` started (one for a typed turn).
pub fn sessions_for_message(conn: &Connection, message_id: &str) -> Result<Vec<String>> {
    let mut sessions =
        conn.prepare("SELECT session_id FROM turn_sessions WHERE message_id = ?1")?;
    Ok(sessions
        .query_map(params![message_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// HQ's latest recorded version of each note the turn that `message_id` started wrote, newest
/// first, up to [`MAX_LISTED`]. A version the owner has since kept or undone is still listed.
pub fn turn_versions(
    conn: &Connection,
    message_id: &str,
) -> Result<Vec<crate::provenance::Provenance>> {
    let mut out: Vec<crate::provenance::Provenance> = Vec::new();
    for id in sessions_for_message(conn, message_id)? {
        for p in crate::provenance::for_session(conn, &id, MAX_LISTED)? {
            if !out.iter().any(|seen| seen.path == p.path) {
                out.push(p);
            }
        }
    }
    Ok(out)
}

/// The notes HQ wrote in the turn that `message_id` started: the latest version of each, counted
/// whether or not the owner has since kept or undone it, newest first. Empty when the turn wrote
/// none or its records are gone (a deleted note's record is dropped after a while).
pub fn receipt(conn: &Connection, message_id: &str, listed: usize) -> Result<Receipt> {
    let mut paths: Vec<String> = turn_versions(conn, message_id)?
        .into_iter()
        .map(|p| p.path)
        .collect();
    let count = paths.len();
    paths.truncate(listed);
    Ok(Receipt { count, paths })
}

/// Drop links older than [`RETENTION_DAYS`]. Returns how many went.
pub fn prune(conn: &Connection, retention_days: i64) -> Result<usize> {
    let cutoff = (Utc::now() - chrono::Duration::days(retention_days)).to_rfc3339();
    Ok(conn.execute(
        "DELETE FROM turn_sessions WHERE started_at < ?1",
        params![cutoff],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use crate::provenance::{Attribution, SourceKind};

    fn written_by(conn: &Connection, path: &str, hash: &str, session: &str) {
        crate::provenance::record(
            conn,
            path,
            hash,
            &Attribution {
                actor_id: Some("hq"),
                source_kind: Some(SourceKind::Agent),
                session_id: Some(session),
                task_id: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn a_note_leads_to_its_turn_and_a_turn_to_its_notes() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let t = crate::chat::main_thread(c)?;
            let m = crate::chat::add_message(c, &t.thread_id, "user", "save this")?;
            record(c, "s-1", &m.message_id)?;
            written_by(c, "Notebooks/a.md", "h1", "s-1");
            written_by(c, "Notebooks/a.md", "h2", "s-1");
            written_by(c, "Notebooks/b.md", "h3", "s-1");
            // A note from another turn is not in this turn's receipt.
            written_by(c, "Notebooks/c.md", "h4", "s-other");

            assert_eq!(
                message_for_session(c, "s-1")?.as_deref(),
                Some(m.message_id.as_str())
            );
            assert_eq!(message_for_session(c, "s-other")?, None);

            let r = receipt(c, &m.message_id, 5)?;
            assert_eq!(r.count, 2, "two notes, though a was written twice");
            assert!(r.paths.contains(&"Notebooks/a.md".to_string()));
            assert!(!r.paths.contains(&"Notebooks/c.md".to_string()));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_receipt_counts_every_note_but_lists_only_the_first_few() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let t = crate::chat::main_thread(c)?;
            let m = crate::chat::add_message(c, &t.thread_id, "user", "x")?;
            record(c, "s-1", &m.message_id)?;
            for i in 0..4 {
                written_by(c, &format!("n{i}.md"), &format!("h{i}"), "s-1");
            }
            let r = receipt(c, &m.message_id, 2)?;
            assert_eq!((r.count, r.paths.len()), (4, 2));
            assert_eq!(receipt(c, "no-such-message", 2)?, Receipt::default());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_deleted_message_breaks_the_link_and_the_first_link_for_a_session_stands() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let t = crate::chat::main_thread(c)?;
            let m1 = crate::chat::add_message(c, &t.thread_id, "user", "one")?;
            let m2 = crate::chat::add_message(c, &t.thread_id, "user", "two")?;
            record(c, "s-1", &m1.message_id)?;
            record(c, "s-1", &m2.message_id)?;
            assert_eq!(
                message_for_session(c, "s-1")?.as_deref(),
                Some(m1.message_id.as_str())
            );
            c.execute(
                "DELETE FROM chat_messages WHERE message_id = ?1",
                params![m1.message_id],
            )?;
            assert_eq!(message_for_session(c, "s-1")?, None);
            // Blank ids record nothing.
            record(c, " ", &m2.message_id)?;
            record(c, "s-2", "")?;
            let n: i64 = c.query_row("SELECT COUNT(*) FROM turn_sessions", [], |r| r.get(0))?;
            assert_eq!(n, 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn old_links_are_pruned_and_recent_ones_stay() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            record(c, "new", "m-new")?;
            c.execute(
                "INSERT INTO turn_sessions (session_id, message_id, started_at)
                 VALUES ('old', 'm-old', '2020-01-01T00:00:00+00:00')",
                [],
            )?;
            assert_eq!(prune(c, RETENTION_DAYS)?, 1);
            let n: i64 = c.query_row("SELECT COUNT(*) FROM turn_sessions", [], |r| r.get(0))?;
            assert_eq!(n, 1);
            Ok(())
        })
        .unwrap();
    }
}
