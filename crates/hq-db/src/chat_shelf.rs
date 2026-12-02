//! The Shelf's source rows: chat messages that carry files or links, newest first. Nothing is
//! stored for the Shelf itself; it is a view over `chat_messages`, so it can never disagree with
//! the chats. The caller reads the files and links out of each row.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::chat::{STORED_COLUMNS, StoredMessage, stored_row};

/// Which messages to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Messages the owner sent with files attached.
    SharedFiles,
    /// Replies that made files.
    MadeFiles,
    /// Messages, from either side, that hold a web address.
    Links,
    /// Messages the owner starred, newest star first.
    Starred,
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
/// Machine threads and off-the-record messages are never on it. Private chats are left out unless
/// `include_private` (the app lock was opened).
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
        Source::Starred => "m.starred_at IS NOT NULL",
    };
    let order = match source {
        Source::Starred => "m.starred_at DESC, m.rowid DESC",
        _ => "m.created_at DESC, m.rowid DESC",
    };
    let columns = STORED_COLUMNS
        .split(", ")
        .map(|c| format!("m.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {columns}, th.title
           FROM chat_messages m
           JOIN chat_threads th ON th.thread_id = m.thread_id
          WHERE th.platform = 'web' AND th.thread_type <> 'machine' AND (?2 OR th.private = 0)
            AND m.off_record = 0 AND {condition}
          ORDER BY {order}
          LIMIT ?1"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![limit.clamp(1, MAX_ROWS), include_private], |row| {
        let stored: StoredMessage = stored_row(row)?;
        Ok(Row {
            stored,
            thread_title: row.get(10)?,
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
    fn starred_messages_join_the_shelf_and_off_the_record_ones_never_do() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let t = create_thread(&conn, "School", "user", "web")
            .unwrap()
            .thread_id;
        let a = add_message(&conn, &t, "user", "fees are UGX 450,000").unwrap();
        let b = add_message(&conn, &t, "assistant", "noted").unwrap();
        let secret = crate::chat::add_message_marked(
            &conn,
            &t,
            "user",
            "between us: https://example.com/x",
            None,
            None,
            &crate::chat::Marks {
                off_record: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rows(&conn, Source::Starred, 10, false).unwrap().is_empty());
        assert!(crate::chat::set_starred(&conn, &t, &b.message_id, true).unwrap());
        assert!(crate::chat::set_starred(&conn, &t, &a.message_id, true).unwrap());
        assert!(crate::chat::set_starred(&conn, &t, &secret.message_id, true).unwrap());
        let starred = rows(&conn, Source::Starred, 10, false).unwrap();
        let ids: Vec<_> = starred
            .iter()
            .map(|r| r.stored.message.message_id.as_str())
            .collect();
        assert_eq!(
            ids,
            [a.message_id.as_str(), b.message_id.as_str()],
            "newest star first, no off-the-record"
        );
        assert!(starred[0].stored.marks.starred_at.is_some());
        assert!(rows(&conn, Source::Links, 10, false).unwrap().is_empty());
        assert!(crate::chat::set_starred(&conn, &t, &a.message_id, false).unwrap());
        assert_eq!(rows(&conn, Source::Starred, 10, false).unwrap().len(), 1);
        assert!(!crate::chat::set_starred(&conn, "other", &b.message_id, false).unwrap());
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
