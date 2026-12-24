//! When the owner last had a chat in front of them (`sql/176_chat_seen.sql`): the main chat, or a
//! topic's own.
//!
//! A device that shows a chat sends a presence frame every 20 seconds, and once more when it stops;
//! the server calls [`mark`] then. Folding a topic by itself ([`super::auto_fold`]) leaves out every
//! message written in the main chat after this moment, so nothing the owner has not read is ever
//! hidden behind a card. In a topic's chat the same moment tells what is new ([`has_unseen`]).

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

/// Whether HQ wrote something in the chat since the owner last looked at it, or last wrote in it.
/// (`+role` keeps SQLite on the chat's own index, see [`super::chat::last_reply_at`].)
/// HQ's own notes on steering a helper do not count: they are progress, not an answer.
pub fn has_unseen(conn: &Connection, thread_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM chat_messages m
             WHERE m.thread_id = ?1 AND +m.role = 'assistant' AND m.off_record = 0
               AND m.created_at > MAX(
                     COALESCE((SELECT seen_at FROM chat_seen WHERE thread_id = ?1), ''),
                     COALESCE((SELECT MAX(created_at) FROM chat_messages
                                WHERE thread_id = ?1 AND +role = 'user'), ''))
               AND NOT (json_valid(m.meta)
                        AND COALESCE(json_extract(m.meta, '$.work.kind'), '') = 'driver_update'))",
        params![thread_id],
        |r| r.get(0),
    )?)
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

    #[test]
    fn a_reply_is_new_until_the_chat_is_looked_at() {
        let conn = testkit::migrated();
        let (thread, ids) = testkit::main_with_messages(&conn, 2);
        let look = |at: &str| mark(&conn, &thread, at.parse().unwrap()).unwrap();
        assert!(has_unseen(&conn, &thread).unwrap(), "never looked at");
        look("2026-12-01T10:00:30Z");
        assert!(has_unseen(&conn, &thread).unwrap(), "the reply came later");
        look("2026-12-01T10:02:00Z");
        assert!(!has_unseen(&conn, &thread).unwrap());

        // A note about steering a helper is not an answer; the answer after it is.
        let say = |text: &str, at: &str, kind: Option<&str>| {
            let m = crate::chat::add_message(&conn, &thread, "assistant", text).unwrap();
            let meta = kind.map(|k| format!(r#"{{"work":{{"session_id":"s1","kind":"{k}"}}}}"#));
            conn.execute(
                "UPDATE chat_messages SET created_at = ?1, meta = ?2 WHERE message_id = ?3",
                params![at, meta, m.message_id],
            )
            .unwrap();
        };
        say(
            "Sent to helper",
            "2026-12-01T10:03:00+00:00",
            Some("driver_update"),
        );
        assert!(!has_unseen(&conn, &thread).unwrap());
        say("It is done", "2026-12-01T10:04:00+00:00", None);
        assert!(has_unseen(&conn, &thread).unwrap());

        // Writing there means having read it.
        conn.execute(
            "UPDATE chat_messages SET created_at = '2026-12-01T10:05:00+00:00' WHERE message_id = ?1",
            params![ids[0]],
        )
        .unwrap();
        assert!(!has_unseen(&conn, &thread).unwrap());
    }
}
