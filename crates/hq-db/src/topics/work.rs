//! Work started inside a topic reports into that topic (`sql/187_topic_work.sql`).
//!
//! A topic made from the owner's own messages has no initiative, so a helper or a task started from
//! it used to file under Inbox and nothing tied its updates back: they landed loose in the chat
//! while the topic looked idle, and a fold of the stretch left the next update outside it. When
//! work begins, [`bind_task`] and [`bind_session`] note the topic the owner was talking in (the
//! topic of their latest message, if it was sent a moment ago). [`topic_of`] answers for a message
//! stamped with that work, and `initiative::assign_on_write` files it there.
//!
//! Only the main chat has topics. A message off the record is never used to pick a topic, and an
//! old message is not either: an unattended turn that starts work hours after the owner last spoke
//! has no topic in front of it.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use super::store::{self, TopicRow};
use super::wire::WorkStamp;

/// How long after the owner's message work may still count as started from it.
const WINDOW_MINUTES: i64 = 30;

fn task_ref(task_id: &str) -> String {
    format!("task:{task_id}")
}

fn session_ref(session_id: &str) -> String {
    format!("session:{session_id}")
}

/// The topic the owner's latest message of `thread_id` is filed in, if the thread is the main chat,
/// the message is on the record, newer than [`WINDOW_MINUTES`] before `now`, and its topic is live.
pub fn topic_in_front(
    conn: &Connection,
    thread_id: &str,
    now: DateTime<Utc>,
) -> Result<Option<TopicRow>> {
    if !crate::chat::is_main_thread(conn, thread_id)? {
        return Ok(None);
    }
    let latest: Option<(String, String, bool)> = conn
        .query_row(
            "SELECT message_id, created_at, off_record FROM chat_messages
              WHERE thread_id = ?1 AND role = 'user'
              ORDER BY created_at DESC, rowid DESC LIMIT 1",
            params![thread_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((message_id, created_at, off_record)) = latest else {
        return Ok(None);
    };
    let fresh = DateTime::parse_from_rfc3339(&created_at)
        .map(|t| {
            now.signed_duration_since(t.with_timezone(&Utc)) <= Duration::minutes(WINDOW_MINUTES)
        })
        .unwrap_or(false);
    if off_record || !fresh {
        return Ok(None);
    }
    let Some(topic_id) = super::filing::topic_id_of(conn, &message_id)? else {
        return Ok(None);
    };
    store::resolve(conn, &topic_id)
}

fn bind(conn: &Connection, work_ref: &str, thread_id: &str) -> Result<Option<String>> {
    let now = Utc::now();
    let Some(topic) = topic_in_front(conn, thread_id, now)? else {
        return Ok(None);
    };
    conn.execute(
        "INSERT OR IGNORE INTO topic_work (ref, topic_id, created_at) VALUES (?1, ?2, ?3)",
        params![work_ref, topic.id, now.to_rfc3339()],
    )?;
    Ok(Some(topic.id))
}

/// Notes that `task_id` was started from the topic in front of the owner in `thread_id`. The first
/// binding stands. Returns the topic's id when there was one.
pub fn bind_task(conn: &Connection, task_id: &str, thread_id: &str) -> Result<Option<String>> {
    bind(conn, &task_ref(task_id), thread_id)
}

/// Same for a helper session a chat starts watching.
pub fn bind_session(
    conn: &Connection,
    session_id: &str,
    thread_id: &str,
) -> Result<Option<String>> {
    bind(conn, &session_ref(session_id), thread_id)
}

fn lookup(conn: &Connection, work_ref: &str) -> Result<Option<TopicRow>> {
    let id: Option<String> = conn
        .query_row(
            "SELECT topic_id FROM topic_work WHERE ref = ?1",
            params![work_ref],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => store::resolve(conn, &id),
        None => Ok(None),
    }
}

/// The live topic the work a message is stamped with was started from: its task's, else its
/// session's. A topic the owner removed gives none.
pub fn topic_of(conn: &Connection, work: &WorkStamp) -> Result<Option<TopicRow>> {
    if let Some(task) = work.task_id.as_deref()
        && let Some(t) = lookup(conn, &task_ref(task))?
    {
        return Ok(Some(t));
    }
    match work.session_id.as_deref() {
        Some(session) => lookup(conn, &session_ref(session)),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::super::actions::{self, Ctx};
    use super::super::filing::{self, Source};
    use super::super::testkit::{main_with_messages, migrated};
    use super::super::wire::Target;
    use super::*;

    /// A topic over two old messages, then a fresh owner message filed in it.
    fn in_a_topic(conn: &Connection) -> (String, String) {
        let (thread, ids) = main_with_messages(conn, 2);
        let topic = actions::fold(
            conn,
            &ids,
            &Target::New {
                name: "Shop site".into(),
            },
            Ctx::owner(None),
        )
        .unwrap()
        .topics[0]
            .id
            .clone();
        let said = crate::chat::add_message(conn, &thread, "user", "add a contact page").unwrap();
        filing::file(conn, &said.message_id, &topic, Source::Composer).unwrap();
        (thread, topic)
    }

    #[test]
    fn work_started_right_after_a_message_in_a_topic_is_that_topics() {
        let conn = migrated();
        let (thread, topic) = in_a_topic(&conn);
        assert_eq!(
            bind_task(&conn, "tk-1", &thread).unwrap().as_deref(),
            Some(topic.as_str())
        );
        assert_eq!(
            bind_session(&conn, "hs-1", &thread).unwrap().as_deref(),
            Some(topic.as_str())
        );
        let stamp = |task: Option<&str>, session: Option<&str>| WorkStamp {
            task_id: task.map(str::to_string),
            session_id: session.map(str::to_string),
            ..WorkStamp::default()
        };
        for s in [stamp(Some("tk-1"), None), stamp(None, Some("hs-1"))] {
            assert_eq!(topic_of(&conn, &s).unwrap().unwrap().id, topic);
        }
        assert!(
            topic_of(&conn, &stamp(Some("tk-2"), None))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_message_about_that_work_is_filed_in_the_topic_unless_an_initiative_topic_claims_it() {
        let conn = migrated();
        let (thread, topic) = in_a_topic(&conn);
        bind_task(&conn, "tk-1", &thread).unwrap();
        let post = |work: serde_json::Value| {
            let meta = serde_json::json!({ "work": work });
            let m = crate::chat::add_message_with_meta(
                &conn,
                &thread,
                "assistant",
                "update",
                Some(&meta),
            )
            .unwrap();
            filing::topic_id_of(&conn, &m.message_id).unwrap()
        };
        assert_eq!(
            post(serde_json::json!({ "task_id": "tk-1", "kind": "driver_update" })).as_deref(),
            Some(topic.as_str())
        );
        assert_eq!(
            post(serde_json::json!({ "task_id": "tk-2", "kind": "driver_update" })),
            None,
            "work nobody started from a topic stays loose"
        );
        // An initiative with a topic of its own wins over the topic the work started in.
        crate::tasks::create_initiative(&conn, "in-1", "personal", None, "Launch", "launch", "LAU")
            .unwrap();
        let by_initiative = post(serde_json::json!({
            "task_id": "tk-1", "initiative_id": "in-1", "kind": "driver_update"
        }))
        .unwrap();
        assert_ne!(by_initiative, topic);
    }

    #[test]
    fn a_loose_stale_or_off_the_record_message_picks_no_topic() {
        let conn = migrated();
        let (thread, _) = main_with_messages(&conn, 2);
        // The newest owner message is in no topic.
        crate::chat::add_message(&conn, &thread, "user", "hello").unwrap();
        assert!(bind_task(&conn, "tk-1", &thread).unwrap().is_none());

        // A topic message sent an hour ago is not in front of anyone now.
        let conn = migrated();
        let (thread, _) = in_a_topic(&conn);
        conn.execute(
            "UPDATE chat_messages SET created_at = ?1 WHERE message_id = (
               SELECT message_id FROM chat_messages WHERE thread_id = ?2 AND role = 'user'
                ORDER BY created_at DESC, rowid DESC LIMIT 1)",
            params![(Utc::now() - Duration::hours(1)).to_rfc3339(), thread],
        )
        .unwrap();
        assert!(bind_task(&conn, "tk-1", &thread).unwrap().is_none());

        // Off the record.
        let conn = migrated();
        let (thread, _) = in_a_topic(&conn);
        conn.execute(
            "UPDATE chat_messages SET off_record = 1 WHERE role = 'user'",
            [],
        )
        .unwrap();
        assert!(bind_task(&conn, "tk-1", &thread).unwrap().is_none());
    }

    #[test]
    fn a_removed_topic_gets_nothing() {
        let conn = migrated();
        let (thread, topic) = in_a_topic(&conn);
        bind_task(&conn, "tk-1", &thread).unwrap();
        conn.execute(
            "UPDATE topics SET removed_at = '2026-12-05T00:00:00+00:00' WHERE id = ?1",
            params![topic],
        )
        .unwrap();
        let work = WorkStamp {
            task_id: Some("tk-1".into()),
            ..WorkStamp::default()
        };
        assert!(topic_of(&conn, &work).unwrap().is_none());
    }

    #[test]
    fn only_the_main_chat_has_work_in_a_topic() {
        let conn = migrated();
        let (_, _) = in_a_topic(&conn);
        let other = crate::chat::create_thread(&conn, "t", "user", "user").unwrap();
        crate::chat::add_message(&conn, &other.thread_id, "user", "hi").unwrap();
        assert!(
            bind_task(&conn, "tk-1", &other.thread_id)
                .unwrap()
                .is_none()
        );
    }
}
