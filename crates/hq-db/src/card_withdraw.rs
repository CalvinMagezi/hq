//! HQ takes back a card it put in front of the owner and no longer needs: it found the answer to
//! its own question, or the call that asked for a yes went through some other way.
//!
//! Taking a card back is not an answer. The item goes to `expired`, which is never a decline (the
//! same call may ask again) and spends no approval, so nothing here can let a call run. Activity
//! shows it under "No longer waiting" with the reason, and Restore brings it back.
//!
//! Only cards whose key starts with one of the caller's own approval prefixes are touched, so a
//! chat can never close a sign-in, a helper's request or another chat's card.

use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, params};

use crate::Database;
use crate::approval_decisions::{Verdict, record_for_item_on};
use crate::inbox_tidy::HQ_REASON_PREFIX;

/// The rule name inside `expired_reason`: `hq_cleared:withdrawn: <why>`.
const RULE: &str = "withdrawn";
/// Longest reason kept, in characters.
pub const MAX_WHY_CHARS: usize = 160;

/// One card still waiting on the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenCard {
    /// The value item's id.
    pub id: String,
    /// `<prefix><tool>:<digest or ask id>`.
    pub dedup_key: String,
    pub title: String,
    /// The tool that asked, read from the key.
    pub tool: String,
}

fn like_prefix(prefix: &str) -> String {
    let escaped = prefix
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("{escaped}%")
}

fn open_on(c: &Connection, prefix: &str, now: DateTime<Utc>) -> Result<Vec<OpenCard>> {
    let mut stmt = c.prepare(
        "SELECT id, dedup_key, title FROM value_items
         WHERE dedup_key LIKE ?1 ESCAPE '\\' AND state IN ('pending','routed','delivered')
           AND (expires_at IS NULL OR julianday(expires_at) > julianday(?2))
         ORDER BY created_at, rowid",
    )?;
    let rows = stmt
        .query_map(params![like_prefix(prefix), now.to_rfc3339()], |r| {
            let dedup_key: String = r.get(1)?;
            let tool = dedup_key
                .get(prefix.len()..)
                .and_then(|rest| rest.split(':').next())
                .unwrap_or_default()
                .to_string();
            Ok(OpenCard {
                id: r.get(0)?,
                title: r.get(2)?,
                dedup_key,
                tool,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The cards still waiting under any of `prefixes`, oldest first within each.
pub fn open(db: &Database, prefixes: &[String]) -> Result<Vec<OpenCard>> {
    let now = Utc::now();
    db.with_conn(|c| {
        let mut all = Vec::new();
        for prefix in prefixes {
            all.extend(open_on(c, prefix, now)?);
        }
        Ok(all)
    })
}

/// One plain line: what Activity shows the owner.
pub fn plain_line(text: &str, max_chars: usize) -> String {
    let one: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let one = one.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > max_chars {
        let cut: String = one.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{cut}…")
    } else {
        one
    }
}

/// Closes one waiting card and the parked call behind it, so no turn starts for it. False when it
/// was not waiting any more: an answer the owner gave first stands.
fn close_on(c: &Connection, card: &OpenCard, why: &str, now: DateTime<Utc>) -> Result<bool> {
    let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
    let reason = format!(
        "{HQ_REASON_PREFIX}:{RULE}: {}",
        plain_line(why, MAX_WHY_CHARS)
    );
    let closed = tx.execute(
        "UPDATE value_items SET state = 'expired', expired_reason = ?2, expired_at = ?3
         WHERE id = ?1 AND state IN ('pending','routed','delivered')",
        params![card.id, reason, now.to_rfc3339()],
    )? > 0;
    if closed {
        tx.execute(
            "UPDATE parked_calls SET status = 'retired', settled_at = ?2
             WHERE dedup_key = ?1 AND status IN ('parked','reserved')",
            params![card.dedup_key, now.timestamp()],
        )?;
        let _ = record_for_item_on(&tx, &card.id, Verdict::Expired, RULE, &now);
    }
    tx.commit()?;
    Ok(closed)
}

/// Closes the waiting card `id`, when it is one of the caller's (`prefixes`). `None` when no such
/// card waits.
pub fn withdraw(
    db: &Database,
    prefixes: &[String],
    id: &str,
    why: &str,
) -> Result<Option<OpenCard>> {
    let Some(card) = open(db, prefixes)?.into_iter().find(|c| c.id == id) else {
        return Ok(None);
    };
    let closed = db.with_conn(|c| close_on(c, &card, why, Utc::now()))?;
    Ok(closed.then_some(card))
}

/// Closes every waiting card with exactly this key. Returns how many.
pub fn withdraw_key(db: &Database, dedup_key: &str, why: &str) -> Result<usize> {
    let now = Utc::now();
    db.with_conn(|c| {
        let mut closed = 0;
        // A whole key as a prefix: keys end in a digest, so nothing longer can match by chance,
        // and the equality below says so anyway.
        for card in open_on(c, dedup_key, now)? {
            if card.dedup_key == dedup_key && close_on(c, &card, why, now)? {
                closed += 1;
            }
        }
        Ok(closed)
    })
}

/// Whether an `expired_reason` says the card was taken back.
pub(crate) fn is_withdrawn_reason(reason: &str) -> bool {
    reason
        .strip_prefix(HQ_REASON_PREFIX)
        .and_then(|rest| rest.strip_prefix(':'))
        .is_some_and(|rest| rest.starts_with(RULE))
}

/// Whether HQ itself took this card back.
pub fn was_withdrawn(db: &Database, item_id: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM value_items
             WHERE id = ?1 AND state = 'expired' AND expired_reason LIKE ?2)",
            params![item_id, format!("{HQ_REASON_PREFIX}:{RULE}:%")],
            |r| r.get(0),
        )?)
    })
}

#[cfg(test)]
#[path = "card_withdraw/tests.rs"]
mod tests;
