//! Starting work on an initiative opens its topic (spec 5.1). A message stamped with an initiative
//! (`meta.work.initiative_id`, `work_stamp`) is assigned to that initiative's topic as it is
//! written, with source `work`. A rule never overwrites a message that already has a topic, and an
//! initiative the owner removed the topic of does not get it back. The Inbox initiative is where
//! unsorted work lands, so it never becomes a topic.

use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};

use super::store::{self, NameSource, TopicRow};
use super::wire::WorkStamp;

/// Whether this initiative is the catch-all Inbox.
fn is_inbox(name: &str, slug: &str) -> bool {
    name.eq_ignore_ascii_case("inbox") || slug.eq_ignore_ascii_case("inbox")
}

/// The live topic of an initiative: its own, or the one it was merged into. `Ok(None)` for none,
/// and for one the owner removed.
fn topic_of_initiative(conn: &Connection, initiative_id: &str) -> Result<Option<TopicRow>> {
    let id: Option<String> = conn
        .query_row(
            "SELECT id FROM topics WHERE initiative_id = ?1
              ORDER BY (merged_into IS NOT NULL), (removed_at IS NOT NULL), created_at LIMIT 1",
            params![initiative_id],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => store::resolve(conn, &id),
        None => Ok(None),
    }
}

/// Whether the initiative ever had a topic (so a removed one is not made again).
fn ever_had_topic(conn: &Connection, initiative_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM topics WHERE initiative_id = ?1)",
        params![initiative_id],
        |r| r.get(0),
    )?)
}

/// Assigns one message to its initiative's topic, making the topic the first time. `Ok(false)` when
/// the message is not about an initiative that gets a topic.
pub fn assign_on_write(
    conn: &Connection,
    thread_id: &str,
    message_id: &str,
    created_at: &str,
    work: &WorkStamp,
) -> Result<bool> {
    let Some(initiative) = work.initiative_id.as_deref() else {
        return Ok(false);
    };
    if !crate::chat::is_main_thread(conn, thread_id)? {
        return Ok(false);
    }
    let off_record: bool = conn.query_row(
        "SELECT off_record FROM chat_messages WHERE message_id = ?1",
        params![message_id],
        |r| r.get(0),
    )?;
    if off_record {
        return Ok(false);
    }
    let named: Option<(String, String)> = conn
        .query_row(
            "SELECT name, slug FROM initiatives WHERE id = ?1",
            params![initiative],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((name, slug)) = named else {
        return Ok(false);
    };
    if is_inbox(&name, &slug) {
        return Ok(false);
    }
    let topic = match topic_of_initiative(conn, initiative)? {
        Some(t) => t,
        None if ever_had_topic(conn, initiative)? => return Ok(false),
        None => match store::clean_name(&name) {
            Some(name) => store::create(
                conn,
                thread_id,
                &name,
                NameSource::Initiative,
                Some(initiative),
            )?,
            None => return Ok(false),
        },
    };
    let n = conn.execute(
        "INSERT OR IGNORE INTO topic_messages (message_id, thread_id, topic_id, source, assigned_at)
         VALUES (?1, ?2, ?3, 'work', ?4)",
        params![message_id, thread_id, topic.id, Utc::now().to_rfc3339()],
    )?;
    if n > 0 {
        conn.execute(
            "UPDATE topics SET last_activity_at = ?2 WHERE id = ?1 AND last_activity_at < ?2",
            params![topic.id, created_at],
        )?;
    }
    Ok(n > 0)
}

/// Assigns the main chat's messages that carry an initiative stamp but no topic: history written
/// before topics, or while they were off. Safe to run again. Returns how many it assigned.
pub fn backfill(conn: &Connection) -> Result<usize> {
    let Some(main) = crate::chat::find_main_thread(conn)? else {
        return Ok(0);
    };
    let mut stmt = conn.prepare(
        "SELECT m.message_id, m.created_at, json_extract(m.meta, '$.work.initiative_id')
           FROM chat_messages m
          WHERE m.thread_id = ?1 AND m.meta LIKE '%\"initiative_id\"%' AND json_valid(m.meta)
            AND json_extract(m.meta, '$.work.initiative_id') IS NOT NULL
            AND NOT EXISTS (SELECT 1 FROM topic_messages t WHERE t.message_id = m.message_id)
          ORDER BY m.created_at, m.rowid",
    )?;
    let rows: Vec<(String, String, String)> = stmt
        .query_map(params![main.thread_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut n = 0;
    for (message_id, created_at, initiative) in rows {
        let work = WorkStamp {
            initiative_id: Some(initiative),
            ..WorkStamp::default()
        };
        if assign_on_write(conn, &main.thread_id, &message_id, &created_at, &work)? {
            n += 1;
        }
    }
    Ok(n)
}
