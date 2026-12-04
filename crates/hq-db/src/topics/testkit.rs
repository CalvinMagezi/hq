//! Helpers the topics tests share: a migrated database with foreign keys on, as in production.

use rusqlite::{Connection, params};

pub fn migrated() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    crate::migrations::run(&conn).unwrap();
    conn
}

/// The main chat's id, with `n` plain messages in it, oldest first. Timestamps are spread a
/// minute apart so ordering never depends on the clock.
pub(crate) fn main_with_messages(conn: &Connection, n: usize) -> (String, Vec<String>) {
    let thread = crate::chat::main_thread(conn).unwrap().thread_id;
    let ids = (0..n)
        .map(|i| {
            let m = crate::chat::add_message(
                conn,
                &thread,
                if i % 2 == 0 { "user" } else { "assistant" },
                &format!("message {i}"),
            )
            .unwrap();
            conn.execute(
                "UPDATE chat_messages SET created_at = ?1 WHERE message_id = ?2",
                params![format!("2026-12-01T10:{i:02}:00+00:00"), m.message_id],
            )
            .unwrap();
            m.message_id
        })
        .collect();
    (thread, ids)
}
