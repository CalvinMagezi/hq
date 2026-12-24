//! The scope-drift escalation of a native `hq-edge` session: raised by the machine when the
//! edits it is about to push leave the declared scope, read and decided by HQ's driving turn
//! through `harness_session_pending` and `harness_session_answer`. It is never an `owner_ask`
//! card: the owner is not interrupted for a decision HQ can make from the goal.

use super::scope::{self, DiffStats};
use crate::harness_session::answer::Choice;
use anyhow::{Result, bail};
use hq_core::text::counted;
use hq_db::Database;
use hq_db::edge_sessions::{self, EdgeRow};
use hq_db::harness_sessions_registry as registry;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub const PENDING: &str = "pending";
pub const APPROVED: &str = "approved";
pub const DECLINED: &str = "declined";
/// Nobody answered and nobody will: the session ended or has no driving turn.
pub const CLOSED: &str = "closed";

/// Option numbers HQ answers with.
const OPTION_APPROVE: u32 = 1;
const OPTION_DECLINE: u32 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drift {
    /// Counts up from 1 across the session, so an answer always names the round it read.
    pub seq: u64,
    /// The changed files outside the scope that nobody approved.
    pub files: Vec<String>,
    /// The compact diff of everything about to be pushed.
    pub stats: Value,
    pub status: String,
    /// What HQ said when it declined.
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub decided_by: Option<String>,
}

pub fn load(row: &EdgeRow) -> Option<Drift> {
    serde_json::from_str(row.scope_drift.as_deref()?).ok()
}

/// Raises the escalation for `files`, or returns the one already pending for the same files (a
/// session picked up again after a restart does not ask twice).
pub fn raise(
    db: &Database,
    row: &EdgeRow,
    files: Vec<String>,
    stats: &DiffStats,
) -> Result<(Drift, bool)> {
    if let Some(existing) = load(row)
        && existing.status == PENDING
        && existing.files == files
    {
        return Ok((existing, false));
    }
    let seq = load(row).map_or(1, |d| d.seq + 1);
    let drift = Drift {
        seq,
        files,
        stats: stats.compact(&[]),
        status: PENDING.into(),
        note: None,
        decided_by: None,
    };
    let (id, text) = (row.session_id.clone(), serde_json::to_string(&drift)?);
    db.with_conn(move |c| edge_sessions::set_scope_drift(c, &id, &text))?;
    Ok((drift, true))
}

/// Whether the session can still act on an answer.
fn live(db: &Database, row: &EdgeRow) -> Result<bool> {
    let id = row.session_id.clone();
    let session = db.with_conn(move |c| registry::get(c, &id))?;
    Ok(!row.stop_requested && session.is_some_and(|s| s.status == registry::STATUS_RUNNING))
}

/// Ends a pending escalation unanswered, with `why`. False when there was none, or an answer won.
pub fn close(db: &Database, session_id: &str, why: &str) -> Result<bool> {
    let id = session_id.to_string();
    let Some(mut drift) = db
        .with_conn(move |c| edge_sessions::get(c, &id))?
        .and_then(|row| load(&row))
        .filter(|d| d.status == PENDING)
    else {
        return Ok(false);
    };
    drift.status = CLOSED.into();
    drift.note = Some(why.to_string());
    let (id, text) = (session_id.to_string(), serde_json::to_string(&drift)?);
    let detail = json!({ "seq": drift.seq, "why": why }).to_string();
    db.with_conn(move |c| {
        let won = edge_sessions::decide_scope_drift(c, &id, &text, None)?;
        if won {
            registry::record_event(c, &id, "scope_drift_closed", "hq-edge", Some(&detail))?;
        }
        Ok(won)
    })
}

