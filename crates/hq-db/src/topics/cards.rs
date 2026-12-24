//! The card under a reply that passed work to a topic, or offers to (`docs/TOPICS_CONTRACT.md`
//! section 11). It is part of the saved reply, `meta.topic_cards`, so every device draws the same
//! one and an answer on one of them stands on all.
//!
//! The words an offer would send are the ones saved here and shown on the card. A tap names the
//! card, never the words, so an app cannot be made to send something the owner did not read.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::filing::{self, Source};
use super::wire::TopicRef;

pub const META_KEY: &str = "topic_cards";
/// Most cards one reply carries.
pub const MAX_PER_REPLY: usize = 3;
/// How long a "Not now" keeps HQ from offering the same topic again.
const DECLINED_DAYS: i64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The work already runs in the topic's chat: the card leads there.
    Sent,
    /// Nothing has happened: a tap sends `prompt` in the topic's chat, making the topic first when
    /// there is none.
    Offer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Taken,
    Declined,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicCard {
    pub kind: Kind,
    /// Absent on an offer to start a topic that does not exist yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<TopicRef>,
    /// The topic's name, or the one it would get.
    pub name: String,
    pub prompt: String,
    /// What the owner did with an offer; absent while it waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
}

fn at(index: usize) -> String {
    format!("$.{META_KEY}[{index}]")
}

/// Card `index` of a reply in the main chat.
pub fn read(conn: &Connection, message_id: &str, index: usize) -> Result<Option<TopicCard>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT json_extract(m.meta, ?2) FROM chat_messages m
              WHERE m.message_id = ?1 AND m.role = 'assistant' AND json_valid(m.meta)",
            params![message_id, at(index)],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()))
}

/// Writes the owner's answer on an offer. False when there is no such offer or it was answered
/// already, so of two devices tapping at once only one goes on.
pub fn answer(conn: &Connection, message_id: &str, index: usize, with: Answer) -> Result<bool> {
    let word = serde_json::to_value(with)?;
    let changed = conn.execute(
        "UPDATE chat_messages SET meta = json_set(meta, ?2 || '.answer', ?3)
          WHERE message_id = ?1 AND json_valid(meta)
            AND json_extract(meta, ?2 || '.kind') = 'offer'
            AND json_extract(meta, ?2 || '.answer') IS NULL",
        params![message_id, at(index), word.as_str()],
    )?;
    if changed == 1 {
        // The counter every device compares (`store::rev`): with it moved, they read the reply again.
        conn.execute(
            "INSERT INTO topic_events (thread_id, action, actor, created_at)
             SELECT thread_id, 'card', 'owner', ?2 FROM chat_messages WHERE message_id = ?1",
            params![message_id, Utc::now().to_rfc3339()],
        )?;
    }
    Ok(changed == 1)
}

/// Puts an offer back to waiting: the tap could not be carried out.
pub fn reopen(conn: &Connection, message_id: &str, index: usize) -> Result<()> {
    conn.execute(
        "UPDATE chat_messages SET meta = json_remove(meta, ?2 || '.answer') WHERE message_id = ?1",
        params![message_id, at(index)],
    )?;
    Ok(())
}

/// Names the topic a taken offer went to, so its card leads there.
pub fn set_topic(
    conn: &Connection,
    message_id: &str,
    index: usize,
    topic: &TopicRef,
) -> Result<()> {
    conn.execute(
        "UPDATE chat_messages SET meta = json_set(meta, ?2 || '.topic', json(?3), ?2 || '.name', ?4)
          WHERE message_id = ?1",
        params![
            message_id,
            at(index),
            serde_json::to_string(topic)?,
            topic.name
        ],
    )?;
    Ok(())
}

/// Whether the owner said "Not now" to this topic lately, or an offer of it still waits.
pub fn offered_lately(
    conn: &Connection,
    thread_id: &str,
    name: &str,
    now: DateTime<Utc>,
) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM chat_messages m, json_each(m.meta, '$.topic_cards') card
             WHERE m.thread_id = ?1 AND m.role = 'assistant' AND m.created_at > ?3
               AND json_valid(m.meta)
               AND json_extract(card.value, '$.kind') = 'offer'
               AND lower(json_extract(card.value, '$.name')) = lower(?2)
               AND COALESCE(json_extract(card.value, '$.answer'), 'declined') = 'declined')",
        params![
            thread_id,
            name,
            (now - Duration::days(DECLINED_DAYS)).to_rfc3339()
        ],
        |r| r.get(0),
    )?)
}

