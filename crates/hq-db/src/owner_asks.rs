//! The questions HQ put to the owner with `ask_owner` (`sql/230_owner_asks.sql`).
//!
//! The card is a value item; this table keeps what a card cannot (the questions as asked, the
//! owner's structured answer, a snooze). Whether an ask stands, was answered, declined or lapsed is
//! read from the value item by [`state`], so a dismissal from any path counts as a decline and a
//! lapsed card is never reported as waiting.

use crate::rows::RowsExt;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use crate::Database;
use crate::value_items::{self, ENGAGEMENT_USED};
use hq_core::types::ValueState;

/// Rows older than this are dropped by [`purge_old`]; their cards expired long ago.
pub const KEEP_SECS: i64 = 30 * 24 * 3600;

#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub id: String,
    pub scope: String,
    pub dedup_key: String,
    pub item_id: Option<String>,
    pub title: String,
    pub context: String,
    pub urgency: String,
    pub risk: String,
    pub task_id: Option<String>,
    pub initiative_id: Option<String>,
    pub confidence: Option<f64>,
    pub questions_json: String,
    pub default_after_json: Option<String>,
    pub answers_json: Option<String>,
    pub snoozed_until: Option<i64>,
    pub created_at: i64,
    pub answered_at: Option<i64>,
    pub expires_at: i64,
}

const COLS: &str = "id, scope, dedup_key, item_id, title, context, urgency, risk, task_id, \
     initiative_id, confidence, questions_json, default_after_json, answers_json, snoozed_until, \
     created_at, answered_at, expires_at";

/// [`COLS`] qualified for the join in [`view_by_item`].
const COLS_A: &str = "a.id, a.scope, a.dedup_key, a.item_id, a.title, a.context, a.urgency, \
     a.risk, a.task_id, a.initiative_id, a.confidence, a.questions_json, a.default_after_json, \
     a.answers_json, a.snoozed_until, a.created_at, a.answered_at, a.expires_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Ask> {
    Ok(Ask {
        id: r.get(0)?,
        scope: r.get(1)?,
        dedup_key: r.get(2)?,
        item_id: r.get(3)?,
        title: r.get(4)?,
        context: r.get(5)?,
        urgency: r.get(6)?,
        risk: r.get(7)?,
        task_id: r.get(8)?,
        initiative_id: r.get(9)?,
        confidence: r.get(10)?,
        questions_json: r.get(11)?,
        default_after_json: r.get(12)?,
        answers_json: r.get(13)?,
        snoozed_until: r.get(14)?,
        created_at: r.get(15)?,
        answered_at: r.get(16)?,
        expires_at: r.get(17)?,
    })
}

/// Where an ask stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskState {
    Waiting,
    /// The owner chose; the answers are in the row.
    Answered,
    /// The owner dismissed it, or cleared it, without answering.
    Declined,
    /// The card lapsed with no answer: the owner may simply not have seen it.
    Expired,
}

pub fn insert(db: &Database, ask: &Ask) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            &format!(
                "INSERT INTO owner_asks ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, \
                 ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)"
            ),
            params![
                ask.id,
                ask.scope,
                ask.dedup_key,
                ask.item_id,
                ask.title,
                ask.context,
                ask.urgency,
                ask.risk,
                ask.task_id,
                ask.initiative_id,
                ask.confidence,
                ask.questions_json,
                ask.default_after_json,
                ask.answers_json,
                ask.snoozed_until,
                ask.created_at,
                ask.answered_at,
                ask.expires_at,
            ],
        )?;
        Ok(())
    })
}

pub fn get(db: &Database, id: &str) -> Result<Option<Ask>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM owner_asks WHERE id = ?1"),
            [id],
            row,
        )
        .optional()?)
    })
}

/// The ask behind a card's value item id, for the Inbox list.
pub fn get_by_item(db: &Database, item_id: &str) -> Result<Option<Ask>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM owner_asks WHERE item_id = ?1"),
            [item_id],
            row,
        )
        .optional()?)
    })
}

pub fn get_by_key(db: &Database, dedup_key: &str) -> Result<Option<Ask>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM owner_asks WHERE dedup_key = ?1"),
            [dedup_key],
            row,
        )
        .optional()?)
    })
}

/// Stores the owner's answers, once. False when the ask already has answers (or does not exist).
pub fn record_answers(db: &Database, id: &str, answers_json: &str, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE owner_asks SET answers_json = ?2, answered_at = ?3, snoozed_until = NULL
             WHERE id = ?1 AND answers_json IS NULL",
            params![id, answers_json, now],
        )? > 0)
    })
}

