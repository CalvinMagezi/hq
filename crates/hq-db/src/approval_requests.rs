//! The life of a request for the owner's permission, in one place: which producers ask for one,
//! filing it once, letting it lapse, and taking it back.
//!
//! A permission request is an Inbox item whose signed yes lets something run. It is either a call
//! the governance layer held (`owner_approvals` has its row) or an item from one of [`SOURCES`].
//! Every other item (a reminder, a question, a finished note) may be answered at any time and
//! needs no signature. The rules that hold for a permission and for nothing else live here, so a
//! new producer gets them by being added to [`SOURCES`]
//! (`crates/hq-tools/tests/approval_sources_are_listed.rs` fails when one is missing).

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::types::ValueItem;
use rusqlite::{Connection, params};

use crate::Database;
use crate::owner_approvals::Why;
use crate::value_items::{self, RequestState};

/// Every `source_task` whose action-needed items ask for a permission.
pub const SOURCES: &[&str] = &[
    crate::owner_approvals::SOURCE,
    "desk-terminal",
    "full-pass",
    "lockbox",
    "machine-read",
    "mcp-connector",
    "sandbox-grants",
    "screen-control",
    "self-update",
    "session-command",
    "session-folders",
    "session-merge",
    "session-publish",
    "spawn-limits",
    "work-pass",
];

const WAITING: &str = "state IN ('pending','routed','delivered')";

/// `owner_approvals` has the item, or one of [`SOURCES`] raised it: a condition on `value_items`.
/// The sources are written out so the text is constant; a test holds the two lists together.
const PERMISSION: &str = "(id IN (SELECT item_id FROM owner_approvals)
    OR (kind = 'action_needed' AND source_task IN
        ('owner-approval','desk-terminal','full-pass','lockbox','machine-read','mcp-connector','sandbox-grants','screen-control',
         'self-update','session-command','session-folders','session-merge','session-publish',
         'spawn-limits','work-pass')))";

/// The source of a question HQ asks (`ask_owner`): it lets nothing run, but it waits for the owner.
const QUESTION_SOURCE: &str = "owner-ask";

/// Whether an item of `source` waits for the owner's answer before HQ goes on: a permission or a
/// question. While the owner is away these are set aside (`hq_core::walk_away`).
pub fn waits_for_an_answer(source: &str) -> bool {
    source == QUESTION_SOURCE || SOURCES.contains(&source)
}

/// One thing HQ set aside while the owner was away.
#[derive(Debug, Clone, PartialEq)]
pub struct SetAside {
    pub id: String,
    pub title: String,
    /// The held call, for a permission the governance layer asked for.
    pub call: Option<(String, serde_json::Value)>,
}

