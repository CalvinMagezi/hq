//! A running summary of each topic (`sql/177_topic_summaries.sql`): what the owner's page and card
//! show, and what HQ reads when it is asked about the topic. A model writes it
//! (`hq_agent::fold::topic_summary`); this module stores it, says which topics are due for one, and
//! hides any that no longer matches the messages it was written from.
//!
//! A summary is *valid* while the topic still has exactly the messages it had when the summary was
//! written, up to the newest one the summary read. A message that left the topic, joined it from the
//! past or was deleted breaks that, and the summary is then ignored everywhere and rebuilt, so it
//! never keeps words the owner took out.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use super::store::{self, TopicRow, row_to_topic};
use crate::chat::{STORED_COLUMNS, StoredMessage, stored_row};

/// A stored summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub topic_id: String,
    pub summary: String,
    /// One line of where the topic stands, for a card and the topic index.
    pub line: String,
    pub upto_message_id: String,
    pub covers: i64,
    /// Built from words that did not come from the owner: never shown to a model.
    pub tainted: bool,
    /// What the owner may want to say next, in their words. Empty for a tainted summary.
    pub prompts: Vec<String>,
    pub model: String,
    pub updated_at: String,
}

/// How many of a topic's messages sit at or before the message `upto`.
const COVERS_SQL: &str = "SELECT COUNT(*) FROM topic_messages tm
    JOIN chat_messages m ON m.message_id = tm.message_id
    JOIN chat_messages u ON u.message_id = ?2
   WHERE tm.topic_id = ?1 AND (m.created_at, m.rowid) <= (u.created_at, u.rowid)";

const COLUMNS: &str =
    "topic_id, summary, line, upto_message_id, covers, tainted, model, updated_at, prompts";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Summary> {
    Ok(Summary {
        topic_id: r.get(0)?,
        summary: r.get(1)?,
        line: r.get(2)?,
        upto_message_id: r.get(3)?,
        covers: r.get(4)?,
        tainted: r.get::<_, i64>(5)? != 0,
        model: r.get(6)?,
        updated_at: r.get(7)?,
        prompts: r
            .get::<_, Option<String>>(8)?
            .and_then(|p| serde_json::from_str(&p).ok())
            .unwrap_or_default(),
    })
}

/// The stored summary, whether or not it is still valid.
fn stored(conn: &Connection, topic_id: &str) -> Result<Option<Summary>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM topic_summaries WHERE topic_id = ?1"),
            params![topic_id],
            row,
        )
        .optional()?)
}

/// The topic's summary, only while it still matches the topic's messages.
pub fn valid(conn: &Connection, topic_id: &str) -> Result<Option<Summary>> {
    let Some(s) = stored(conn, topic_id)? else {
        return Ok(None);
    };
    let covers: Option<i64> = conn
        .query_row(COVERS_SQL, params![topic_id, s.upto_message_id], |r| {
            r.get(0)
        })
        .optional()?;
    let upto_exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM chat_messages WHERE message_id = ?1)",
        params![s.upto_message_id],
        |r| r.get(0),
    )?;
    Ok((upto_exists && covers == Some(s.covers)).then_some(s))
}