/// Takes stored answers back, when the card could not be signed after they were written.
pub fn clear_answers(db: &Database, id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE owner_asks SET answers_json = NULL, answered_at = NULL WHERE id = ?1",
            [id],
        )?;
        Ok(())
    })
}

/// Snoozes an ask that has no answer yet. False when it has one, or does not exist.
pub fn snooze(db: &Database, id: &str, until: i64) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE owner_asks SET snoozed_until = ?2 WHERE id = ?1 AND answers_json IS NULL",
            params![id, until],
        )? > 0)
    })
}

/// Reads where `ask` stands from its card. Nothing is spent: asking again gives the same answer.
///
/// The card is usually filed under the ask's own key. A helper's card is filed under the block it
/// is about, so that it leaves when the helper moves on, and is found by the item the ask names.
pub fn state(db: &Database, ask: &Ask, now: i64) -> Result<AskState> {
    let mut latest = value_items::latest_engagement_by_dedup(db, &ask.dedup_key)?;
    if latest.is_none()
        && let Some(item) = ask.item_id.as_deref()
    {
        latest = value_items::engagement_by_id(db, item)?;
    }
    let Some(latest) = latest else {
        return Ok(AskState::Expired);
    };
    Ok(state_of(
        ask,
        latest.state,
        latest.engagement.as_deref(),
        latest.expires_at.map(|at| at.timestamp()),
        now,
    ))
}

/// [`state`] from the card's own columns, for a reader that already has the row.
pub fn state_of(
    ask: &Ask,
    item_state: ValueState,
    engagement: Option<&str>,
    item_expires: Option<i64>,
    now: i64,
) -> AskState {
    let lapsed = ask.expires_at <= now || item_expires.is_some_and(|at| at <= now);
    match item_state {
        ValueState::Engaged
            if engagement == Some("approved") || engagement == Some(ENGAGEMENT_USED) =>
        {
            if ask.answers_json.is_some() {
                AskState::Answered
            } else {
                AskState::Declined
            }
        }
        ValueState::Engaged | ValueState::Dismissed => AskState::Declined,
        ValueState::Expired => AskState::Expired,
        _ if lapsed => AskState::Expired,
        _ => AskState::Waiting,
    }
}

/// The ask behind a card, and whether its call is parked, for the Inbox list's own connection.
pub fn view_by_item(c: &rusqlite::Connection, item_id: &str) -> Result<Option<(Ask, bool)>> {
    Ok(c.query_row(
        &format!(
            "SELECT {COLS_A}, EXISTS(SELECT 1 FROM parked_calls p WHERE p.dedup_key = a.dedup_key \
             AND p.status IN ('parked','resuming')) FROM owner_asks a WHERE a.item_id = ?1"
        ),
        [item_id],
        |r| Ok((row(r)?, r.get::<_, i64>(18)? != 0)),
    )
    .optional()?)
}

/// An ask that still waits and is not snoozed, for the pulse's ladder and its defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct WaitingAsk {
    pub ask: Ask,
    pub item_id: String,
}

/// The asks whose card is open (not answered, dismissed or lapsed) and not snoozed, oldest first.
/// One indexed read; no chat text beyond what the pulse needs to answer a default.
pub fn waiting(c: &rusqlite::Connection, now: i64) -> Result<Vec<WaitingAsk>> {
    let mut stmt = c.prepare(&format!(
        "SELECT {COLS_A}, v.id FROM owner_asks a JOIN value_items v ON v.id = a.item_id
         WHERE a.answers_json IS NULL AND a.expires_at > ?1
           AND (a.snoozed_until IS NULL OR a.snoozed_until <= ?1)
           AND v.state IN ('pending', 'routed', 'delivered')
           AND (v.expires_at IS NULL OR v.expires_at > datetime(?1, 'unixepoch'))
         ORDER BY a.created_at"
    ))?;
    let rows = stmt
        .query_map([now], |r| {
            Ok(WaitingAsk {
                ask: row(r)?,
                item_id: r.get(18)?,
            })
        })?
        .readable()?;
    Ok(rows)
}

