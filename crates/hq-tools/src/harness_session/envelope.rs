//! The job envelope in use: asks `JobCard::covers` for each action a helper under a card takes,
//! appends the answer to the audit log, and pauses a helper whose action no job has a reason to try
//! (`docs/security/JOB_ENVELOPES.md`). The question itself lives in `hq_core::envelope`; this module
//! gives it the clock, the database and the helper's session.
//!
//! A helper is paused here and stopped by the supervisor's sweep ([`sweep_pauses`]), which tries
//! again for one it could not stop, so a halt never depends on the call that raised it finishing.

use super::job_card::card_of;
use super::*;
use hq_core::envelope::{Action, Cover, Scope, kind};
use hq_core::grants::{Decision, GrantRequest};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::job_cards::{self, CardRow};
use hq_db::{envelope_audit, helper_pauses};

/// The inbox source of a pause question.
pub const SOURCE: &str = "job-envelope";
/// The dedup key of a pause question is this and the session id.
pub const KEY_PREFIX: &str = "job-envelope:";

/// What the helper is told when it is paused.
pub const PAUSED_TEXT: &str = "This helper is paused: HQ or the owner stopped its job. It may not publish, ask for sandbox access or take work until the owner resumes it.";

/// What is true now about `row`'s job.
pub fn scope_of(db: &Database, row: &CardRow, now: i64) -> Scope {
    Scope {
        age_secs: (now - row.created_at).max(0),
        helpers_started: job_cards::helpers_started(db, &row.id).unwrap_or(0),
        spent_cents: job_cards::spent_cents(db, &row.id).unwrap_or(0),
    }
}

/// Asks the card whether `action` is covered, appends the answer to the log and returns it. A card
/// that cannot be read, or a log that cannot be written, never makes an action covered: the first
/// is `Outside`, the second is only logged.
pub fn check(
    db: &Database,
    row: &CardRow,
    session: Option<&str>,
    action: &Action<'_>,
    now: i64,
) -> Cover {
    let cover = match card_of(row) {
        Ok(card) => card.covers(action, &scope_of(db, row, now)),
        Err(e) => Cover::Outside(e.to_string()),
    };
    log(db, &row.id, session, action, &cover, now);
    cover
}

fn log(
    db: &Database,
    card: &str,
    session: Option<&str>,
    action: &Action<'_>,
    cover: &Cover,
    now: i64,
) {
    if let Err(e) = envelope_audit::append(
        db,
        card,
        session,
        (
            action.kind(),
            &action.subject(),
            cover.verdict(),
            cover.why(),
        ),
        now,
    ) {
        tracing::warn!(card, error = %e, "job envelope: an action was not logged");
    }
}

/// Whether `session` is paused.
pub fn is_paused(db: &Database, session: &str) -> bool {
    helper_pauses::is_paused(db, session).unwrap_or(false)
}

/// Refuses a paused helper: it may not publish, ask for access or be given work.
pub fn refuse_if_paused(db: &Database, session: &str) -> Result<()> {
    if is_paused(db, session) {
        bail!(PAUSED_TEXT);
    }
    Ok(())
}

/// Pauses `session` and asks the owner once. The helper is stopped by the next sweep (or now, by a
/// caller that has the runtime). True when it was not paused before.
pub fn pause(
    db: &Database,
    session: &str,
    card: Option<&str>,
    by: &str,
    why: &str,
    now: i64,
) -> bool {
    let first = match helper_pauses::pause(db, session, card, by, why, now) {
        Ok(first) => first,
        Err(e) => {
            tracing::warn!(session, error = %e, "job envelope: a pause was not recorded");
            return false;
        }
    };
    if first && by != helper_pauses::BY_OWNER {
        ask_owner(db, session, by, why);
    }
    first
}

fn ask_owner(db: &Database, session: &str, by: &str, why: &str) {
    let label = db
        .with_conn(|c| registry::get(c, session))
        .ok()
        .flatten()
        .map(|r| r.label)
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| session.to_string());
    let (title, lead) = match by {
        helper_pauses::BY_SPEND => (
            format!("{label} is paused: the job reached its dollar cap"),
            "The job spent what its card allowed.",
        ),
        _ => (
            format!("{label} was paused: it tried something off task"),
            "HQ paused it before it could go further.",
        ),
    };
    let item = ValueItem::new(
        SOURCE,
        ValueKind::ActionNeeded,
        title,
        format!(
            "{lead} {why} Its work and conversation are kept. Resume it if you are happy for it to go on, or stop it."
        ),
    )
    .with_dedup_key(format!("{KEY_PREFIX}{session}"))
    .owner_only(true);
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(session, error = %e, "job envelope: the owner was not told of a pause");
    }
}

/// Asks the card in force for `session` about a sandbox request and its classification, and pauses
/// the helper when the answer is a halt. A session under no card is not the envelope's business.
/// Returns the reason when the helper was halted, so the caller refuses the request.
pub fn observe_grant(
    db: &Database,
    session: &str,
    request: &GrantRequest,
    decision: &Decision,
    now: i64,
) -> Option<String> {
    let row = job_cards::active_for_session(db, session, now)
        .ok()
        .flatten()?;
    let action = Action::SandboxGrant { request, decision };
    match check(db, &row, Some(session), &action, now) {
        Cover::Halt(why) => {
            pause(
                db,
                session,
                Some(&row.id),
                helper_pauses::BY_ANOMALY,
                &why,
                now,
            );
            Some(why)
        }
        _ => None,
    }
}

/// The supervisor's part: pauses the helpers of a card that reached its dollar cap, stops every
/// paused helper that still runs, and trims the log. Returns the helpers stopped.
pub fn sweep_pauses(db: &Arc<Database>, now: i64) -> Vec<String> {
    for row in job_cards::capped_active(db, now).unwrap_or_default() {
        let Some(cap) = row.spend_cap_cents else {
            continue;
        };
        let spent = job_cards::spent_cents(db, &row.id).unwrap_or(0);
        if spent < cap {
            continue;
        }
        let why = format!(
            "It has spent ${}.{:02} of its ${}.{:02} cap.",
            spent / 100,
            spent % 100,
            cap / 100,
            cap % 100
        );
        let mut first = false;
        for session in job_cards::sessions_of(db, &row.id).unwrap_or_default() {
            first |= pause(
                db,
                &session,
                Some(&row.id),
                helper_pauses::BY_SPEND,
                &why,
                now,
            );
        }
        if first {
            let reached = Cover::Outside(why);
            let action_kind = (kind::SPEND_CAP, "", reached.verdict(), reached.why());
            if let Err(e) = envelope_audit::append(db, &row.id, None, action_kind, now) {
                tracing::warn!(card = %row.id, error = %e, "job envelope: the cap was not logged");
            }
        }
    }
    let mut stopped = Vec::new();
    for p in helper_pauses::open(db).unwrap_or_default() {
        let running = db
            .with_conn(|c| registry::get(c, &p.session_id))
            .ok()
            .flatten()
            .is_some_and(|r| r.status == registry::STATUS_RUNNING);
        if !running {
            continue;
        }
        match super::control::stop(db, &p.session_id) {
            Ok(_) => stopped.push(p.session_id),
            Err(e) => {
                tracing::warn!(session = %p.session_id, error = %e, "job envelope: a paused helper was not stopped")
            }
        }
    }
    if let Err(e) = envelope_audit::prune(db) {
        tracing::warn!(error = %e, "job envelope: the log was not trimmed");
    }
    stopped
}

pub mod brief;
pub mod owner;

#[cfg(test)]
mod tests;
