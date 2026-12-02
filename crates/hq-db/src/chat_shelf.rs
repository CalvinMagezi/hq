//! The Shelf's source rows: chat messages that carry files or links, newest first. Nothing is
//! stored for the Shelf itself; it is a view over `chat_messages`, so it can never disagree with
//! the chats. The caller reads the files and links out of each row.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::chat::{ChatMessage, StoredMessage};

/// Which messages to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Messages the owner sent with files attached.
    SharedFiles,
    /// Replies that made files.
    MadeFiles,
    /// Messages, from either side, that hold a web address.
    Links,
}

/// A message and the chat it is in.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    #[serde(flatten)]
    pub stored: StoredMessage,
    pub thread_title: String,
}

/// Most rows one read returns, so a long history cannot make a request slow.
pub const MAX_ROWS: i64 = 2_000;

/// Up to `limit` messages of one source, newest first, from the owner's chats on HQ itself: the
/// main thread (which the owner's Telegram and Discord also append to) and the earlier web chats.
/// Machine threads are never on it. Private chats are left out unless `include_private` (the app
/// lock was opened).
pub fn rows(
    conn: &Connection,
    source: Source,
    limit: i64,
    include_private: bool,
) -> Result<Vec<Row>> {
    let condition = match source {
        Source::SharedFiles => "m.role = 'user' AND instr(m.content, '<hq-attachments>') > 0",
        Source::MadeFiles => {
            "m.role = 'assistant' AND instr(COALESCE(m.meta, ''), '\"files\"') > 0"
        }
        Source::Links => "(instr(m.content, 'http://') > 0 OR instr(m.content, 'https://') > 0)",
    };
    let sql = format!(
        "SELECT m.message_id, m.thread_id, m.role, m.content, m.created_at, m.meta, m.recorded_via, th.title
           FROM chat_messages m
           JOIN chat_threads th ON th.thread_id = m.thread_id
          WHERE th.platform = 'web' AND th.thread_type <> 'machine' AND (?2 OR th.private = 0) AND {condition}
          ORDER BY m.created_at DESC, m.rowid DESC
          LIMIT ?1"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![limit.clamp(1, MAX_ROWS), include_private], |row| {
        let meta: Option<String> = row.get(5)?;
        Ok(Row {
            stored: StoredMessage {
                message: ChatMessage {
                    message_id: row.get(0)?,
                    thread_id: row.get(1)?,
                    role: row.get(2)?,
                    content: row.get(3)?,
                    created_at: row.get(4)?,
                },
                meta: meta.and_then(|m| serde_json::from_str(&m).ok()),
                recorded_via: row.get(6)?,
            },
            thread_title: row.get(7)?,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{add_message, add_message_with_meta, create_thread};

    #[test]
    fn each_source_reads_only_its_own_messages_newest_first() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let t = create_thread(&conn, "School", "user", "web")
            .unwrap()
            .thread_id;
        add_message(&conn, &t, "user", "plain words").unwrap();
        add_message(
            &conn,
            &t,
            "user",
            "see <hq-attachments>[{\"name\":\"a.pdf\"}]</hq-attachments>",
        )
        .unwrap();
        add_message_with_meta(
            &conn,
            &t,
            "assistant",
            "made it",
            Some(&serde_json::json!({"files": [{"path": "Exports/s.xlsx", "name": "s.xlsx"}]})),
        )
        .unwrap();
        add_message(&conn, &t, "assistant", "read https://example.com/a").unwrap();
        add_message(&conn, &t, "user", "and http://example.org/b too").unwrap();

        let shared = rows(&conn, Source::SharedFiles, 10, false).unwrap();
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[0].thread_title, "School");
        let made = rows(&conn, Source::MadeFiles, 10, false).unwrap();
        assert_eq!(made.len(), 1);
        assert!(made[0].stored.meta.is_some());
        let links = rows(&conn, Source::Links, 10, false).unwrap();
        assert_eq!(links.len(), 2);
        assert!(
            links[0].stored.message.content.contains("example.org"),
            "newest first"
        );
        assert_eq!(rows(&conn, Source::Links, 1, false).unwrap().len(), 1);
    }

    #[test]
    fn other_platforms_are_left_off_the_shelf() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let tg = crate::chat::find_or_create_platform_thread(&conn, "telegram", "9", "Telegram")
            .unwrap();
        add_message(&conn, &tg.thread_id, "user", "https://example.com/tg").unwrap();
        assert!(rows(&conn, Source::Links, 10, false).unwrap().is_empty());
    }

    #[test]
    fn private_chats_stay_off_the_shelf_until_unlocked() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let t = create_thread(&conn, "Clinic", "user", "web")
            .unwrap()
            .thread_id;
        add_message(&conn, &t, "user", "https://example.com/results").unwrap();
        crate::chat::set_thread_private(&conn, &t, true).unwrap();
        assert!(rows(&conn, Source::Links, 10, false).unwrap().is_empty());
        assert_eq!(rows(&conn, Source::Links, 10, true).unwrap().len(), 1);
    }
}