/// What still waits for the owner of all that was raised between `from` and `to` (unix seconds),
/// oldest first. A request a helper's own chat answers is not the owner's and is left out.
pub fn set_aside(db: &Database, from: i64, to: i64) -> Result<Vec<SetAside>> {
    use crate::inbox_prefs::Topic;
    let at = |secs: i64| {
        DateTime::from_timestamp(secs, 0)
            .unwrap_or_default()
            .to_rfc3339()
    };
    let sql = format!(
        "SELECT v.id, v.title, v.source_task, v.owner_only, o.tool, o.args FROM value_items v
         LEFT JOIN owner_approvals o ON o.item_id = v.id
         WHERE v.{WAITING} AND v.kind = 'action_needed' AND v.created_at >= ?1 AND v.created_at < ?2
           AND (v.expires_at IS NULL OR v.expires_at > ?3)
         ORDER BY v.created_at, v.id"
    );
    db.with_conn(|c| {
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt.query_map(params![at(from), at(to), Utc::now().to_rfc3339()], |r| {
            let (tool, args): (Option<String>, Option<String>) = (r.get(4)?, r.get(5)?);
            let args = args.and_then(|a| serde_json::from_str(&a).ok());
            let item = SetAside {
                id: r.get(0)?,
                title: r.get(1)?,
                call: tool.zip(args),
            };
            Ok((item, r.get::<_, String>(2)?, r.get::<_, bool>(3)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (item, source, owner_only) = row?;
            let theirs = owner_only || Topic::of_source(&source) != Topic::Helpers;
            if theirs && waits_for_an_answer(&source) {
                out.push(item);
            }
        }
        Ok(out)
    })
}

/// Whether a yes to `id` lets something run, so it has to be signed and has to be in time.
pub(crate) fn is_permission_on(c: &Connection, id: &str) -> Result<bool> {
    let sql = format!("SELECT EXISTS(SELECT 1 FROM value_items WHERE id = ?1 AND {PERMISSION})");
    Ok(c.query_row(&sql, params![id], |r| r.get(0))?)
}

/// What became of filing a request ([`file`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filed {
    /// A new card is in the Inbox.
    New,
    /// A request for exactly this already waits, or was answered a moment ago. No second card was
    /// made: only the newest card of a key can be spent, so a second one would turn the owner's
    /// yes to the first into nothing.
    AlreadyThere,
}

/// Files `item`, unless a live request with its dedup key is there already. The look and the
/// write are one transaction, so two calls asking for the same thing at once make one card.
pub fn file(db: &Database, item: &ValueItem) -> Result<Filed> {
    db.with_conn(|c| {
        let tx = crate::write_tx::immediate(c)?;
        let filed = file_on(&tx, item)?;
        tx.commit()?;
        Ok(filed)
    })
}

/// HQ's own wording of a whole request in one line, for the places with room for a line and not for
/// the card. Only code that words it from HQ's facts may make one.
pub struct PlainLine {
    pub text: String,
    /// Whether a yes may be given from a notice or the home screen. False for a permission that
    /// lasts and for a step that cannot be undone: those are allowed with the card open.
    pub may_allow: bool,
}

/// [`file`] for a request that also has its [`PlainLine`].
pub fn file_with_line(db: &Database, item: &ValueItem, line: &PlainLine) -> Result<Filed> {
    db.with_conn(|c| {
        let tx = crate::write_tx::immediate(c)?;
        let filed = file_on(&tx, item)?;
        if filed == Filed::New {
            tx.execute(
                "UPDATE value_items SET notice_line = ?2, notice_may_allow = ?3 WHERE id = ?1",
                params![item.id, line.text, line.may_allow],
            )?;
        }
        tx.commit()?;
        Ok(filed)
    })
}

/// The held call behind a request, as `owner_approvals` keeps it.
pub struct HeldCall<'a> {
    pub tool: &'a str,
    pub args: &'a serde_json::Value,
    pub why: Why,
    pub tainted: bool,
    pub taint_source: Option<&'a str>,
}

/// [`file`] for a call the governance layer held: the call and its card are written together, so
/// the apps never list a card without the call it quotes, nor keep a call with no card.
pub fn file_call(db: &Database, item: &ValueItem, call: &HeldCall<'_>) -> Result<Filed> {
    db.with_conn(|c| {
        let tx = crate::write_tx::immediate(c)?;
        let filed = file_on(&tx, item)?;
        if filed == Filed::New {
            crate::owner_approvals::record_on(&tx, &item.id, call)?;
        }
        tx.commit()?;
        Ok(filed)
    })
}

fn file_on(c: &Connection, item: &ValueItem) -> Result<Filed> {
    if let Some(key) = item.dedup_key.as_deref() {
        let latest = value_items::latest_engagement_on(c, key)?;
        if RequestState::from_latest(latest, Utc::now()) != RequestState::Ask {
            return Ok(Filed::AlreadyThere);
        }
    }
    value_items::insert_on(c, item)?;
    Ok(Filed::New)
}

/// Closes the permission request `id` if its time has run out while it waited. True when it did:
/// a yes to it could never be spent, so it must not be recorded as one.
pub(crate) fn lapse_if_late_on(c: &Connection, id: &str, now: &DateTime<Utc>) -> Result<bool> {
    let sql = format!(
        "UPDATE value_items SET state = 'expired', expired_reason = ?3, expired_at = ?2
         WHERE id = ?1 AND {WAITING} AND expires_at IS NOT NULL AND expires_at <= ?2 AND {PERMISSION}"
    );
    let late = c.execute(&sql, params![id, now.to_rfc3339(), lapsed_reason()])? > 0;
    if late {
        let _ = crate::approval_decisions::record_for_item_on(
            c,
            id,
            crate::approval_decisions::Verdict::Expired,
            "expired",
            now,
        );
    }
    Ok(late)
}

/// Closes every waiting permission request whose time has run out, so a card nothing can answer
/// leaves Needs you when it lapses. One the owner put back on purpose stays.
pub(crate) fn lapse_due_on(c: &Connection, now: &DateTime<Utc>) -> Result<usize> {
    let sql = format!(
        "UPDATE value_items SET state = 'expired', expired_reason = ?2, expired_at = ?1
         WHERE {WAITING} AND expires_at IS NOT NULL AND expires_at <= ?1
           AND restored_at IS NULL AND {PERMISSION}"
    );
    Ok(c.execute(&sql, params![now.to_rfc3339(), lapsed_reason()])?)
}

/// The words the inbox tidy uses for the same thing, so Done reads the same whichever came first.
fn lapsed_reason() -> String {
    crate::inbox_tidy::Rule::RequestExpired.reason(None)
}

/// Ids of the permission requests still waiting for a yes or no, oldest first. Not questions,
/// reminders or an agent's open dialog.
pub fn waiting(db: &Database) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let sql = format!(
            "SELECT id FROM value_items WHERE {WAITING} AND {PERMISSION} ORDER BY created_at"
        );
        let mut stmt = c.prepare(&sql)?;
        let ids = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids)
    })
}