/// Files the reply that carried a taken offer and the owner's message it answered in the topic, so
/// the topic starts with what led to it. Messages of another topic, or off the record, stay put.
pub fn file_origin(conn: &Connection, message_id: &str, topic_id: &str) -> Result<()> {
    let asked: Option<String> = conn
        .query_row(
            "SELECT u.message_id FROM chat_messages r
               JOIN chat_messages u ON u.thread_id = r.thread_id AND u.role = 'user'
                AND (u.created_at, u.rowid) < (r.created_at, r.rowid)
              WHERE r.message_id = ?1
              ORDER BY u.created_at DESC, u.rowid DESC LIMIT 1",
            params![message_id],
            |r| r.get(0),
        )
        .optional()?;
    for id in asked.as_deref().into_iter().chain([message_id]) {
        filing::file(conn, id, topic_id, Source::Turn)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::store::{self, NameSource};
    use super::super::testkit::migrated;
    use super::*;
    use serde_json::json;

    fn offer(conn: &Connection, name: &str) -> (String, String, String) {
        let main = crate::chat::main_thread(conn).unwrap().thread_id;
        let asked = crate::chat::add_message(conn, &main, "user", "which laptop?").unwrap();
        let card = TopicCard {
            kind: Kind::Offer,
            topic: None,
            name: name.into(),
            prompt: "Compare three laptops".into(),
            answer: None,
        };
        let meta = json!({ META_KEY: [card] });
        let reply =
            crate::chat::add_message_with_meta(conn, &main, "assistant", "Three.", Some(&meta))
                .unwrap();
        (main, asked.message_id, reply.message_id)
    }

    #[test]
    fn an_offer_is_answered_once() {
        let conn = migrated();
        let (main, _, reply) = offer(&conn, "Laptop");
        assert_eq!(read(&conn, &reply, 0).unwrap().unwrap().answer, None);
        assert!(read(&conn, &reply, 1).unwrap().is_none());
        assert!(!answer(&conn, &reply, 1, Answer::Taken).unwrap());
        assert!(answer(&conn, &reply, 0, Answer::Taken).unwrap());
        assert!(!answer(&conn, &reply, 0, Answer::Declined).unwrap());
        reopen(&conn, &reply, 0).unwrap();
        assert!(answer(&conn, &reply, 0, Answer::Taken).unwrap());
        let t = store::create(&conn, &main, "Laptop", NameSource::Hq, None).unwrap();
        set_topic(&conn, &reply, 0, &t.as_ref()).unwrap();
        let card = read(&conn, &reply, 0).unwrap().unwrap();
        assert_eq!(
            (card.answer, card.topic),
            (Some(Answer::Taken), Some(t.as_ref()))
        );
    }

    #[test]
    fn a_topic_is_not_offered_again_while_one_waits_or_after_not_now() {
        let conn = migrated();
        let (main, _, reply) = offer(&conn, "Laptop");
        let lately = |name: &str, now| offered_lately(&conn, &main, name, now).unwrap();
        assert!(lately("laptop", Utc::now()));
        assert!(!lately("Garden", Utc::now()));
        answer(&conn, &reply, 0, Answer::Declined).unwrap();
        assert!(lately("Laptop", Utc::now()));
        assert!(!lately("Laptop", Utc::now() + Duration::days(8)));
        reopen(&conn, &reply, 0).unwrap();
        answer(&conn, &reply, 0, Answer::Taken).unwrap();
        assert!(!lately("Laptop", Utc::now()));
    }

    #[test]
    fn a_topic_started_from_an_offer_holds_the_question_and_the_reply() {
        let conn = migrated();
        let (main, asked, reply) = offer(&conn, "Laptop");
        let t = store::create(&conn, &main, "Laptop", NameSource::Hq, None).unwrap();
        file_origin(&conn, &reply, &t.id).unwrap();
        for id in [asked, reply] {
            assert_eq!(filing::topic_id_of(&conn, &id).unwrap(), Some(t.id.clone()));
        }
    }
}
