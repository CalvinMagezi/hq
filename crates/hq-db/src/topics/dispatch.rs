//! Prompts the main chat passed to a topic's chat (`docs/TOPICS_CONTRACT.md` section 11). A row is
//! open from the moment the prompt is handed over until the topic chat's reply ends, so exactly one
//! line about it reaches the main chat.

use anyhow::Result;
use rusqlite::{Connection, params};

pub const DONE: &str = "done";
pub const FAILED: &str = "failed";
pub const STOPPED: &str = "stopped";

/// Records a prompt handed to the topic chat in `thread_id`.
pub fn record(conn: &Connection, topic_id: &str, thread_id: &str, now: &str) -> Result<String> {
    let id = format!("dsp-{}", uuid::Uuid::new_v4().simple());
    conn.execute(
        "INSERT INTO topic_dispatches (id, topic_id, thread_id, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![id, topic_id, thread_id, now],
    )?;
    Ok(id)
}

/// Whether a prompt handed to this chat is still open.
pub fn is_open(conn: &Connection, thread_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM topic_dispatches WHERE thread_id = ?1 AND status = 'running')",
        [thread_id],
        |r| r.get(0),
    )?)
}

/// Ends every open row of a chat with `status` and says how many there were. Two callers cannot
/// both get a count, so a reply that ends twice reports once.
pub fn close(conn: &Connection, thread_id: &str, status: &str, now: &str) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE topic_dispatches SET status = ?2, ended_at = ?3
          WHERE thread_id = ?1 AND status = 'running'",
        params![thread_id, status, now],
    )?)
}

/// Helpers of this chat that are still at work: their end is part of the work passed on.
pub fn helpers_working(conn: &Connection, thread_id: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM harness_sessions
          WHERE owner_thread = ?1 AND status = 'running' AND origin <> 'desktop'
            AND (last_agent_status IS NULL OR last_agent_status NOT IN ('idle', 'done'))",
        [thread_id],
        |r| r.get(0),
    )?)
}

/// Whether nothing was written in the chat since `before` (RFC 3339).
pub fn quiet_since(conn: &Connection, thread_id: &str, before: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM chat_messages WHERE thread_id = ?1 AND created_at > ?2)",
        params![thread_id, before],
        |r| r.get(0),
    )?)
}

/// The chats with an open row.
pub fn open_threads(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT thread_id FROM topic_dispatches WHERE status = 'running' ORDER BY thread_id",
    )?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Whether the latest thing the owner said in `thread_id` was off the record, so nothing of it may
/// be carried into another chat.
pub fn last_asked_off_record(conn: &Connection, thread_id: &str) -> Result<bool> {
    let off = conn
        .query_row(
            "SELECT off_record FROM chat_messages WHERE thread_id = ?1 AND role = 'user'
              ORDER BY created_at DESC, rowid DESC LIMIT 1",
            [thread_id],
            |r| r.get::<_, bool>(0),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })?;
    Ok(off.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[test]
    fn a_dispatch_closes_once() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            record(c, "t1", "chat-1", "2026-01-01T00:00:00Z")?;
            record(c, "t1", "chat-1", "2026-01-01T00:01:00Z")?;
            assert!(is_open(c, "chat-1")?);
            assert_eq!(open_threads(c)?, ["chat-1"]);
            assert_eq!(close(c, "chat-1", DONE, "2026-01-01T00:02:00Z")?, 2);
            assert_eq!(close(c, "chat-1", DONE, "2026-01-01T00:02:00Z")?, 0);
            assert!(!is_open(c, "chat-1")?);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn only_the_latest_question_decides_off_record() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let main = crate::chat::main_thread(c)?.thread_id;
            assert!(!last_asked_off_record(c, &main)?);
            let off = crate::chat::Marks {
                off_record: true,
                ..Default::default()
            };
            crate::chat::add_message_marked(c, &main, "user", "secret", None, None, &off)?;
            assert!(last_asked_off_record(c, &main)?);
            crate::chat::add_message(c, &main, "user", "plain")?;
            assert!(!last_asked_off_record(c, &main)?);
            Ok(())
        })
        .unwrap();
    }
}
