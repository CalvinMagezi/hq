//! What HQ reads when it opens a topic (`topic_read`, `history_restore` with a `#tag`), and the
//! "From <topic>" links a reply keeps afterwards (`sql/179_topic_links.sql`).
//!
//! Two reads, cheapest first. [`summary_for_model`] is the topic's running summary, handed over only
//! while it is current, built from clean words, and the topic's name may reach a model
//! ([`super::trust::model_name`]): reading it can never taint a turn. [`messages`] is the topic's own
//! messages, newest last, with off-the-record ones and notices left out; those are outside text as far
//! as the turn is concerned, so the tool that serves them marks the turn like `history_restore` does.

use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, params};

use super::store::{self, TopicRow};
use super::summary;
use super::trust;
use super::wire::TopicRef;
use crate::chat::ChatMessage;

/// A topic's summary as a model may see it, with the name it may see it under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSummary {
    pub name: String,
    pub summary: String,
    pub updated_at: String,
}

/// The topic's summary for a model, or `None` when it has none that is safe to show: no summary, a
/// stale one, one built from outside words, or a topic whose name a model may not be shown.
pub fn summary_for_model(conn: &Connection, topic: &TopicRow) -> Result<Option<ModelSummary>> {
    let Some(name) = trust::model_name(conn, topic)? else {
        return Ok(None);
    };
    Ok(summary::valid(conn, &topic.id)?
        .filter(|s| !s.tainted)
        .map(|s| ModelSummary {
            name,
            summary: s.summary,
            updated_at: s.updated_at,
        }))
}

/// Messages of one topic that may be read back: on the record and not an owner-facing notice.
const READABLE: &str = "tm.topic_id = ?1 AND m.off_record = 0
    AND (m.meta IS NULL OR json_extract(m.meta, '$.notice') IS NULL)";

/// How many readable messages the topic has.
pub fn readable_count(conn: &Connection, topic_id: &str) -> Result<i64> {
    Ok(conn.query_row(
        &format!(
            "SELECT COUNT(*) FROM topic_messages tm JOIN chat_messages m ON m.message_id = tm.message_id WHERE {READABLE}"
        ),
        params![topic_id],
        |r| r.get(0),
    )?)
}

