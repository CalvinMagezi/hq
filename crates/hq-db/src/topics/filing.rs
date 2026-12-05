//! Filing what the owner sends from inside a topic, and the guard on edits (`docs/TOPICS_CONTRACT.md`
//! section 7). A topic changes where a message is filed, never what the model sees.

use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};

use super::store;
use super::wire::TopicRef;

/// Why a message was filed where it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The owner sent it from inside the topic.
    Composer,
    /// It answers (swipe-to-reply) a message that belongs to the topic.
    Reply,
    /// HQ's reply to a message that was filed in the topic.
    Turn,
    /// A model sorted it into the topic (`topics.classify`); the owner can move it out.
    Classifier,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Source::Composer => "composer",
            Source::Reply => "reply",
            Source::Turn => "turn",
            Source::Classifier => "classifier",
        }
    }
}

/// The topic id a message is filed in, if any.
pub fn topic_id_of(conn: &Connection, message_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT topic_id FROM topic_messages WHERE message_id = ?1",
            params![message_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// Files a message of the main chat in a topic named by id or tag (a merged topic's alias is
/// followed). An owner's earlier assignment is never overwritten, and a message off the record is
/// never filed. Returns the topic's id when the message ends up in it.
pub fn file(
    conn: &Connection,
    message_id: &str,
    topic: &str,
    source: Source,
) -> Result<Option<String>> {
    let Some(topic) = store::resolve(conn, topic)? else {
        return Ok(None);
    };
    let row: Option<(String, String, bool)> = conn
        .query_row(
            "SELECT thread_id, created_at, off_record FROM chat_messages WHERE message_id = ?1",
            params![message_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((thread_id, created_at, off_record)) = row else {
        return Ok(None);
    };
    if off_record || thread_id != topic.thread_id {
        return Ok(None);
    }
    conn.execute(
        "INSERT OR IGNORE INTO topic_messages (message_id, thread_id, topic_id, source, assigned_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            message_id,
            thread_id,
            topic.id,
            source.as_str(),
            Utc::now().to_rfc3339()
        ],
    )?;
    let Some(filed) = topic_id_of(conn, message_id)? else {
        return Ok(None);
    };
    if filed == topic.id {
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
    Ok(Some(filed))
}

/// What an edit from a message would delete that belongs to topics.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Impact {
    pub messages: i64,
    pub topics: Vec<TopicRef>,
}

/// The filed messages at or after `from` in the chat, and the topics they belong to.
pub fn impact(conn: &Connection, thread_id: &str, from: &str) -> Result<Impact> {
    let Some((created, rowid)) = crate::chat::message_position(conn, thread_id, from)? else {
        return Ok(Impact::default());
    };
    let messages: i64 = conn.query_row(
        "SELECT COUNT(*) FROM topic_messages tm JOIN chat_messages m ON m.message_id = tm.message_id
          WHERE m.thread_id = ?1 AND (m.created_at, m.rowid) >= (?2, ?3)",
        params![thread_id, created, rowid],
        |r| r.get(0),
    )?;
    let ids: Vec<String> = conn
        .prepare(
            "SELECT DISTINCT tm.topic_id FROM topic_messages tm JOIN chat_messages m ON m.message_id = tm.message_id
              WHERE m.thread_id = ?1 AND (m.created_at, m.rowid) >= (?2, ?3)
              ORDER BY tm.topic_id",
        )?
        .query_map(params![thread_id, created, rowid], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut topics = Vec::new();
    for id in ids {
        if let Some(t) = store::get(conn, &id)? {
            topics.push(t.as_ref());
        }
    }
    Ok(Impact { messages, topics })
}

/// What the server does with an edit or regenerate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditGuard {
    Allow,
    /// Sent from inside a topic, or from a message that belongs to one: refused.
    Blocked,
    /// Later messages belong to topics: refused until the owner confirms.
    Confirm(Impact),
}

/// The edit guard for the main chat. A chat that is not the main chat is never guarded.
pub fn edit_guard(
    conn: &Connection,
    thread_id: &str,
    from: &str,
    topic: Option<&str>,
    confirm_drop: bool,
) -> Result<EditGuard> {
    if !crate::chat::is_main_thread(conn, thread_id)? {
        return Ok(EditGuard::Allow);
    }
    if topic.is_some_and(|t| !t.trim().is_empty()) || topic_id_of(conn, from)?.is_some() {
        return Ok(EditGuard::Blocked);
    }
    let impact = impact(conn, thread_id, from)?;
    if impact.messages > 0 && !confirm_drop {
        return Ok(EditGuard::Confirm(impact));
    }
    Ok(EditGuard::Allow)
}

#[cfg(test)]
mod tests {
    use super::super::actions::{self, Ctx};
    use super::super::testkit::{main_with_messages, migrated};
    use super::super::wire::Target;
    use super::*;

    fn topic_over(conn: &Connection, ids: &[String]) -> String {
        let out = actions::fold(
            conn,
            ids,
            &Target::New {
                name: "Site".into(),
            },
            Ctx::owner(None),
        )
        .unwrap();
        out.topics[0].id.clone()
    }

    #[test]
    fn a_send_from_a_topic_is_filed_there_and_wakes_it() {
        let conn = migrated();
        let (thread, ids) = main_with_messages(&conn, 4);
        let topic = topic_over(&conn, &ids[..2]);
        conn.execute(
            "UPDATE topics SET state = 'settled', settled_at = '2026-12-02T00:00:00+00:00' WHERE id = ?1",
            params![topic],
        )
        .unwrap();
        let sent = crate::chat::add_message(&conn, &thread, "user", "more").unwrap();
        let filed = file(&conn, &sent.message_id, &topic, Source::Composer).unwrap();
        assert_eq!(filed.as_deref(), Some(topic.as_str()));
        let t = store::get(&conn, &topic).unwrap().unwrap();
        assert_eq!(t.state, super::super::wire::TopicState::Open);
    }

    #[test]
    fn it_never_overwrites_an_owner_choice_or_files_off_the_record() {
        let conn = migrated();
        let (thread, ids) = main_with_messages(&conn, 4);
        let a = topic_over(&conn, &ids[..2]);
        let b = actions::fold(
            &conn,
            &ids[2..3],
            &Target::New {
                name: "Other".into(),
            },
            Ctx::owner(None),
        )
        .unwrap()
        .topics[0]
            .id
            .clone();
        let kept = file(&conn, &ids[0], &b, Source::Reply).unwrap();
        assert_eq!(
            kept.as_deref(),
            Some(a.as_str()),
            "the earlier filing stands"
        );
        let quiet = crate::chat::add_message(&conn, &thread, "user", "hush").unwrap();
        conn.execute(
            "UPDATE chat_messages SET off_record = 1 WHERE message_id = ?1",
            params![quiet.message_id],
        )
        .unwrap();
        assert_eq!(
            file(&conn, &quiet.message_id, &a, Source::Composer).unwrap(),
            None
        );
        assert_eq!(
            file(&conn, &ids[3], "no-such-topic", Source::Composer).unwrap(),
            None
        );
    }

    #[test]
    fn an_edit_is_blocked_from_a_topic_and_asks_before_dropping_filed_messages() {
        let conn = migrated();
        let (thread, ids) = main_with_messages(&conn, 6);
        let topic = topic_over(&conn, &ids[3..5]);
        // From a loose message with filed ones after it: asks first, then goes through.
        match edit_guard(&conn, &thread, &ids[1], None, false).unwrap() {
            EditGuard::Confirm(i) => {
                assert_eq!(i.messages, 2);
                assert_eq!(i.topics.len(), 1);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            edit_guard(&conn, &thread, &ids[1], None, true).unwrap(),
            EditGuard::Allow
        );
        // From inside a topic, or from a filed message: never.
        assert_eq!(
            edit_guard(&conn, &thread, &ids[5], Some(&topic), true).unwrap(),
            EditGuard::Blocked
        );
        assert_eq!(
            edit_guard(&conn, &thread, &ids[3], None, true).unwrap(),
            EditGuard::Blocked
        );
        // Nothing filed after: nothing to ask.
        assert_eq!(
            edit_guard(&conn, &thread, &ids[5], None, false).unwrap(),
            EditGuard::Allow
        );
    }
}
