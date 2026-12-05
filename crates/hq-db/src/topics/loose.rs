//! Messages that belong to no topic, as the classifier reads them (`sql/178_topic_classifier.sql`),
//! and the offer to fold a new subject.
//!
//! Only plain chat is a candidate: on the record, not a notice, not a helper's work post (those
//! carry their own stamp and already have a topic or none on purpose), not yet seen by nobody, and
//! newer than the place the classifier already read to.

use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};

use crate::chat::{STORED_COLUMNS, StoredMessage, stored_row};

/// The newest messages the classifier reads in one batch.
pub const MAX_BATCH: usize = 60;

/// A place in the chat: a message's time and row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub created_at: String,
    pub rowid: i64,
}

/// Where the classifier read to last time.
pub fn marker(conn: &Connection, thread_id: &str) -> Result<Option<Place>> {
    Ok(conn
        .query_row(
            "SELECT upto_created_at, upto_rowid FROM topic_classified WHERE thread_id = ?1",
            params![thread_id],
            |r| {
                Ok(Place {
                    created_at: r.get(0)?,
                    rowid: r.get(1)?,
                })
            },
        )
        .optional()?)
}

/// Moves the marker to the newest message of a batch (never backwards).
pub fn advance(conn: &Connection, thread_id: &str, to_message: &str) -> Result<()> {
    let Some((created_at, rowid)) = crate::chat::message_position(conn, thread_id, to_message)?
    else {
        return Ok(());
    };
    conn.execute(
        "INSERT INTO topic_classified (thread_id, upto_created_at, upto_rowid, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(thread_id) DO UPDATE SET upto_created_at = excluded.upto_created_at,
             upto_rowid = excluded.upto_rowid, updated_at = excluded.updated_at
          WHERE (excluded.upto_created_at, excluded.upto_rowid) >
                (topic_classified.upto_created_at, topic_classified.upto_rowid)",
        params![thread_id, created_at, rowid, Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

/// Loose messages after the marker that the owner has had the chance to read (`seen_until` is the
/// last moment they were provably there), oldest first, at most `limit`.
pub fn candidates(
    conn: &Connection,
    thread_id: &str,
    seen_until: &str,
    limit: usize,
) -> Result<Vec<StoredMessage>> {
    let marker = marker(conn, thread_id)?;
    let (after_at, after_rowid) = marker
        .map(|p| (p.created_at, p.rowid))
        .unwrap_or_else(|| (String::new(), 0));
    let columns = STORED_COLUMNS
        .split(", ")
        .map(|c| format!("m.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut stmt = conn.prepare(&format!(
        "SELECT {columns} FROM chat_messages m
          WHERE m.thread_id = ?1 AND m.off_record = 0 AND m.role IN ('user', 'assistant')
            AND (m.created_at, m.rowid) > (?2, ?3) AND m.created_at <= ?4
            AND NOT EXISTS (SELECT 1 FROM topic_messages tm WHERE tm.message_id = m.message_id)
            AND (m.meta IS NULL OR NOT json_valid(m.meta)
                 OR (json_extract(m.meta, '$.notice') IS NULL AND json_extract(m.meta, '$.work') IS NULL))
          ORDER BY m.created_at, m.rowid
          LIMIT ?5"
    ))?;
    let rows = stmt.query_map(
        params![thread_id, after_at, after_rowid, seen_until, limit as i64],
        stored_row,
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Records how sure the classifier was about a message it filed.
pub fn set_confidence(conn: &Connection, message_id: &str, confidence: f64) -> Result<()> {
    conn.execute(
        "UPDATE topic_messages SET confidence = ?2 WHERE message_id = ?1 AND source = 'classifier'",
        params![message_id, confidence],
    )?;
    Ok(())
}

/// The `notice.kind` of an offer to fold a new subject.
pub const OFFER_KIND: &str = "fold_offer";

/// The name as a stable key, so the same subject is never offered twice.
fn subject_key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether an offer was already posted today, or ever for this name.
pub fn offer_blocked(conn: &Connection, thread_id: &str, name: &str) -> Result<bool> {
    if crate::chat::notice_exists(conn, thread_id, OFFER_KIND, &subject_key(name))? {
        return Ok(true);
    }
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM chat_messages WHERE thread_id = ?1
           AND json_extract(meta, '$.notice.kind') = ?2 AND created_at > ?3)",
        params![
            thread_id,
            OFFER_KIND,
            (Utc::now() - chrono::Duration::hours(24)).to_rfc3339()
        ],
        |r| r.get(0),
    )?)
}

/// Posts the offer: one owner-facing line that carries `meta.fold_offer` (`docs/TOPICS_CONTRACT.md`,
/// section 9). It is a notice, so no model ever reads it as history. At most one a day, and never
/// the same name twice. Returns whether it was posted.
pub fn post_offer(
    conn: &Connection,
    thread_id: &str,
    name: &str,
    message_ids: &[String],
) -> Result<bool> {
    let Some(name) = super::store::clean_name(name) else {
        return Ok(false);
    };
    if message_ids.is_empty() || offer_blocked(conn, thread_id, &name)? {
        return Ok(false);
    }
    let meta = serde_json::json!({
        crate::chat::NOTICE_KEY: {"kind": OFFER_KIND, "subject": subject_key(&name)},
        "fold_offer": {"name": name, "message_ids": message_ids},
    });
    let text = format!(
        "These {} messages look like one new subject: \u{201c}{name}\u{201d}. Fold them into a topic?",
        message_ids.len()
    );
    crate::chat::add_message_with_meta(conn, thread_id, "assistant", &text, Some(&meta))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::filing;
    use super::super::store::{self, NameSource};
    use super::super::testkit::{main_with_messages, migrated};
    use super::*;

    #[test]
    fn candidates_are_loose_plain_chat_after_the_marker_and_before_the_unseen() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 8);
        let t = store::create(&conn, &thread, "Fees", NameSource::Owner, None).unwrap();
        filing::file(&conn, &m[1], &t.id, filing::Source::Composer).unwrap();
        conn.execute(
            "UPDATE chat_messages SET meta = '{\"work\":{\"session_id\":\"s\"}}' WHERE message_id = ?1",
            params![m[2]],
        )
        .unwrap();
        conn.execute(
            "UPDATE chat_messages SET off_record = 1 WHERE message_id = ?1",
            params![m[3]],
        )
        .unwrap();
        let ids = |v: Vec<StoredMessage>| {
            v.into_iter()
                .map(|x| x.message.message_id)
                .collect::<Vec<_>>()
        };
        // Everything up to 10:06 has been seen: 0, 4, 5, 6 are loose plain chat.
        let got = ids(candidates(&conn, &thread, "2026-12-01T10:06:00+00:00", 60).unwrap());
        assert_eq!(got, [0, 4, 5, 6].map(|i| m[i].clone()));
        advance(&conn, &thread, &m[5]).unwrap();
        let got = ids(candidates(&conn, &thread, "2026-12-01T10:07:00+00:00", 60).unwrap());
        assert_eq!(got, [6, 7].map(|i| m[i].clone()));
        // The marker never moves back.
        advance(&conn, &thread, &m[0]).unwrap();
        assert_eq!(
            marker(&conn, &thread).unwrap().unwrap().created_at,
            "2026-12-01T10:05:00+00:00"
        );
    }

    #[test]
    fn an_offer_is_a_notice_with_the_contract_meta_once_a_day_and_never_twice_for_a_name() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 3);
        assert!(post_offer(&conn, &thread, "Shop site", &m).unwrap());
        let last = crate::chat::get_messages_page(&conn, &thread, 1, None)
            .unwrap()
            .remove(0);
        assert!(last.is_notice());
        let meta = last.meta.unwrap();
        assert_eq!(meta["fold_offer"]["name"], "Shop site");
        assert_eq!(
            meta["fold_offer"]["message_ids"].as_array().unwrap().len(),
            3
        );
        assert!(!post_offer(&conn, &thread, "Shop site", &m).unwrap());
        assert!(
            !post_offer(&conn, &thread, "Another thing", &m).unwrap(),
            "one a day"
        );
        assert!(!post_offer(&conn, &thread, "", &m).unwrap());
    }
}
