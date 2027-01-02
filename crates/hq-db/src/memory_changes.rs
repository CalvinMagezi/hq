//! "Did this replace that?": the questions HQ raises when a new memory may have changed an older
//! one (`sql/282_memory_changes.sql`). Only the owner's answer retires anything, and the retired
//! note is marked out of date, not deleted.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::HashSet;

/// The longest note a question quotes, in characters.
const QUOTE_CHARS: usize = 140;
/// An answered question stays listed this long, so it can be taken back.
const ANSWERED_SHOWN_SECS: i64 = 24 * 3600;

/// What the owner said, or has not yet said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Asked,
    Replaced,
    KeptBoth,
}

impl Answer {
    pub fn as_str(self) -> &'static str {
        match self {
            Answer::Asked => "asked",
            Answer::Replaced => "replaced",
            Answer::KeptBoth => "kept_both",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "asked" => Some(Answer::Asked),
            "replaced" => Some(Answer::Replaced),
            "kept_both" => Some(Answer::KeptBoth),
            _ => None,
        }
    }
}

/// One question, with both notes' words.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    pub new_id: i64,
    pub old_id: i64,
    pub new: String,
    pub old: String,
    pub status: Answer,
}

/// The words of a memory that is in use and is the owner's own.
pub fn active_summary(conn: &Connection, id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT COALESCE(NULLIF(summary, ''), content, '') FROM memories
              WHERE id = ?1 AND status = 'active' AND origin = 'owner'",
            [id],
            |r| r.get(0),
        )
        .optional()?)
}

/// Raises a question. Asking the same pair twice keeps the first answer.
pub fn ask(conn: &Connection, new_id: i64, old_id: i64) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO memory_changes (new_id, old_id, created_at) VALUES (?1, ?2, ?3)",
        params![new_id, old_id, chrono::Utc::now().timestamp()],
    )?;
    Ok(())
}

fn quote(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() > QUOTE_CHARS {
        let cut: String = one_line.chars().take(QUOTE_CHARS).collect();
        format!("{}…", cut.trim_end())
    } else {
        one_line
    }
}

/// A question is listed while it can still be answered or taken back: the new note is in use, and
/// the older one is either in use or was retired by this very question.
const LISTED: &str = "SELECT c.new_id, c.old_id,
        COALESCE(NULLIF(n.summary, ''), n.content, ''),
        COALESCE(NULLIF(o.summary, ''), o.content, ''), c.status
   FROM memory_changes c
   JOIN memories n ON n.id = c.new_id AND n.status = 'active' AND n.origin = 'owner'
   JOIN memories o ON o.id = c.old_id AND o.origin = 'owner'
        AND (o.status = 'active' OR (c.status = 'replaced' AND o.status = 'superseded'))";

fn read(r: &rusqlite::Row) -> rusqlite::Result<Change> {
    let status: String = r.get(4)?;
    Ok(Change {
        new_id: r.get(0)?,
        old_id: r.get(1)?,
        new: quote(&r.get::<_, String>(2)?),
        old: quote(&r.get::<_, String>(3)?),
        status: Answer::parse(&status).unwrap_or(Answer::Asked),
    })
}