/// An unanswered ask under `key_prefix` whose card the owner dismissed no later than `before`,
/// so that an Undo of the dismissal has had its time.
pub fn dismissed(db: &Database, key_prefix: &str, before: i64) -> Result<Option<Ask>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {COLS_A} FROM owner_asks a JOIN value_items v ON v.id = a.item_id
                 WHERE substr(a.dedup_key, 1, length(?1)) = ?1 AND a.answers_json IS NULL
                   AND (v.state = 'dismissed'
                        OR (v.state = 'engaged' AND v.engagement = 'dismissed'))
                   AND julianday(v.engaged_at) <= julianday(?2, 'unixepoch')"
            ),
            params![key_prefix, before],
            row,
        )
        .optional()?)
    })
}

/// Removes an ask whose card was withdrawn before anyone saw it.
pub fn remove(db: &Database, id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute("DELETE FROM owner_asks WHERE id = ?1", [id])?;
        Ok(())
    })
}

/// Drops rows whose cards expired long ago. Returns how many.
pub fn purge_old(db: &Database, now: i64) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "DELETE FROM owner_asks WHERE created_at < ?1",
            [now - KEEP_SECS],
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::types::{ValueItem, ValueKind};

    fn put(db: &Database, key: &str) -> Ask {
        let item = ValueItem::new("owner-ask", ValueKind::ActionNeeded, "t", "b")
            .with_dedup_key(key.to_string())
            .owner_only(true);
        value_items::insert(db, &item).unwrap();
        let now = chrono::Utc::now().timestamp();
        let ask = Ask {
            id: "a".repeat(32),
            scope: "web:t1".into(),
            dedup_key: key.into(),
            item_id: Some(item.id.clone()),
            title: "t".into(),
            context: String::new(),
            urgency: "today".into(),
            risk: "R1".into(),
            task_id: None,
            initiative_id: None,
            confidence: None,
            questions_json: "[]".into(),
            default_after_json: None,
            answers_json: None,
            snoozed_until: None,
            created_at: now,
            answered_at: None,
            expires_at: now + 3600,
        };
        insert(db, &ask).unwrap();
        ask
    }

    #[test]
    fn an_ask_waits_then_reads_the_answer_once_given() {
        let db = Database::open_memory().unwrap();
        let ask = put(&db, "owner-approval:web:t1:ask_owner:x");
        let now = chrono::Utc::now().timestamp();
        assert_eq!(state(&db, &ask, now).unwrap(), AskState::Waiting);
        assert!(record_answers(&db, &ask.id, "{}", now).unwrap());
        assert!(!record_answers(&db, &ask.id, "{}", now).unwrap(), "once");
        value_items::answer_by_id(&db, ask.item_id.as_deref().unwrap(), "approved").unwrap();
        let ask = get(&db, &ask.id).unwrap().unwrap();
        assert_eq!(state(&db, &ask, now).unwrap(), AskState::Answered);
        assert!(!snooze(&db, &ask.id, now + 60).unwrap(), "answered");
    }

    #[test]
    fn a_dismissal_is_a_decline_and_a_lapse_is_not() {
        let db = Database::open_memory().unwrap();
        let ask = put(&db, "owner-approval:web:t1:ask_owner:y");
        let now = chrono::Utc::now().timestamp();
        assert_eq!(state(&db, &ask, now + 7200).unwrap(), AskState::Expired);
        value_items::answer_by_id(&db, ask.item_id.as_deref().unwrap(), "dismissed").unwrap();
        assert_eq!(state(&db, &ask, now).unwrap(), AskState::Declined);
    }

    #[test]
    fn an_approval_with_no_answers_is_not_an_answer() {
        let db = Database::open_memory().unwrap();
        let ask = put(&db, "owner-approval:web:t1:ask_owner:z");
        value_items::answer_by_id(&db, ask.item_id.as_deref().unwrap(), "approved").unwrap();
        let now = chrono::Utc::now().timestamp();
        assert_eq!(state(&db, &ask, now).unwrap(), AskState::Declined);
    }

    #[test]
    fn snoozing_and_purging() {
        let db = Database::open_memory().unwrap();
        let ask = put(&db, "owner-approval:web:t1:ask_owner:s");
        assert!(snooze(&db, &ask.id, 99).unwrap());
        assert_eq!(get(&db, &ask.id).unwrap().unwrap().snoozed_until, Some(99));
        assert_eq!(purge_old(&db, ask.created_at).unwrap(), 0);
        assert_eq!(purge_old(&db, ask.created_at + KEEP_SECS + 5).unwrap(), 1);
        assert!(get_by_item(&db, "nope").unwrap().is_none());
    }
}
