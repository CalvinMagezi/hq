//! Helper starts waiting for a slot (`sql/256_helper_waits.sql`), longest waiting first.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// A wait older than this is given up.
pub const GIVE_UP_SECS: i64 = 24 * 60 * 60;

/// The most starts one chat keeps in line.
pub const MAX_PER_CHAT: i64 = 20;

/// One start in line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub id: i64,
    pub thread_id: String,
    pub since: i64,
    /// The start's arguments as JSON. `None`: the chat is only told that a slot is free.
    pub args: Option<String>,
    /// The start ran under the strict sandbox narrowing, and runs under it again.
    pub narrowed: bool,
    /// The owner approved it on the tainted-launch card.
    pub approved: bool,
}

/// Puts a start in line. The same start asked twice keeps its first place. False when the chat
/// already has [`MAX_PER_CHAT`] in line.
pub fn note(
    conn: &Connection,
    thread_id: &str,
    args: Option<&str>,
    narrowed: bool,
    approved: bool,
    now: i64,
) -> Result<bool> {
    let in_line: i64 = conn.query_row(
        "SELECT COUNT(*) FROM helper_waits WHERE thread_id = ?1",
        [thread_id],
        |r| r.get(0),
    )?;
    if in_line >= MAX_PER_CHAT {
        return Ok(false);
    }
    conn.execute(
        "INSERT OR IGNORE INTO helper_waits (thread_id, since, args, narrowed, approved)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![thread_id, now, args, narrowed, approved],
    )?;
    Ok(true)
}

/// Gives the starts `from` put in line since `since` to `to`, whose helpers they are.
pub fn move_since(conn: &Connection, from: &str, to: &str, since: i64) -> Result<()> {
    conn.execute(
        "UPDATE OR IGNORE helper_waits SET thread_id = ?2 WHERE thread_id = ?1 AND since >= ?3",
        params![from, to, since],
    )?;
    Ok(())
}

/// Every start in line that is not being run, longest waiting first.
pub fn list(conn: &Connection) -> Result<Vec<Wait>> {
    let mut stmt = conn.prepare(
        "SELECT id, thread_id, since, args, narrowed, approved FROM helper_waits
          WHERE claimed = 0 ORDER BY since, id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Wait {
            id: r.get(0)?,
            thread_id: r.get(1)?,
            since: r.get(2)?,
            args: r.get(3)?,
            narrowed: r.get(4)?,
            approved: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Claims a start to run it. False when it is gone or already claimed, so it must not be run.
pub fn claim(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE helper_waits SET claimed = 1 WHERE id = ?1 AND claimed = 0",
        [id],
    )? > 0)
}

/// Gives a claimed start its old place back. Nothing happens when a stop removed it meanwhile.
pub fn release(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("UPDATE helper_waits SET claimed = 0 WHERE id = ?1", [id])?;
    Ok(())
}

/// Takes a start out of the line for good. False when a stop had already removed it.
pub fn finish(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM helper_waits WHERE id = ?1", [id])? > 0)
}

/// Removes the starts that waited longer than [`GIVE_UP_SECS`] and names their chats.
pub fn expire(conn: &Connection, now: i64) -> Result<Vec<String>> {
    let cutoff = now - GIVE_UP_SECS;
    // A claimed row this old was cut off by a restart: it may have started, so nothing is said.
    conn.execute(
        "DELETE FROM helper_waits WHERE since < ?1 AND claimed = 1",
        [cutoff],
    )?;
    let mut stmt = conn.prepare("DELETE FROM helper_waits WHERE since < ?1 RETURNING thread_id")?;
    let mut threads = stmt
        .query_map([cutoff], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    threads.sort();
    threads.dedup();
    Ok(threads)
}

/// Whether `thread_id` has a start in line.
pub fn waiting(conn: &Connection, thread_id: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM helper_waits WHERE thread_id = ?1 LIMIT 1",
            [thread_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Drops what `thread_id` has in line: the owner stopped that chat.
pub fn clear_thread(conn: &Connection, thread_id: &str) -> Result<usize> {
    Ok(conn.execute("DELETE FROM helper_waits WHERE thread_id = ?1", [thread_id])?)
}

/// Drops every start in line: the owner stopped everything.
pub fn clear_all(conn: &Connection) -> Result<usize> {
    Ok(conn.execute("DELETE FROM helper_waits", [])?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[test]
    fn the_longest_wait_is_first_and_a_day_old_one_is_given_up() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            assert!(note(c, "b", Some("{\"n\":1}"), true, false, 200)?);
            assert!(note(c, "a", None, false, false, 300)?);
            // The same start again keeps its place; another one from that chat joins the line.
            assert!(note(c, "b", Some("{\"n\":1}"), false, false, 999)?);
            assert!(note(c, "b", Some("{\"n\":2}"), false, true, 400)?);
            let line = list(c)?;
            assert_eq!(
                line.iter().map(|w| w.since).collect::<Vec<_>>(),
                [200, 300, 400]
            );
            assert!(line[0].narrowed && !line[0].approved);
            assert!(claim(c, line[0].id)?);
            assert!(
                !claim(c, line[0].id)?,
                "a claimed start cannot be run twice"
            );
            assert_eq!(list(c)?.len(), 2);
            assert!(waiting(c, "b")?);
            release(c, line[0].id)?;
            assert_eq!(list(c)?[0].since, 200);
            assert!(expire(c, 200 + GIVE_UP_SECS)?.is_empty());
            assert_eq!(expire(c, 301 + GIVE_UP_SECS)?, ["a", "b"]);
            assert!(waiting(c, "b")? && !waiting(c, "a")?);
            let left = list(c)?;
            assert!(claim(c, left[0].id)?);
            assert_eq!(clear_thread(c, "b")?, 1);
            release(c, left[0].id)?;
            assert!(!finish(c, left[0].id)?, "a stop removed it");
            assert!(list(c)?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn one_chat_cannot_fill_the_line_without_end() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            for n in 0..MAX_PER_CHAT {
                assert!(note(c, "a", Some(&n.to_string()), false, false, n)?);
            }
            assert!(!note(c, "a", Some("one more"), false, false, 99)?);
            assert!(note(c, "b", None, false, false, 99)?);
            assert_eq!(clear_all(c)?, MAX_PER_CHAT as usize + 1);
            Ok(())
        })
        .unwrap();
    }
}
