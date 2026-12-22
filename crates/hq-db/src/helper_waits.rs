//! Chats waiting for a helper slot (`sql/257_helper_waits.sql`). The start itself is not stored:
//! the chat is told when a slot frees, and the owner starts it with one tap.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// A wait older than this is forgotten.
pub const GIVE_UP_SECS: i64 = 24 * 60 * 60;

/// Remembers that `thread_id` waits. A later call keeps the first time, so its place in line stands.
pub fn note(conn: &Connection, thread_id: &str, now: i64) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO helper_waits (thread_id, since) VALUES (?1, ?2)",
        params![thread_id, now],
    )?;
    Ok(())
}

/// The chat that has waited longest, after forgetting the waits older than [`GIVE_UP_SECS`].
pub fn next(conn: &Connection, now: i64) -> Result<Option<String>> {
    conn.execute(
        "DELETE FROM helper_waits WHERE since < ?1",
        [now - GIVE_UP_SECS],
    )?;
    Ok(conn
        .query_row(
            "SELECT thread_id FROM helper_waits ORDER BY since, thread_id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn clear(conn: &Connection, thread_id: &str) -> Result<()> {
    conn.execute("DELETE FROM helper_waits WHERE thread_id = ?1", [thread_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[test]
    fn the_longest_wait_is_first_and_a_day_old_one_is_forgotten() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            note(c, "b", 200)?;
            note(c, "a", 300)?;
            note(c, "b", 999)?;
            assert_eq!(next(c, 400)?.as_deref(), Some("b"));
            clear(c, "b")?;
            assert_eq!(next(c, 400)?.as_deref(), Some("a"));
            assert_eq!(next(c, 301 + GIVE_UP_SECS)?, None);
            Ok(())
        })
        .unwrap();
    }
}