/// The open questions about memories saved while answering the owner's message `message_id`.
pub fn for_turn(conn: &Connection, message_id: &str) -> Result<Vec<Change>> {
    let sql = format!(
        "{LISTED} WHERE n.source_message_id = ?1 AND c.status = 'asked'
          ORDER BY c.new_id, c.old_id LIMIT 3"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([message_id], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Open questions, newest first, then ones answered in the last day.
pub fn recent(conn: &Connection, now: i64, limit: i64) -> Result<Vec<Change>> {
    let sql = format!(
        "{LISTED} WHERE c.status = 'asked' OR c.decided_at >= ?1
          ORDER BY c.status != 'asked', c.created_at DESC, c.new_id DESC LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![now - ANSWERED_SHOWN_SECS, limit], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The pairs the owner has said are both true, as `(new_id, old_id)`, where the newer note is one
/// of `new_ids`. One read for a whole set of notes: recall compares every pair of its candidates.
pub fn kept_both(conn: &Connection, new_ids: &[i64]) -> Result<HashSet<(i64, i64)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT new_id, old_id FROM memory_changes
          WHERE status = 'kept_both' AND new_id IN (SELECT value FROM json_each(?1))",
    )?;
    let rows = stmt.query_map([serde_json::to_string(new_ids)?], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The owner's answer. Replacing marks the older note out of date and moves its pin to the new
/// one; any other answer puts both back as they were. Returns false when there is no such question.
pub fn answer(conn: &Connection, new_id: i64, old_id: i64, to: Answer) -> Result<bool> {
    crate::write_tx::atomically(conn, "answer_memory_change", || {
        let held: Option<(String, bool)> = conn
            .query_row(
                "SELECT status, moved_pin FROM memory_changes WHERE new_id = ?1 AND old_id = ?2",
                params![new_id, old_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((was, mut moved_pin)) = held else {
            return Ok(false);
        };
        let was = Answer::parse(&was).unwrap_or(Answer::Asked);
        if was != to && to == Answer::Replaced {
            moved_pin = conn.query_row(
                "SELECT o.pinned = 1 AND n.pinned = 0 FROM memories o, memories n
                  WHERE o.id = ?2 AND n.id = ?1",
                params![new_id, old_id],
                |r| r.get(0),
            )?;
            conn.execute(
                "UPDATE memories SET status = 'superseded' WHERE id = ?1",
                [old_id],
            )?;
            if moved_pin {
                conn.execute("UPDATE memories SET pinned = 1 WHERE id = ?1", [new_id])?;
            }
        } else if was != to && was == Answer::Replaced {
            conn.execute(
                "UPDATE memories SET status = 'active' WHERE id = ?1 AND status = 'superseded'",
                [old_id],
            )?;
            if moved_pin {
                conn.execute("UPDATE memories SET pinned = 0 WHERE id = ?1", [new_id])?;
                moved_pin = false;
            }
        }
        let decided = (to != Answer::Asked).then(|| chrono::Utc::now().timestamp());
        conn.execute(
            "UPDATE memory_changes SET status = ?3, moved_pin = ?4, decided_at = ?5
              WHERE new_id = ?1 AND old_id = ?2",
            params![new_id, old_id, to.as_str(), moved_pin, decided],
        )?;
        Ok(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn add(conn: &Connection, text: &str, pinned: bool, turn: &str) -> i64 {
        conn.execute(
            "INSERT INTO memories (content, summary, source, created_at, origin, pinned, source_message_id)
             VALUES (?1, ?1, 'chat-turn', '2026-12-01T00:00:00+00:00', 'owner', ?2, ?3)",
            params![text, pinned, turn],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn standing(conn: &Connection, id: i64) -> (String, bool) {
        conn.query_row(
            "SELECT status, pinned FROM memories WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn replacing_retires_the_older_note_and_can_be_taken_back() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|conn| {
            let old = add(conn, "Delivery is Thursday", true, "m-1");
            let new = add(conn, "Delivery is Friday", false, "m-2");
            ask(conn, new, old)?;
            assert_eq!(for_turn(conn, "m-2")?.len(), 1);

            assert!(answer(conn, new, old, Answer::Replaced)?);
            assert_eq!(standing(conn, old).0, "superseded");
            assert!(standing(conn, new).1, "the pin moves to the new note");
            assert!(for_turn(conn, "m-2")?.is_empty());
            let now = chrono::Utc::now().timestamp();
            assert_eq!(recent(conn, now, 5)?[0].status, Answer::Replaced);

            assert!(answer(conn, new, old, Answer::Asked)?);
            assert_eq!(standing(conn, old), ("active".to_string(), true));
            assert!(!standing(conn, new).1);

            assert!(answer(conn, new, old, Answer::KeptBoth)?);
            assert!(kept_both(conn, &[new])?.contains(&(new, old)));
            assert_eq!(standing(conn, old).0, "active");
            assert!(!answer(conn, new, 9999, Answer::Replaced)?);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_forgotten_note_takes_its_question_with_it() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|conn| {
            let old = add(conn, "Delivery is Thursday", false, "m-1");
            let new = add(conn, "Delivery is Friday", false, "m-2");
            ask(conn, new, old)?;
            conn.execute("DELETE FROM memories WHERE id = ?1", [old])?;
            let left: i64 =
                conn.query_row("SELECT COUNT(*) FROM memory_changes", [], |r| r.get(0))?;
            assert_eq!(left, 0);
            Ok(())
        })
        .unwrap();
    }
}
