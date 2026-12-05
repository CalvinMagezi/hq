//! When the owner last had the main chat in front of them (`sql/176_chat_seen.sql`).
//!
//! A device that shows the chat sends a presence frame every 20 seconds; the server calls [`mark`]
//! then. Folding a topic by itself ([`super::auto_fold`]) leaves out every message written after
//! this moment, so nothing the owner has not read is ever hidden behind a card.

use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};

/// Records that the owner is looking at this chat at `at`. Never moves the mark backwards.
pub fn mark(conn: &Connection, thread_id: &str, at: DateTime<Utc>) -> Result<()> {
    conn.execute(
        "INSERT INTO chat_seen (thread_id, seen_at) VALUES (?1, ?2)
         ON CONFLICT(thread_id) DO UPDATE SET seen_at = excluded.seen_at
          WHERE excluded.seen_at > chat_seen.seen_at",
        params![thread_id, at.to_rfc3339()],
    )?;
    Ok(())
}

/// When the owner last had the chat in front of them, if ever.
pub fn seen_at(conn: &Connection, thread_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT seen_at FROM chat_seen WHERE thread_id = ?1",
            params![thread_id],
            |r| r.get(0),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::super::testkit;
    use super::*;

    #[test]
    fn the_mark_only_moves_forward() {
        let conn = testkit::migrated();
        let thread = crate::chat::main_thread(&conn).unwrap().thread_id;
        assert_eq!(seen_at(&conn, &thread).unwrap(), None);
        let t0: DateTime<Utc> = "2026-12-01T10:00:00Z".parse().unwrap();
        let t1: DateTime<Utc> = "2026-12-01T10:05:00Z".parse().unwrap();
        mark(&conn, &thread, t1).unwrap();
        mark(&conn, &thread, t0).unwrap();
        assert_eq!(
            seen_at(&conn, &thread).unwrap().as_deref(),
            Some("2026-12-01T10:05:00+00:00")
        );
    }
}
