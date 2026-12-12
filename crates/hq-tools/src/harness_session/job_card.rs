//! Helpers started under a job card (`docs/security/JOB_CARDS.md`, plan W3). A card is made by the
//! `job_card` tool after the owner approved it; this module is the part that lives beside the
//! launch: what a start under a card must satisfy, what it is held to, when its push is already
//! allowed, and the sweep that ends a job when its time is up.
//!
//! A helper under a card always starts under the strict sandbox (no credentials, an egress
//! allowlist with package registries, writes limited to its project) and is held to it for every
//! later start. A host that cannot enforce that sandbox does not start it: the strict launch is
//! refused there, so there is no job mode on such a host.

use super::*;
use hq_core::job_card::{JobCard, PACKAGE_REGISTRIES};
use hq_db::job_cards::{self, CardRow};
use std::future::Future;

/// The spawn argument that asks to start under the chat's card.
pub const ARG: &str = "job_card";

tokio::task_local! {
    static CARD: String;
}

/// Whether the spawn asks to run under the chat's job card.
pub fn requested(args: &Value) -> bool {
    args.get(ARG).and_then(Value::as_bool).unwrap_or(false)
}

/// Runs `fut`, and the session it starts, under card `id`. Set only by the spawn tool after
/// [`admit`] passed.
pub async fn scoped<F: Future>(id: String, fut: F) -> F::Output {
    CARD.scope(id, fut).await
}

fn current() -> Option<String> {
    CARD.try_with(Clone::clone).ok()
}

/// Whether a call is made on someone else's behalf (a helper, a team, a connector).
fn acting_for_another(args: &Value) -> bool {
    [
        super::FROM_SESSION_ARG,
        super::CALLER_SESSION_ARG,
        super::CONNECTOR_ARG,
        super::HANDOFF_SCOPE_ARG,
        super::TASKS_SCOPE_ARG,
        "team",
    ]
    .iter()
    .any(|k| {
        args.get(*k)
            .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.trim().is_empty()))
    })
}

fn card_of(row: &CardRow) -> Result<JobCard> {
    JobCard::from_fields(
        &row.folder,
        &row.repo,
        &row.branch,
        Some(row.time_limit_secs),
        Some(row.max_helpers),
    )
    .map_err(|e| anyhow::anyhow!("the stored job card is not valid: {e}"))
}

/// What a start under the chat's card must satisfy, checked before anything is made. `scope` is the
/// owner's chat session as the runtime named it. Returns the card, and the branch the helper's
/// worktree is made on (the card's one branch).
pub fn admit(
    db: &Database,
    args: &Value,
    scope: Option<&str>,
    now: i64,
) -> Result<(CardRow, String)> {
    if acting_for_another(args) {
        bail!(
            "only the owner's own chat can start a helper under its job card, not a helper, a team or a connector"
        );
    }
    let Some(scope) = scope.filter(|s| !s.trim().is_empty()) else {
        bail!("there is no job card here: it belongs to the owner's own chat");
    };
    let Some(row) = job_cards::active_for_scope(db, scope, now)? else {
        bail!(
            "this chat has no job card in force (none was approved, it ended, or its time ran out). Ask the owner for one with job_card, or start the helper without job_card."
        );
    };
    let card = card_of(&row)?;
    let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or_default();
    if !card.covers_folder(cwd) {
        bail!(
            "the job card covers {} and what is inside it; pass that folder as cwd",
            card.folder()
        );
    }
    let fixed = |key: &str, ok: &[&str]| {
        let v = args
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        v.is_empty() || ok.contains(&v)
    };
    if !fixed("policy", &["builder"]) || !fixed("sandbox", &["on"]) {
        bail!(
            "a job card helper runs under the builder command policy and the strict sandbox; leave policy and sandbox out"
        );
    }
    if job_cards::helpers_started(db, &row.id)? >= row.max_helpers {
        bail!(
            "the job card allows {} helpers and they were all started. Ask the owner for a new card to go on.",
            row.max_helpers
        );
    }
    let branch = row.branch.clone();
    Ok((row, branch))
}

/// Called with a new session's id, before anything is launched: links it to the card in force and
/// holds it to the strict sandbox. Does nothing when the start is not under a card.
pub(super) fn attach(db: &Database, session_id: &str, now: i64) -> Result<()> {
    let Some(card_id) = current() else {
        return Ok(());
    };
    let Some(row) = job_cards::get(db, &card_id)? else {
        bail!("the job card is gone, so no helper was started");
    };
    if !job_cards::link_session(db, &row, session_id, now)? {
        bail!(
            "the job card has ended or has started all the helpers it allows, so none was started"
        );
    }
    Ok(())
}

/// The package registries a job's helper may reach, as egress allowlist entries.
pub(super) fn registries() -> Vec<(String, u16)> {
    PACKAGE_REGISTRIES
        .iter()
        .map(|(h, p)| ((*h).to_string(), *p))
        .collect()
}

/// Whether `session` started under a card (in force or not).
pub(super) fn is_job_session(db: &Database, session: &str) -> bool {
    job_cards::is_job_session(db, session).unwrap_or(false)
}

/// Whether publishing `branch` of `repo` (as the host observed the worktree's `origin`) is already
/// allowed by the card `session` started under. Any doubt is `false`, and the owner is asked as
/// before: a card in force that names exactly this repository and this branch is the only yes.
pub(super) fn allows_publish(
    db: &Database,
    session: &str,
    repo: &str,
    branch: &str,
    now: i64,
) -> bool {
    let Ok(Some(row)) = job_cards::active_for_session(db, session, now) else {
        return false;
    };
    match card_of(&row).and_then(|c| c.allows_push(repo, branch).map_err(|e| anyhow::anyhow!(e))) {
        Ok(()) => true,
        Err(e) => {
            tracing::info!(session, reason = %e, "job card does not cover this publish, asking the owner");
            false
        }
    }
}

/// What the sweep did: the helpers it stopped.
#[derive(Debug, Default)]
pub struct Swept {
    pub cards: usize,
    pub stopped: Vec<String>,
}

/// Ends the cards whose time is up and stops their running helpers. A helper that cannot be stopped
/// leaves its card un-ended, so the next sweep tries again.
pub fn sweep(db: &Arc<Database>, now: i64) -> Swept {
    end_cards(
        db,
        job_cards::expired(db, now).unwrap_or_default(),
        "time ran out",
        now,
    )
}

/// Ends the card in force for `scope` at the owner's word and stops its running helpers.
pub fn end_for_scope(db: &Arc<Database>, scope: &str, now: i64) -> Result<Swept> {
    let Some(row) = job_cards::active_for_scope(db, scope, now)? else {
        return Ok(Swept::default());
    };
    Ok(end_cards(db, vec![row], "ended by the owner", now))
}

fn end_cards(db: &Arc<Database>, rows: Vec<CardRow>, why: &str, now: i64) -> Swept {
    let mut out = Swept::default();
    for row in rows {
        let mut all_stopped = true;
        for session in job_cards::sessions_of(db, &row.id).unwrap_or_default() {
            let running = db
                .with_conn(|c| registry::get(c, &session))
                .ok()
                .flatten()
                .is_some_and(|r| r.status == registry::STATUS_RUNNING);
            if running {
                match super::control::stop(db, &session) {
                    Ok(_) => out.stopped.push(session),
                    Err(e) => {
                        tracing::warn!(session, error = %e, "job card: could not stop a helper, will retry");
                        all_stopped = false;
                    }
                }
            }
        }
        if all_stopped && job_cards::end_card(db, &row.id, why, now).is_ok() {
            out.cards += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests;
