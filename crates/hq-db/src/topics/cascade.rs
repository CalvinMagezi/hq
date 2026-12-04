//! What deleting messages leaves behind. An edit or a regenerate deletes every later message of the
//! chat (`chat::delete_messages_from`); the foreign keys drop the topic rows of those messages and
//! the fold members, and this tidies what is left: a fold with no member goes, and a topic that
//! lost messages and has none left goes (a removed one stays, as its tombstone is the memory).

use anyhow::Result;
use rusqlite::{Connection, params};

/// Topics and folds the doomed messages belong to, noted before they are deleted.
#[derive(Debug, Default)]
pub struct Doomed {
    topics: Vec<String>,
    folds: Vec<String>,
}

/// Looks at the messages at or after a position (as `chat::delete_messages_from` selects them).
pub fn before_delete(
    conn: &Connection,
    thread_id: &str,
    created_at: &str,
    rowid: i64,
) -> Result<Doomed> {
    let doomed_messages = "SELECT message_id FROM chat_messages WHERE thread_id = ?1 AND (created_at, rowid) >= (?2, ?3)";
    let topics = conn
        .prepare(&format!(
            "SELECT DISTINCT topic_id FROM topic_messages WHERE message_id IN ({doomed_messages})"
        ))?
        .query_map(params![thread_id, created_at, rowid], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let folds = conn
        .prepare(&format!(
            "SELECT DISTINCT fold_id FROM topic_fold_messages WHERE message_id IN ({doomed_messages})"
        ))?
        .query_map(params![thread_id, created_at, rowid], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Doomed { topics, folds })
}

/// After the delete: drops the folds and topics that were left empty.
pub fn after_delete(conn: &Connection, doomed: &Doomed) -> Result<()> {
    for fold in &doomed.folds {
        conn.execute(
            "DELETE FROM topic_folds WHERE id = ?1
               AND NOT EXISTS (SELECT 1 FROM topic_fold_messages WHERE fold_id = ?1)",
            params![fold],
        )?;
    }
    for topic in &doomed.topics {
        conn.execute(
            "DELETE FROM topics WHERE id = ?1 AND removed_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM topic_messages WHERE topic_id = ?1)",
            params![topic],
        )?;
    }
    Ok(())
}