/// The line of every topic whose summary is still valid ([`valid`]) and says something.
pub fn valid_lines(conn: &Connection) -> Result<std::collections::HashMap<String, String>> {
    let mut stmt = conn.prepare(
        "SELECT s.topic_id, s.line FROM topic_summaries s
           JOIN chat_messages u ON u.message_id = s.upto_message_id
          WHERE trim(s.line) <> '' AND s.covers = (
                SELECT COUNT(*) FROM topic_messages tm
                  JOIN chat_messages m ON m.message_id = tm.message_id
                 WHERE tm.topic_id = s.topic_id
                   AND (m.created_at, m.rowid) <= (u.created_at, u.rowid))",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Keeps what the summary's writer suggested the owner may say next. A tap sends the words as the
/// owner's own, so nothing is kept from a summary built from outside text.
pub fn save_prompts(conn: &Connection, topic_id: &str, prompts: &[String]) -> Result<()> {
    if prompts.is_empty() {
        return Ok(());
    }
    conn.execute(
        "UPDATE topic_summaries SET prompts = ?2 WHERE topic_id = ?1 AND tainted = 0",
        params![topic_id, serde_json::to_string(prompts)?],
    )?;
    Ok(())
}

/// Writes (or replaces) a topic's summary, read up to `upto_message_id`. The suggestions of the one
/// before go with it ([`save_prompts`] adds the new ones).
pub fn save(
    conn: &Connection,
    topic_id: &str,
    summary: &str,
    line: &str,
    upto_message_id: &str,
    tainted: bool,
    model: &str,
) -> Result<()> {
    let covers: i64 =
        conn.query_row(COVERS_SQL, params![topic_id, upto_message_id], |r| r.get(0))?;
    conn.execute(
        "INSERT INTO topic_summaries (topic_id, summary, line, upto_message_id, covers, tainted, model, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(topic_id) DO UPDATE SET summary = excluded.summary, line = excluded.line,
             upto_message_id = excluded.upto_message_id, covers = excluded.covers,
             tainted = excluded.tainted, model = excluded.model, updated_at = excluded.updated_at,
             prompts = NULL",
        params![
            topic_id,
            summary,
            line,
            upto_message_id,
            covers,
            i64::from(tainted),
            model,
            Utc::now().to_rfc3339()
        ],
    )?;
    Ok(())
}

/// Deletes summaries that no longer match their topic. Returns how many.
pub fn drop_invalid(conn: &Connection, thread_id: &str) -> Result<usize> {
    let ids: Vec<String> = conn
        .prepare(
            "SELECT s.topic_id FROM topic_summaries s JOIN topics t ON t.id = s.topic_id
              WHERE t.thread_id = ?1",
        )?
        .query_map(params![thread_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut dropped = 0;
    for id in ids {
        if valid(conn, &id)?.is_none() {
            dropped += conn.execute(
                "DELETE FROM topic_summaries WHERE topic_id = ?1",
                params![id],
            )?;
        }
    }
    Ok(dropped)
}

/// A topic that needs a summary written or extended.
#[derive(Debug, Clone)]
pub struct Due {
    pub topic: TopicRow,
    /// The valid summary to extend, if there is one.
    pub prior: Option<Summary>,
    /// The messages it has not read yet: on the record, no notices, oldest first.
    pub messages: Vec<StoredMessage>,
}

/// What makes a topic due, and how much one pass takes on.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// How long the topic must have been quiet.
    pub quiet: Duration,
    /// The fewest unread messages worth a summary.
    pub min_new: usize,
    /// The most messages read for one topic; the rest is caught up on later passes.
    pub max_messages: usize,
    /// The most topics in one pass.
    pub topics: usize,
}

/// Topics whose summary is missing or behind, within `limits`: open ones, the most recently
/// active first, each with the messages after what its summary has read. The ones in `skip` are
/// passed over and take no place in the pass.
pub fn due(
    conn: &Connection,
    thread_id: &str,
    now: DateTime<Utc>,
    limits: Limits,
    skip: &std::collections::HashSet<String>,
) -> Result<Vec<Due>> {
    drop_invalid(conn, thread_id)?;
    let cutoff = (now - limits.quiet).to_rfc3339();
    let mut stmt = conn.prepare(&format!(
        "SELECT {} FROM topics t
          WHERE t.thread_id = ?1 AND t.state = 'open' AND t.merged_into IS NULL
            AND t.removed_at IS NULL AND t.last_activity_at <= ?2
          ORDER BY t.last_activity_at DESC, t.id",
        store::COLUMNS
            .split(", ")
            .map(|c| format!("t.{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))?;
    let topics = stmt
        .query_map(params![thread_id, cutoff], row_to_topic)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let columns = STORED_COLUMNS
        .split(", ")
        .map(|c| format!("m.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = Vec::new();
    for topic in topics {
        if out.len() >= limits.topics {
            break;
        }
        if skip.contains(&topic.id) {
            continue;
        }
        let prior = valid(conn, &topic.id)?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {columns} FROM topic_messages tm
               JOIN chat_messages m ON m.message_id = tm.message_id AND m.off_record = 0
              WHERE tm.topic_id = ?1
                AND (?2 IS NULL OR (m.created_at, m.rowid) >
                     (SELECT u.created_at, u.rowid FROM chat_messages u WHERE u.message_id = ?2))
              ORDER BY m.created_at, m.rowid"
        ))?;
        let upto = prior.as_ref().map(|p| p.upto_message_id.clone());
        let messages: Vec<StoredMessage> = stmt
            .query_map(params![topic.id, upto], stored_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|m| !m.is_notice())
            .collect();
        if messages.len() < limits.min_new {
            continue;
        }
        out.push(Due {
            topic,
            prior,
            messages: messages.into_iter().take(limits.max_messages).collect(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::actions::{self, Ctx};
    use super::super::testkit::{main_with_messages, migrated};
    use super::super::wire::Target;
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn topic(conn: &Connection, which: &[usize], m: &[String]) -> String {
        let ids: Vec<String> = which.iter().map(|i| m[*i].clone()).collect();
        let out = actions::fold(
            conn,
            &ids,
            &Target::New {
                name: "Fees".into(),
            },
            Ctx::owner(None),
        )
        .unwrap();
        out.topics[0].id.clone()
    }

    fn due_now(conn: &Connection, thread: &str, min_new: usize) -> Vec<Due> {
        due(
            conn,
            thread,
            Utc::now() + Duration::days(1),
            Limits {
                quiet: Duration::minutes(15),
                min_new,
                max_messages: 50,
                topics: 10,
            },
            &Default::default(),
        )
        .unwrap()
    }

    #[test]
    fn a_new_topic_is_due_and_an_extended_summary_is_due_only_for_what_is_new() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 8);
        let t = topic(&conn, &[0, 1, 2, 3], &m);
        let d = due_now(&conn, &thread, 4);
        assert_eq!(d.len(), 1);
        assert!(d[0].prior.is_none());
        assert_eq!(d[0].messages.len(), 4);
        assert!(
            due_now(&conn, &thread, 5).is_empty(),
            "not enough new messages"
        );

        save(
            &conn,
            &t,
            "Fees summary",
            "Fees: due Friday",
            &m[3],
            false,
            "test",
        )
        .unwrap();
        assert!(due_now(&conn, &thread, 1).is_empty(), "nothing new yet");
        actions::fold(
            &conn,
            &[m[4].clone(), m[5].clone()],
            &Target::Topic { id: t.clone() },
            Ctx::owner(None),
        )
        .unwrap();
        let d = due_now(&conn, &thread, 2);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].prior.as_ref().unwrap().line, "Fees: due Friday");
        let new: Vec<&str> = d[0]
            .messages
            .iter()
            .map(|x| x.message.content.as_str())
            .collect();
        assert_eq!(new, ["message 4", "message 5"]);
    }

    #[test]
    fn a_topic_still_active_is_left_alone() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 4);
        topic(&conn, &[0, 1, 2, 3], &m);
        // The topic's last activity is 10:03 on 12-01; "now" is only five minutes later.
        let d = due(
            &conn,
            &thread,
            at("2026-12-01T10:08:00Z"),
            Limits {
                quiet: Duration::minutes(15),
                min_new: 1,
                max_messages: 50,
                topics: 10,
            },
            &Default::default(),
        )
        .unwrap();
        assert!(d.is_empty());
    }

    #[test]
    fn a_summary_stops_counting_once_a_message_leaves_the_topic_or_is_deleted() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 6);
        let t = topic(&conn, &[0, 1, 2, 3], &m);
        save(&conn, &t, "S", "L", &m[3], false, "test").unwrap();
        assert!(valid(&conn, &t).unwrap().is_some());

        // Moving one out breaks it.
        actions::move_messages(&conn, &t, &[m[1].clone()], &Target::Loose, Ctx::owner(None))
            .unwrap();
        assert!(valid(&conn, &t).unwrap().is_none());
        assert_eq!(drop_invalid(&conn, &thread).unwrap(), 1);

        // A summary read up to a message that is then deleted is gone too.
        save(&conn, &t, "S", "L", &m[3], false, "test").unwrap();
        assert!(valid(&conn, &t).unwrap().is_some());
        crate::chat::delete_messages_from(&conn, &thread, &m[3]).unwrap();
        assert!(valid(&conn, &t).unwrap().is_none());
    }

    #[test]
    fn a_message_filed_into_the_past_breaks_the_summary_but_new_ones_do_not() {
        let conn = migrated();
        let (_thread, m) = main_with_messages(&conn, 6);
        let t = topic(&conn, &[1, 2, 3], &m);
        save(&conn, &t, "S", "L", &m[3], false, "test").unwrap();
        actions::fold(
            &conn,
            &[m[5].clone()],
            &Target::Topic { id: t.clone() },
            Ctx::owner(None),
        )
        .unwrap();
        assert!(
            valid(&conn, &t).unwrap().is_some(),
            "a newer message is just not read yet"
        );
        actions::fold(
            &conn,
            &[m[0].clone()],
            &Target::Topic { id: t.clone() },
            Ctx::owner(None),
        )
        .unwrap();
        assert!(valid(&conn, &t).unwrap().is_none());
    }

    #[test]
    fn notices_are_never_handed_to_a_summary() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 4);
        topic(&conn, &[0, 1, 2, 3], &m);
        conn.execute(
            "UPDATE chat_messages SET meta = json_object('notice', json_object('kind','drive_on')) WHERE message_id = ?1",
            params![m[1]],
        )
        .unwrap();
        let d = due_now(&conn, &thread, 1);
        assert_eq!(d[0].messages.len(), 3);
    }
}