/// The pending escalation of `session_id` as `harness_session_pending` shows it, or `None` when
/// the session has none.
pub fn pending(db: &Arc<Database>, session_id: &str) -> Result<Option<Value>> {
    let id = session_id.to_string();
    let Some(row) = db.with_conn(move |c| edge_sessions::get(c, &id))? else {
        return Ok(None);
    };
    let Some(drift) = load(&row).filter(|d| d.status == PENDING) else {
        return Ok(None);
    };
    if !live(db, &row)? {
        return Ok(None);
    }
    let declared = scope::Scope::from_json(&row.scope);
    Ok(Some(json!({
        "session_id": session_id,
        "seq": drift.seq,
        "kind": "scope_drift",
        "question": format!(
            "Session {session_id} stopped before publishing: {} changed outside its declared scope. Publish them anyway?",
            counted(drift.files.len(), "file")
        ),
        "scope": declared.paths(),
        "out_of_scope": drift.files,
        "diff": drift.stats,
        "options": [
            { "id": OPTION_APPROVE, "label": "Approve: publish, noting the out-of-scope files on the pull request", "remember": false },
            { "id": OPTION_DECLINE, "label": "Decline: do not push, send the coder back to keep the change inside the scope", "remember": false },
        ],
        "decline_message": "With decline: steering for the coder (what to revert or keep). It is sent as its next instruction.",
        "loses": false,
    })))
}

/// HQ's answer to the pending escalation `seq`. Approving lets the machine publish with the files
/// noted; declining returns the coder to its editing phase with `note` as steering. Only one
/// answer wins.
pub fn decide(
    db: &Arc<Database>,
    session_id: &str,
    seq: u64,
    choice: &Choice,
    by: &str,
) -> Result<Value> {
    let id = session_id.to_string();
    let row = db
        .with_conn(move |c| edge_sessions::get(c, &id))?
        .ok_or_else(|| anyhow::anyhow!("no edge session '{session_id}'"))?;
    let Some(mut drift) = load(&row).filter(|d| d.status == PENDING) else {
        bail!("session {session_id} is not waiting on a scope decision");
    };
    if drift.seq != seq {
        bail!(
            "session {session_id} is at a different decision now (number {}); read it again with harness_session_pending",
            drift.seq
        );
    }
    if !live(db, &row)? {
        bail!("session {session_id} has ended or is stopping; nothing will be published");
    }
    let (approve, note) = match choice {
        Choice::Option(OPTION_APPROVE) => (true, None),
        Choice::Option(OPTION_DECLINE) => (false, None),
        Choice::Option(n) => bail!("there is no option {n}: pick 1 (approve) or 2 (decline)"),
        Choice::Decline(message) => (false, message.clone().filter(|m| !m.trim().is_empty())),
    };
    drift.status = if approve { APPROVED } else { DECLINED }.into();
    drift.note = note.map(|n| n.chars().take(1_000).collect());
    drift.decided_by = Some(by.to_string());
    let approved = approve.then(|| {
        let merged =
            scope::merge_paths(&scope::parse_list(&row.approved_out_of_scope), &drift.files);
        serde_json::to_string(&merged).unwrap_or_else(|_| "[]".into())
    });
    let (id, text, by) = (
        session_id.to_string(),
        serde_json::to_string(&drift)?,
        by.to_string(),
    );
    let detail =
        json!({ "seq": seq, "status": drift.status, "files": drift.files, "by": by }).to_string();
    let won = db.with_conn(move |c| {
        let won = edge_sessions::decide_scope_drift(c, &id, &text, approved.as_deref())?;
        if won {
            registry::record_event(c, &id, "scope_drift_decided", &by, Some(&detail))?;
        }
        Ok(won)
    })?;
    if !won {
        bail!("session {session_id}'s scope decision was already made");
    }
    Ok(json!({
        "session_id": session_id,
        "seq": seq,
        "answered": drift.status,
        "registered": true,
        "note": if approve {
            "the session publishes now and lists these files on its pull request"
        } else {
            "the session returns to editing with your note and publishes nothing until the change is back inside its scope"
        },
    }))
}
