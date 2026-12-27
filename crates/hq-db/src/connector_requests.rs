//! What a connector may learn about its own requests for the owner's yes: the cards filed under
//! its grant and nothing else, how each was answered, and how the approved call ended.
//!
//! Nothing here answers a card or spends an approval. The one write an agent can reach through it
//! is taking back a card that still waits ([`withdraw`]), which is never a yes or a no.

use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, params};

use crate::Database;
use crate::card_withdraw;
use crate::value_items::ENGAGEMENT_USED;

/// Longest note from the owner kept, in characters.
pub const MAX_NOTE_CHARS: usize = 500;
/// Longest account of a failed call kept, in characters.
pub const MAX_DETAIL_CHARS: usize = 300;
/// How far back a list of requests goes.
const LIST_DAYS: i64 = 7;

/// The start of every approval key of one grant. The guard builds its keys from this.
pub fn key_prefix(grant_id: &str) -> String {
    format!("connector:{grant_id}:")
}

/// Where one request stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Waiting,
    /// Approved and not yet run: the same call, sent again, runs it.
    Approved,
    /// Approved, and the approval ran out before the call was sent again.
    ApprovalLapsed,
    /// The approval was spent and HQ holds no record of how the call ended.
    Started,
    Done,
    Failed,
    /// The approval was spent and the call was then refused, so nothing ran.
    Refused,
    Declined,
    /// Nobody answered in time.
    Lapsed,
    /// Taken back before an answer.
    Withdrawn,
    /// Set aside to make room for a newer request.
    Replaced,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Approved => "approved_not_run",
            Self::ApprovalLapsed => "approval_lapsed",
            Self::Started => "started",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Refused => "not_run",
            Self::Declined => "declined",
            Self::Lapsed => "lapsed",
            Self::Withdrawn => "withdrawn",
            Self::Replaced => "replaced",
        }
    }
}

/// How an approved call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    Ok,
    Error,
    Refused,
}

impl Run {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Error => "error",
            Self::Refused => "refused",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub tool: String,
    /// The card's title and text, as the owner sees them.
    pub title: String,
    pub body: String,
    pub state: State,
    pub asked_at: Option<DateTime<Utc>>,
    pub lapses_at: Option<DateTime<Utc>>,
    pub answered_at: Option<DateTime<Utc>>,
    /// What the owner wrote with a no.
    pub owner_note: Option<String>,
    /// What a failed or refused call said.
    pub detail: Option<String>,
}

const COLUMNS: &str = "id, dedup_key, title, body, state, engagement, created_at, expires_at, \
                       engaged_at, answer_note, run_outcome, run_detail, expired_reason";

fn time(raw: Option<String>) -> Option<DateTime<Utc>> {
    raw.and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
        .map(|t| t.with_timezone(&Utc))
}

fn read(r: &Row<'_>, prefix: &str, now: DateTime<Utc>) -> rusqlite::Result<Request> {
    let key: String = r.get(1)?;
    let tool = key
        .get(prefix.len()..)
        .and_then(|rest| rest.split(':').next())
        .unwrap_or_default()
        .to_string();
    let state: String = r.get(4)?;
    let engagement: Option<String> = r.get(5)?;
    let lapses_at = time(r.get(7)?);
    let run: Option<String> = r.get(10)?;
    let expired_reason: Option<String> = r.get(12)?;
    let late = lapses_at.is_some_and(|at| at <= now);
    let spent = engagement.as_deref() == Some(ENGAGEMENT_USED);
    let state = match state.as_str() {
        "engaged" if spent => match run.as_deref() {
            Some("ok") => State::Done,
            Some("error") => State::Failed,
            Some("refused") => State::Refused,
            _ => State::Started,
        },
        "engaged" if late => State::ApprovalLapsed,
        "engaged" => State::Approved,
        "dismissed" => State::Declined,
        "expired" if engagement.as_deref() == Some("revoked") => State::Declined,
        "expired"
            if expired_reason
                .as_deref()
                .is_some_and(card_withdraw::is_withdrawn_reason) =>
        {
            State::Withdrawn
        }
        "expired" if late => State::Lapsed,
        "expired" => State::Replaced,
        _ if late => State::Lapsed,
        _ => State::Waiting,
    };
    Ok(Request {
        id: r.get(0)?,
        tool,
        title: r.get(2)?,
        body: r.get(3)?,
        state,
        asked_at: time(r.get(6)?),
        lapses_at,
        answered_at: time(r.get(8)?),
        owner_note: if state == State::Declined {
            r.get(9)?
        } else {
            None
        },
        detail: r.get(11)?,
    })
}