/// Up to `limit` readable messages of the topic, oldest first, ending at the newest or, with
/// `before`, at the message just older than that one. A `before` that is not in the topic reads from
/// the newest.
pub fn messages(
    conn: &Connection,
    topic_id: &str,
    limit: i64,
    before: Option<&str>,
) -> Result<Vec<ChatMessage>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT message_id, thread_id, role, content, created_at FROM (
            SELECT m.rowid AS rid, m.message_id, m.thread_id, m.role, m.content, m.created_at
              FROM topic_messages tm JOIN chat_messages m ON m.message_id = tm.message_id
             WHERE {READABLE}
               AND (?2 IS NULL OR (m.created_at, m.rowid) < (SELECT b.created_at, b.rowid FROM chat_messages b WHERE b.message_id = ?2))
             ORDER BY m.created_at DESC, m.rowid DESC
             LIMIT ?3
         ) ORDER BY created_at ASC, rid ASC"
    ))?;
    let rows = stmt.query_map(params![topic_id, before, limit.clamp(1, 200)], |r| {
        Ok(ChatMessage {
            message_id: r.get(0)?,
            thread_id: r.get(1)?,
            role: r.get(2)?,
            content: r.get(3)?,
            created_at: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The topic's readable messages written outside the chat `thread_id` (in the main chat, or in the
/// chat of a topic merged into it), newest first, as the chat and message ids.
pub fn outside_chat(
    conn: &Connection,
    topic_id: &str,
    thread_id: &str,
    limit: i64,
) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT m.thread_id, m.message_id
           FROM topic_messages tm JOIN chat_messages m ON m.message_id = tm.message_id
          WHERE {READABLE} AND m.thread_id <> ?2
          ORDER BY m.created_at DESC, m.rowid DESC LIMIT ?3"
    ))?;
    let rows = stmt.query_map(params![topic_id, thread_id, limit], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Records that a saved reply drew on these topics. Unknown ids are skipped; a repeat is a no-op.
pub fn link(
    conn: &Connection,
    reply_id: &str,
    thread_id: &str,
    topic_ids: &[String],
) -> Result<()> {
    for id in topic_ids {
        conn.execute(
            "INSERT OR IGNORE INTO topic_links (message_id, thread_id, topic_id, created_at)
             SELECT ?1, ?2, t.id, ?4 FROM topics t WHERE t.id = ?3",
            params![reply_id, thread_id, id, Utc::now().to_rfc3339()],
        )?;
    }
    Ok(())
}

/// The topics a reply drew on, for its "From <topic>" chips, oldest link first. A topic since merged
/// is shown as the topic it became; a removed one is left out.
pub fn from_topics(conn: &Connection, topic_ids: &[String]) -> Result<Vec<TopicRef>> {
    let mut out: Vec<TopicRef> = Vec::new();
    for id in topic_ids {
        if let Some(t) = store::resolve(conn, id)?
            && !out.iter().any(|r| r.id == t.id)
        {
            out.push(t.as_ref());
        }
    }
    Ok(out)
}

/// Most related topics a topic page lists.
const MAX_RELATED: usize = 5;

/// Topics that HQ's own replies tied to this one: a reply filed in this topic that read another
/// (`topic_links`), or a reply filed in another that read this one. Counted, strongest first; the
/// score is the count over five, at most 1. This is what R5 "related" means until a topic has its
/// own embedding; nothing here reads a message.
pub fn related(conn: &Connection, topic_id: &str) -> Result<Vec<super::wire::RelatedTopic>> {
    let mut stmt = conn.prepare(
        "SELECT other, COUNT(*) FROM (
            SELECT l.topic_id AS other FROM topic_links l
              JOIN topic_messages tm ON tm.message_id = l.message_id AND tm.topic_id = ?1
             WHERE l.topic_id <> ?1
            UNION ALL
            SELECT tm.topic_id AS other FROM topic_links l
              JOIN topic_messages tm ON tm.message_id = l.message_id
             WHERE l.topic_id = ?1 AND tm.topic_id <> ?1)
         GROUP BY other ORDER BY COUNT(*) DESC, other",
    )?;
    let rows = stmt.query_map(params![topic_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut out: Vec<super::wire::RelatedTopic> = Vec::new();
    for row in rows {
        let (id, n) = row?;
        if let Some(t) = store::resolve(conn, &id)?
            && t.id != topic_id
            && !out.iter().any(|r| r.topic.id == t.id)
        {
            out.push(super::wire::RelatedTopic {
                topic: t.as_ref(),
                kind: "referenced".into(),
                score: (n as f64 / 5.0).min(1.0),
            });
        }
        if out.len() >= MAX_RELATED {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::store::NameSource;
    use super::super::{filing, testkit};
    use super::*;

    fn topic_with(
        conn: &Connection,
        n: usize,
        name: &str,
        source: NameSource,
    ) -> (String, Vec<String>) {
        let (thread, ids) = testkit::main_with_messages(conn, n);
        let t = store::create(conn, &thread, name, source, None).unwrap();
        for id in &ids {
            filing::file(conn, id, &t.id, filing::Source::Composer).unwrap();
        }
        (t.id, ids)
    }

    #[test]
    fn it_reads_the_newest_messages_oldest_first_and_pages_back() {
        let conn = testkit::migrated();
        let (topic, ids) = topic_with(&conn, 6, "Fees", NameSource::Owner);
        let newest = messages(&conn, &topic, 3, None).unwrap();
        let got: Vec<&str> = newest.iter().map(|m| m.message_id.as_str()).collect();
        assert_eq!(got, [&ids[3][..], &ids[4][..], &ids[5][..]]);
        let older = messages(&conn, &topic, 3, Some(&ids[3])).unwrap();
        let got: Vec<&str> = older.iter().map(|m| m.message_id.as_str()).collect();
        assert_eq!(got, [&ids[0][..], &ids[1][..], &ids[2][..]]);
        assert_eq!(readable_count(&conn, &topic).unwrap(), 6);
    }

    #[test]
    fn off_the_record_messages_and_notices_are_never_read_back() {
        let conn = testkit::migrated();
        let (topic, ids) = topic_with(&conn, 4, "Fees", NameSource::Owner);
        conn.execute(
            "UPDATE chat_messages SET off_record = 1 WHERE message_id = ?1",
            params![ids[1]],
        )
        .unwrap();
        conn.execute(
            "UPDATE chat_messages SET meta = '{\"notice\":{\"kind\":\"drive_on\"}}' WHERE message_id = ?1",
            params![ids[2]],
        )
        .unwrap();
        let got = messages(&conn, &topic, 10, None).unwrap();
        let got: Vec<&str> = got.iter().map(|m| m.message_id.as_str()).collect();
        assert_eq!(got, [&ids[0][..], &ids[3][..]]);
        assert_eq!(readable_count(&conn, &topic).unwrap(), 2);
    }

    #[test]
    fn a_summary_reaches_a_model_only_when_current_clean_and_the_name_is_allowed() {
        let conn = testkit::migrated();
        let (topic, ids) = topic_with(&conn, 4, "Fees", NameSource::Owner);
        let row = store::get(&conn, &topic).unwrap().unwrap();
        assert_eq!(summary_for_model(&conn, &row).unwrap(), None, "none yet");
        summary::save(
            &conn,
            &topic,
            "Fees were set to 5%.",
            "Fees at 5%",
            &ids[3],
            false,
            "m",
        )
        .unwrap();
        let got = summary_for_model(&conn, &row).unwrap().unwrap();
        assert_eq!(
            (got.name.as_str(), got.summary.as_str()),
            ("Fees", "Fees were set to 5%.")
        );
        summary::save(
            &conn,
            &topic,
            "Built from outside words.",
            "x",
            &ids[3],
            true,
            "m",
        )
        .unwrap();
        assert_eq!(summary_for_model(&conn, &row).unwrap(), None, "tainted");
        summary::save(&conn, &topic, "Fine again.", "x", &ids[3], false, "m").unwrap();
        conn.execute(
            "DELETE FROM chat_messages WHERE message_id = ?1",
            params![ids[0]],
        )
        .unwrap();
        assert_eq!(
            summary_for_model(&conn, &row).unwrap(),
            None,
            "stale after a delete"
        );
    }

    #[test]
    fn an_hq_made_name_shows_the_summary_too() {
        let conn = testkit::migrated();
        let (topic, ids) = topic_with(&conn, 2, "Guess", NameSource::Hq);
        summary::save(&conn, &topic, "s", "l", &ids[1], false, "m").unwrap();
        let row = store::get(&conn, &topic).unwrap().unwrap();
        let shown = summary_for_model(&conn, &row).unwrap().unwrap();
        assert_eq!(shown.name, "Guess");
    }

    #[test]
    fn links_are_idempotent_and_skip_unknown_topics() {
        let conn = testkit::migrated();
        let (topic, ids) = topic_with(&conn, 3, "Fees", NameSource::Owner);
        let thread = crate::chat::main_thread(&conn).unwrap().thread_id;
        let reply = crate::chat::add_message(&conn, &thread, "assistant", "reply").unwrap();
        link(
            &conn,
            &reply.message_id,
            &thread,
            &[topic.clone(), topic.clone(), "nope".into()],
        )
        .unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM topic_links WHERE message_id = ?1",
                params![reply.message_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let refs = from_topics(&conn, std::slice::from_ref(&topic)).unwrap();
        assert_eq!(
            refs,
            vec![TopicRef {
                id: topic,
                tag: "fees".into(),
                name: "Fees".into()
            }]
        );
        let _ = ids;
    }

    #[test]
    fn related_counts_replies_that_tied_two_topics_either_way() {
        let conn = testkit::migrated();
        let (a, _) = topic_with(&conn, 2, "Fees", NameSource::Owner);
        let thread = crate::chat::main_thread(&conn).unwrap().thread_id;
        let b = store::create(&conn, &thread, "Site", NameSource::Owner, None)
            .unwrap()
            .id;
        for _ in 0..2 {
            // A reply filed in Site that read Fees.
            let reply = crate::chat::add_message(&conn, &thread, "assistant", "r").unwrap();
            filing::file(&conn, &reply.message_id, &b, filing::Source::Turn).unwrap();
            link(&conn, &reply.message_id, &thread, std::slice::from_ref(&a)).unwrap();
        }
        let from_fees = related(&conn, &a).unwrap();
        assert_eq!(from_fees.len(), 1);
        assert_eq!(
            (from_fees[0].topic.tag.as_str(), from_fees[0].kind.as_str()),
            ("site", "referenced")
        );
        assert!((from_fees[0].score - 0.4).abs() < 1e-9);
        let from_site = related(&conn, &b).unwrap();
        assert_eq!(from_site[0].topic.tag, "fees");
        assert!(related(&conn, "nothing").unwrap().is_empty());
    }
}
