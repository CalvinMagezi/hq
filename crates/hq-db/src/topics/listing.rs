//! Every topic of a list as the apps read it, in a handful of queries for the whole list.
//!
//! [`store::to_wire`] asks about one topic at a time, up to a dozen questions each. The Topics
//! screen shows a hundred, and reads them again whenever a reply or a helper starts or ends, so
//! the list asks each question once for all of them. A test holds both to the same answer.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, params};

use super::store::TopicRow;
use super::wire::{Topic, TopicChat};
use crate::chat::TOPIC_THREAD_TYPE;

/// Which pieces of work a message of each topic is stamped with: (topic, task, session).
const STAMPS: &str = "SELECT DISTINCT tm.topic_id AS topic_id,
           json_extract(m.meta, '$.work.task_id') AS task_id,
           json_extract(m.meta, '$.work.session_id') AS session_id
      FROM topic_messages tm JOIN chat_messages m ON m.message_id = tm.message_id
     WHERE instr(m.meta, '\"work\"') > 0 AND json_valid(m.meta)";

fn ids(conn: &Connection, sql: &str, p: impl rusqlite::Params) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(p, |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The topics as the apps read them, in the order given. Says the same as [`super::store::to_wire`] of each.
pub fn to_wire(conn: &Connection, topics: &[TopicRow]) -> Result<Vec<Topic>> {
    if topics.is_empty() {
        return Ok(Vec::new());
    }
    let counts: HashMap<String, i64> = conn
        .prepare("SELECT topic_id, COUNT(*) FROM topic_messages GROUP BY topic_id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let folded = ids(
        conn,
        "SELECT DISTINCT topic_id FROM topic_folds WHERE undone_at IS NULL",
        [],
    )?;
    let lines = super::summary::valid_lines(conn)?;

    // The work of each topic: its initiative's live tasks, and what its messages are stamped with.
    let mut tasks: HashMap<String, HashSet<String>> = HashMap::new();
    let mut sessions: HashMap<String, HashSet<String>> = HashMap::new();
    let mut stmt = conn.prepare(STAMPS)?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let topic: String = r.get(0)?;
        if let Some(task) = r.get::<_, Option<String>>(1)? {
            tasks.entry(topic.clone()).or_default().insert(task);
        }
        if let Some(session) = r.get::<_, Option<String>>(2)? {
            sessions.entry(topic).or_default().insert(session);
        }
    }
    let mut stmt = conn.prepare(
        "SELECT t.id, k.id FROM topics t JOIN tasks k ON k.initiative_id = t.initiative_id
          WHERE k.archived_at IS NULL",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        tasks.entry(r.get(0)?).or_default().insert(r.get(1)?);
    }

    let mut waiting = ids(
        conn,
        "SELECT id FROM tasks WHERE status IN ('blocked', 'ready_for_review')",
        [],
    )?;
    waiting.extend(ids(
        conn,
        "SELECT DISTINCT source_task FROM value_items
          WHERE state IN ('pending', 'routed', 'delivered')
            AND (expires_at IS NULL OR expires_at > ?1) AND source_task IS NOT NULL",
        params![Utc::now().to_rfc3339()],
    )?);
    let at_work = ids(
        conn,
        "SELECT mission_id FROM harness_sessions WHERE status = 'running' AND mission_id IS NOT NULL",
        [],
    )?;
    let live = ids(
        conn,
        "SELECT id FROM harness_sessions WHERE status = 'running'",
        [],
    )?;
    let any = |of: &HashMap<String, HashSet<String>>, topic: &str, set: &HashSet<String>| {
        of.get(topic).is_some_and(|mine| !mine.is_disjoint(set))
    };

    Ok(topics
        .iter()
        .map(|t| Topic {
            topic: t.as_ref(),
            state: t.state,
            kept_open: t.kept_open,
            initiative_id: t.initiative_id.clone(),
            created_at: t.created_at.clone(),
            last_activity_at: t.last_activity_at.clone(),
            settled_at: t.settled_at.clone(),
            message_count: counts.get(&t.id).copied().unwrap_or(0),
            folded: folded.contains(&t.id),
            needs_owner: any(&tasks, &t.id, &waiting),
            running: any(&tasks, &t.id, &at_work) || any(&sessions, &t.id, &live),
            line: lines.get(&t.id).cloned(),
        })
        .collect())
}

/// The chat of every topic that has one, by topic id: when HQ last wrote in it and whether that is
/// new to the owner. `running` and `needs_owner` are live state the server fills in.
pub fn chats(conn: &Connection) -> Result<HashMap<String, TopicChat>> {
    let mut stmt = conn.prepare(
        "SELECT t.topic_id, t.thread_id FROM chat_threads t
          WHERE t.thread_type = ?1 AND t.topic_id IS NOT NULL",
    )?;
    let rows = stmt.query_map(params![TOPIC_THREAD_TYPE], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let bound: Vec<(String, String)> = rows.collect::<rusqlite::Result<_>>()?;
    bound
        .into_iter()
        .map(|(topic, thread_id)| Ok((topic, chat(conn, thread_id)?)))
        .collect()
}

/// One topic chat, read the way [`chats`] reads them all.
pub fn chat(conn: &Connection, thread_id: String) -> Result<TopicChat> {
    Ok(TopicChat {
        running: false,
        needs_owner: false,
        unread: super::seen::has_unseen(conn, &thread_id)?,
        last_reply_at: super::chat::last_reply_at(conn, &thread_id)?,
        thread_id,
    })
}