/// A grant's requests of the last week, newest first, at most `limit`.
pub fn list(db: &Database, grant_id: &str, limit: usize) -> Result<Vec<Request>> {
    let prefix = key_prefix(grant_id);
    let now = Utc::now();
    let since = (now - chrono::Duration::days(LIST_DAYS)).to_rfc3339();
    let sql = format!(
        "SELECT {COLUMNS} FROM value_items
         WHERE substr(dedup_key, 1, length(?1)) = ?1 AND created_at >= ?2
         ORDER BY created_at DESC, rowid DESC LIMIT ?3"
    );
    db.with_conn(|c| {
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt
            .query_map(params![prefix, since, limit as i64], |r| {
                read(r, &prefix, now)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// One request of this grant. Another grant's id finds nothing, like one that never was.
pub fn get(db: &Database, grant_id: &str, id: &str) -> Result<Option<Request>> {
    let prefix = key_prefix(grant_id);
    let sql = format!(
        "SELECT {COLUMNS} FROM value_items WHERE id = ?2 AND substr(dedup_key, 1, length(?1)) = ?1"
    );
    db.with_conn(|c| {
        Ok(
            c.query_row(&sql, params![prefix, id], |r| read(r, &prefix, Utc::now()))
                .optional()?,
        )
    })
}

/// The newest request with one approval key, for the answer to the call that raised it.
pub fn latest_by_key(db: &Database, grant_id: &str, key: &str) -> Result<Option<Request>> {
    let prefix = key_prefix(grant_id);
    let sql = format!(
        "SELECT {COLUMNS} FROM value_items WHERE dedup_key = ?1
         ORDER BY created_at DESC, rowid DESC LIMIT 1"
    );
    db.with_conn(|c| {
        Ok(
            c.query_row(&sql, params![key], |r| read(r, &prefix, Utc::now()))
                .optional()?,
        )
    })
}

/// Takes back a request of this grant that still waits. `None` when no such one waits, which
/// covers one the owner already answered: an answer stands. The dedup key comes back.
pub fn withdraw(db: &Database, grant_id: &str, id: &str, why: &str) -> Result<Option<String>> {
    let taken = card_withdraw::withdraw(db, &[key_prefix(grant_id)], id, why)?;
    Ok(taken.map(|card| card.dedup_key))
}

/// How many of this grant's cards were taken back since `since`. They count toward its cap, so
/// filing and withdrawing in a loop cannot buzz the owner without end.
pub fn withdrawn_since(db: &Database, grant_id: &str, since: DateTime<Utc>) -> Result<i64> {
    let prefix = key_prefix(grant_id);
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT expired_reason, expired_at FROM value_items
             WHERE substr(dedup_key, 1, length(?1)) = ?1 AND state = 'expired'
               AND expired_reason IS NOT NULL",
        )?;
        let mut rows = stmt.query(params![prefix])?;
        let mut n = 0;
        while let Some(r) = rows.next()? {
            let reason: String = r.get(0)?;
            let at = time(r.get(1)?);
            if card_withdraw::is_withdrawn_reason(&reason) && at.is_some_and(|at| at >= since) {
                n += 1;
            }
        }
        Ok(n)
    })
}

fn cut(text: &str, max: usize) -> String {
    card_withdraw::plain_line(text, max)
}

/// Keeps what the owner writes with a no, on a card that waits or already reads declined. It is
/// read back only while the card reads declined. True when kept.
pub fn set_owner_note(db: &Database, item_id: &str, note: &str) -> Result<bool> {
    let note = cut(note, MAX_NOTE_CHARS);
    if note.is_empty() {
        return Ok(false);
    }
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE value_items SET answer_note = ?2
             WHERE id = ?1 AND state IN ('pending','routed','delivered','dismissed')",
            params![item_id, note],
        )? > 0)
    })
}

/// The call behind a card: what it was bound to, kept beside the card's words so it can be drawn
/// from the facts, and run by the request's id without being typed again.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HeldCall {
    /// The connection's label.
    pub from: String,
    pub tool: String,
    pub args: serde_json::Value,
    /// The stored text the call works on, when it works on one.
    pub stored: Option<String>,
    /// Why the connection said it was asking. Its words, not HQ's.
    pub why: Option<String>,
}

/// Keeps the call behind a new card.
pub fn hold_call(db: &Database, item_id: &str, call: &HeldCall) -> Result<()> {
    let json = serde_json::to_string(call)?;
    db.with_conn(|c| {
        c.execute(
            "UPDATE value_items SET held_call = ?2 WHERE id = ?1",
            params![item_id, json],
        )?;
        Ok(())
    })
}

/// The call behind a request of this grant.
pub fn held_call(db: &Database, grant_id: &str, id: &str) -> Result<Option<HeldCall>> {
    let prefix = key_prefix(grant_id);
    let json: Option<String> = db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT held_call FROM value_items
             WHERE id = ?2 AND substr(dedup_key, 1, length(?1)) = ?1",
            params![prefix, id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
    })?;
    Ok(match json {
        Some(json) => Some(serde_json::from_str(&json)?),
        None => None,
    })
}

/// Records how the call one approval let through ended, on the newest spent card of `key`.
pub fn record_run(db: &Database, key: &str, run: Run, detail: Option<&str>) -> Result<()> {
    let detail = detail.map(|d| cut(d, MAX_DETAIL_CHARS));
    db.with_conn(|c| {
        c.execute(
            "UPDATE value_items SET run_outcome = ?2, run_detail = ?3
             WHERE id = (SELECT id FROM value_items WHERE dedup_key = ?1
                         ORDER BY created_at DESC, rowid DESC LIMIT 1)
               AND engagement = ?4 AND run_outcome IS NULL",
            params![key, run.as_str(), detail, ENGAGEMENT_USED],
        )?;
        Ok(())
    })
}

#[cfg(test)]
#[path = "connector_requests_tests.rs"]
mod tests;
