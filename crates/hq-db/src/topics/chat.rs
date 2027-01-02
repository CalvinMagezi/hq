//! A topic's own chat (`docs/TOPICS_CONTRACT.md` section 11): one `chat_threads` row of type
//! `topic` per topic, so its work runs beside the main chat instead of queuing behind it.
//!
//! It is never created blank: only for a topic that already exists. Everything written in it is
//! filed in the topic. A merged topic's old chat keeps working and counts as the topic that took
//! it in; a removed topic's chat is an ordinary chat until Undo brings the topic back.

use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::store::{self, TopicRow};
use crate::chat::TOPIC_THREAD_TYPE;

/// A topic's chat, and whether this call made it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub thread_id: String,
    pub topic_id: String,
    pub created: bool,
}

/// The chat bound to exactly this topic id.
pub fn thread_of(conn: &Connection, topic_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT thread_id FROM chat_threads WHERE topic_id = ?1 AND thread_type = ?2",
            params![topic_id, TOPIC_THREAD_TYPE],
            |r| r.get(0),
        )
        .optional()?)
}

/// The chat of the topic named by id or tag, made on first use. `None` when there is no such live
/// topic. Safe to race: the unique index keeps a second insert out and both callers read one row.
pub fn open(conn: &Connection, id_or_tag: &str) -> Result<Option<Opened>> {
    let Some(topic) = store::resolve(conn, id_or_tag)? else {
        return Ok(None);
    };
    if let Some(thread_id) = thread_of(conn, &topic.id)? {
        return Ok(Some(Opened {
            thread_id,
            topic_id: topic.id,
            created: false,
        }));
    }
    let now = Utc::now().to_rfc3339();
    let n = conn.execute(
        "INSERT OR IGNORE INTO chat_threads
            (thread_id, title, thread_type, initiated_by, status, created_at, updated_at, topic_id)
         VALUES (?1, ?2, ?3, 'user', 'active', ?4, ?4, ?5)",
        params![
            Uuid::new_v4().to_string(),
            topic.name,
            TOPIC_THREAD_TYPE,
            now,
            topic.id
        ],
    )?;
    let thread_id = thread_of(conn, &topic.id)?
        .ok_or_else(|| anyhow::anyhow!("topic chat not found after create"))?;
    Ok(Some(Opened {
        thread_id,
        topic_id: topic.id,
        created: n > 0,
    }))
}

/// The live topic `thread_id` is the chat of, following a merge. `None` for every other chat and
/// for the chat of a removed topic.
pub fn topic_of(conn: &Connection, thread_id: &str) -> Result<Option<TopicRow>> {
    let id: Option<String> = conn
        .query_row(
            "SELECT topic_id FROM chat_threads WHERE thread_id = ?1 AND thread_type = ?2",
            params![thread_id, TOPIC_THREAD_TYPE],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    match id {
        Some(id) => store::resolve(conn, &id),
        None => Ok(None),
    }
}

/// The chat whose topic is in front for a call made from `chat`: that chat when it is a topic's own,
/// else the main chat. A tool a topic chat uses must never take its topic from the main chat.
pub fn front_thread(conn: &Connection, chat: Option<&str>) -> Result<Option<String>> {
    if let Some(thread) = chat
        && crate::chat::is_topic_thread(conn, thread)?
    {
        return Ok(Some(thread.to_string()));
    }
    Ok(crate::chat::find_main_thread(conn)?.map(|t| t.thread_id))
}

/// The chat that hears how something started from `chat` went: that chat when it is a live topic's
/// own or a job still at work, else the main chat (also for a topic removed since).
pub fn report_thread(conn: &Connection, chat: Option<&str>) -> Result<String> {
    if let Some(thread) = chat
        && (topic_of(conn, thread)?.is_some()
            || crate::streams::of(conn, thread)?.is_some_and(|s| s.open()))
    {
        return Ok(thread.to_string());
    }
    Ok(crate::chat::main_thread(conn)?.thread_id)
}

/// Files a message just written in a topic chat in its topic. Does nothing in any other chat, and
/// never files a message off the record.
pub fn file_message(
    conn: &Connection,
    thread_id: &str,
    message_id: &str,
    role: &str,
    created_at: &str,
) -> Result<bool> {
    let Some(topic) = topic_of(conn, thread_id)? else {
        return Ok(false);
    };
    let source = if role == "user" { "composer" } else { "turn" };
    let n = conn.execute(
        "INSERT OR IGNORE INTO topic_messages (message_id, thread_id, topic_id, source, assigned_at)
         SELECT ?1, ?2, ?3, ?4, ?5 FROM chat_messages WHERE message_id = ?1 AND off_record = 0",
        params![message_id, thread_id, topic.id, source, Utc::now().to_rfc3339()],
    )?;
    if n > 0 {
        // A new message wakes a settled topic and counts as activity.
        conn.execute(
            "UPDATE topics SET last_activity_at = ?2 WHERE id = ?1 AND last_activity_at < ?2",
            params![topic.id, created_at],
        )?;
        conn.execute(
            "UPDATE topics SET state = 'open', settled_at = NULL WHERE id = ?1 AND state = 'settled'",
            params![topic.id],
        )?;
    }
    Ok(n > 0)
}

/// When HQ last wrote in the topic's chat. The `+` keeps SQLite on the chat's own index: left to
/// choose, it walks every reply of every chat, newest first, until it meets one of this chat.
pub fn last_reply_at(conn: &Connection, thread_id: &str) -> Result<Option<String>> {
    Ok(conn.query_row(
        "SELECT MAX(created_at) FROM chat_messages
          WHERE thread_id = ?1 AND +role = 'assistant' AND off_record = 0",
        params![thread_id],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
