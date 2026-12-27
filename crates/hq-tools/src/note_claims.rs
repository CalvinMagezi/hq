//! Notes follow the claim. A note linked to a task another run holds is not written blind: the
//! writer reads it first and says which version they are replacing, and the holder is told.
//!
//! A write counts as the holder's only through something the writer has and nobody else does: the
//! claim's token (`lease`), a launched helper's session, or the claims a chat session was handed.

use std::sync::Arc;

use anyhow::{Result, bail};
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::Value;

use crate::caller_rules::must_claim;

/// The argument a write tool takes to say which claim it is made under.
const LEASE_ARG: &str = "lease";
/// How long one writer's repeated changes make a single line on the task.
const NOTICE_EVERY_MINUTES: i64 = 60;

/// The open tasks a note is linked to that the writer does not hold.
#[derive(Default)]
pub(crate) struct Ties {
    /// Held by somebody else: task and holder.
    held: Vec<(t::Task, String)>,
    /// Held by nobody.
    free: Vec<t::Task>,
}

fn lease_ttl() -> i64 {
    let ttl = hq_core::config::HqConfig::load()
        .map(|c| c.tasks.lease_ttl())
        .unwrap_or(hq_core::config::DEFAULT_LEASE_TTL_SECS);
    i64::try_from(ttl).unwrap_or(i64::MAX)
}

/// The live claim whose token the call carries.
fn token_lease(conn: &rusqlite::Connection, args: &Value) -> Result<Option<t::WorkSession>> {
    let Some(token) = args.get(LEASE_ARG).and_then(Value::as_str) else {
        return Ok(None);
    };
    Ok(t::lease_for_token(conn, token)?.filter(|l| l.ended_at.is_none()))
}

/// The task of the claim the call carries a token for.
pub(crate) fn claimed_task(db: &Database, args: &Value) -> Option<String> {
    args.get(LEASE_ARG)?;
    db.with_conn(|c| token_lease(c, args))
        .ok()
        .flatten()
        .map(|lease| lease.task_id)
}

fn writers_own(conn: &rusqlite::Connection, args: &Value, held: &t::WorkSession) -> Result<bool> {
    if token_lease(conn, args)?.is_some_and(|l| l.id == held.id) {
        return Ok(true);
    }
    let session = crate::harness_session::caller_session(args);
    if session.is_some() && held.harness_session_id.as_deref() == session {
        return Ok(true);
    }
    Ok(args
        .get(crate::provenance::NATIVE_LEASES_ARG)
        .and_then(Value::as_array)
        .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(held.id.as_str()))))
}

fn ties(conn: &rusqlite::Connection, rel: &str, args: &Value) -> Result<Ties> {
    let mut out = Ties::default();
    let linked: Vec<t::Task> = t::tasks_linked_to(conn, t::LINK_VAULT_NOTE, rel)?
        .into_iter()
        .filter(|task| task.status != t::STATUS_COMPLETE)
        .collect();
    if linked.is_empty() {
        return Ok(out);
    }
    let ttl = lease_ttl();
    for task in linked {
        match t::live_lease(conn, &task.id, ttl)? {
            None => out.free.push(task),
            Some(held) if !writers_own(conn, args, &held)? => out.held.push((task, held.actor)),
            Some(_) => {}
        }
    }
    Ok(out)
}

/// Looks at who holds the tasks a note is linked to, before it is written. Refuses a write to a
/// held task's note that does not name the version it replaces (`if_hash`, or `named_elsewhere`
/// for a write that checks a version of its own). The owner is never asked.
pub(crate) fn before(
    db: Option<&Arc<Database>>,
    rel: &str,
    args: &Value,
    named_elsewhere: bool,
) -> Result<Ties> {
    let Some(db) = db.filter(|_| must_claim(args)) else {
        return Ok(Ties::default());
    };
    // A note whose links cannot be read is written as before: this guards other runs' work, and
    // must not stop all writing when the task tables are busy.
    let found = db.with_conn(|c| ties(c, rel, args)).unwrap_or_default();
    let named = named_elsewhere
        || args
            .get(crate::provenance::IF_HASH_ARG)
            .and_then(Value::as_str)
            .is_some_and(|h| !h.is_empty());
    if let Some((task, holder)) = found.held.first()
        && !named
    {
        bail!(
            "{rel} is linked to {}, which {holder} holds. Read the note and send its content_hash \
             as `if_hash`, or pass your `lease` if that claim is yours. Nothing was written.",
            task.display_id
        );
    }
    Ok(found)
}

/// Tells each holder, once an hour per writer, that a note on their task was changed. The line
/// names no path: everyone who can read the task reads it.
pub(crate) fn after(db: Option<&Arc<Database>>, ties: &Ties, writer: Option<&str>) {
    let Some(db) = db.filter(|_| !ties.held.is_empty()) else {
        return;
    };
    let writer = t::clean_label(writer.unwrap_or("an agent"));
    let body = format!("A note linked to this task was changed by {writer}.");
    for (task, _) in &ties.held {
        let told = db
            .with_conn(|c| t::add_comment_once(c, &task.id, &writer, &body, NOTICE_EVERY_MINUTES));
        if let Err(e) = told {
            tracing::debug!(error = %e, "note claims: could not tell the holder");
        }
    }
}

/// Adds one line to a write's reply when the note belongs to an open task nobody holds.
pub(crate) fn note_unheld(reply: &mut Value, db: Option<&Arc<Database>>, rel: &str, args: &Value) {
    let Some(db) = db.filter(|_| must_claim(args)) else {
        return;
    };
    let Ok(found) = db.with_conn(|c| ties(c, rel, args)) else {
        return;
    };
    if let Some(task) = found.free.first() {
        reply["claim_first"] = Value::String(format!(
            "This note is linked to {}, which nobody holds. Claim it before you work on it.",
            task.display_id
        ));
    }
}

#[cfg(test)]
mod tests;