/// What each permission request still waiting says it is, and when it was asked (RFC 3339),
/// oldest first. Lapsed ones are left out even before anything has closed them.
pub fn waiting_titles(db: &Database, now: &DateTime<Utc>) -> Result<Vec<(String, String)>> {
    db.with_conn(|c| {
        let sql = format!(
            "SELECT title, created_at FROM value_items WHERE {WAITING} AND {PERMISSION}
               AND (expires_at IS NULL OR expires_at > ?1) ORDER BY created_at"
        );
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt
            .query_map([now.to_rfc3339()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// The one request whose answer stands for weeks and covers every later call (a repository HQ may
/// publish to). Taken back, it reads as expired, so the next call asks again: read as a no, it
/// would refuse that repository for the rest of the month with nothing on screen to undo.
const STANDING_SOURCE: &str = "session-publish";

/// Says no to every permission request still waiting. Returns how many. "Stop everything" uses it.
pub fn decline_waiting(db: &Database) -> Result<usize> {
    let mut declined = 0;
    for id in waiting(db)? {
        let standing =
            value_items::source_and_key(db, &id)?.is_some_and(|(s, _)| s == STANDING_SOURCE);
        let done = if standing {
            value_items::retire(db, &id)?
        } else {
            value_items::answer_by_id(db, &id, "dismissed")? == value_items::Answered::Recorded
        };
        declined += usize::from(done);
    }
    Ok(declined)
}

/// Ends every permission the owner gave that nothing has spent yet, so it can no longer let a
/// call through: the request reads as declined, or as expired when it was a standing one (see
/// [`STANDING_SOURCE`]). "Stop everything" uses it.
pub fn revoke_unspent(db: &Database) -> Result<usize> {
    db.with_conn(revoke_unspent_on)
}

pub(crate) fn revoke_unspent_on(c: &Connection) -> Result<usize> {
    let sql = format!(
        "UPDATE value_items SET engagement = 'revoked',
           state = CASE WHEN source_task = ?1 THEN 'expired' ELSE 'dismissed' END
         WHERE state = 'engaged' AND engagement = 'approved' AND {PERMISSION}"
    );
    Ok(c.execute(&sql, params![STANDING_SOURCE])?)
}

#[cfg(test)]
#[path = "approval_requests_tests.rs"]
mod tests;
