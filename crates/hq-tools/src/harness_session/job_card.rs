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

/// The chat a call belongs to (`web:<thread>`), set by the approval layer from the runtime and
/// never by the model: it lasts across turns, unlike the turn's own session id. A `_hq_native_`
/// key, so the MCP gateway strips it from callers as well.
pub const SCOPE_ARG: &str = "_hq_native_job_scope";

/// A chat with no thread behind it yet has nothing a card could belong to.
const NO_CHAT: &str = "web:new";

/// The chat of this call, or `None` when the runtime named none.
pub fn scope_of(args: &Value) -> Option<String> {
    args.get(SCOPE_ARG)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != NO_CHAT)
        .map(str::to_string)
}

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

pub(super) fn card_of(row: &CardRow) -> Result<JobCard> {
    JobCard::from_fields(
        &row.folder,
        &row.host,
        &row.repo,
        &row.branch,
        Some(row.time_limit_secs),
        Some(row.max_helpers),
    )
    .and_then(|c| c.with_spend_cap_cents(row.spend_cap_cents))
    .map_err(|e| anyhow::anyhow!("the stored job card is not valid: {e}"))
}

/// What a start under the chat's card must satisfy, checked before anything is made. `scope` is the
/// owner's chat session as the runtime named it. Returns the card, and the branch the helper's
/// worktree is made on (the card's one branch).
pub fn admit(db: &Database, args: &Value, now: i64) -> Result<(CardRow, String)> {
    if acting_for_another(args) {
        bail!(
            "only the owner's own chat can start a helper under its job card, not a helper, a team or a connector"
        );
    }
    let Some(scope) = scope_of(args) else {
        bail!("there is no job card here: it belongs to the owner's own chat");
    };
    let Some(row) = job_cards::active_for_scope(db, &scope, now)? else {
        bail!(
            "this chat has no job card in force (none was approved, it ended, or its time ran out). Ask the owner for one with job_card, or start the helper without job_card."
        );
    };
    let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or_default();
    let named_host = args
        .get("host")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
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
    // The envelope decides folder, computer, helper cap, time and dollars, and logs the answer.
    let action = hq_core::envelope::Action::SpawnHelper {
        host: named_host,
        cwd,
    };
    if let hq_core::envelope::Cover::Outside(why) =
        super::envelope::check(db, &row, None, &action, now)
    {
        bail!(
            "the job card does not cover this start: {why}. Pass the card's folder as cwd and leave host out or name the card's computer, or ask the owner for a new card."
        );
    }
    let branch = row.branch.clone();
    Ok((row, branch))
}

/// The slot a helper holds on its card while its start is made ready. Dropped before the launch
/// is handed over (a refused worktree, a wrong computer), it gives the slot back. From the hand-over
/// on, the launch's own task settles it ([`settle`]), so a turn cancelled mid-launch can neither
/// leak the slot nor free it while the helper still starts.
pub(super) struct Slot {
    db: Arc<Database>,
    session: String,
    handed_off: bool,
}

impl Slot {
    /// The launch takes over: it confirms the slot when the helper is up and gives it back when
    /// the launch fails, on its own task, whether or not anyone still waits for the answer.
    pub(super) fn hand_off(mut self) {
        self.handed_off = true;
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if !self.handed_off
            && let Err(e) = job_cards::release_session(&self.db, &self.session)
        {
            tracing::warn!(session = %self.session, error = %e, "job card: a slot was not given back");
        }
    }
}

/// What a finished launch does to the slot of `session`: confirms it when the helper started,
/// gives it back when the launch failed. Nothing for a session that holds no slot.
pub(super) fn settle(db: &Database, session: &str, started: bool) {
    let done = if started {
        job_cards::confirm_session(db, session)
    } else {
        job_cards::release_session(db, session)
    };
    if let Err(e) = done {
        tracing::warn!(session, started, error = %e, "job card: a launch's slot was not settled");
    }
}

/// Called with a new session's id, before anything is launched: takes a slot on the card in force
/// (counted in one transaction with the cap) and holds the session to the strict sandbox. `None`
/// when the start is not under a card.
pub(super) fn reserve(db: &Arc<Database>, session_id: &str, now: i64) -> Result<Option<Slot>> {
    let Some(card_id) = current() else {
        return Ok(None);
    };
    let Some(row) = job_cards::get(db, &card_id)? else {
        bail!("the job card is gone, so no helper was started");
    };
    if !job_cards::link_session(db, &row, session_id, now)? {
        bail!(
            "the job card has ended or has started all the helpers it allows, so none was started"
        );
    }
    Ok(Some(Slot {
        db: db.clone(),
        session: session_id.to_string(),
        handed_off: false,
    }))
}

/// The card a start runs under, if any: its one computer and branch.
pub(super) fn current_card(db: &Database) -> Option<CardRow> {
    job_cards::get(db, &current()?).ok().flatten()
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

/// Whether `repo` has an active standing repository grant (`repo:<owner>/<name>`) in
/// `sandbox_grants` at `now`.
///
/// Only explicit repository-scoped standing rules (`session_id = "repo:<owner>/<name>"`) grant
/// access here; grants scoped to an individual session or a different repo/path never leak across
/// sessions.
pub fn has_repo_grant(db: &Database, repo: &str, now: i64) -> bool {
    let repo = repo.trim();
    if repo.is_empty() {
        return false;
    }
    let scope = format!("{}{repo}", hq_db::sandbox_grants::REPO_SCOPE);
    if hq_db::sandbox_grants::rules_for(db, &[scope], now)
        .map(|rules| !rules.is_empty())
        .unwrap_or(false)
    {
        return true;
    }
    // Case-insensitive match strictly on the explicit `repo:<owner>/<name>` standing-rule scope,
    // never on an unrelated session's `repo` column.
    hq_db::sandbox_grants::all_rules(db, now)
        .map(|rules| {
            rules.iter().any(|g| {
                g.scope == "repo"
                    && g.session_id
                        .strip_prefix(hq_db::sandbox_grants::REPO_SCOPE)
                        .is_some_and(|r| r.trim().eq_ignore_ascii_case(repo))
            })
        })
        .unwrap_or(false)
}

/// Whether an active job card for `scope` covers pushing `branch` to `repo` at `now`.
/// Fails closed (`false`) on any missing scope, expired/ended card, or lookup error.
pub fn covers_repo_branch(
    db: &Database,
    scope: Option<&str>,
    repo: &str,
    branch: &str,
    now: i64,
) -> bool {
    use hq_core::envelope::Action;
    let Some(scope) = scope
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != NO_CHAT)
    else {
        return false;
    };
    let Ok(Some(row)) = job_cards::active_for_scope(db, scope, now) else {
        return false;
    };
    let push = Action::PushBranch { repo, branch };
    super::envelope::check(db, &row, None, &push, now).is_covered()
}

/// Whether `repo` (and optionally `branch`) is covered at `now` by either an active standing
/// repository grant in `sandbox_grants` or an active job card for `scope`.
pub fn covers_repo_or_grant(
    db: &Database,
    scope: Option<&str>,
    repo: &str,
    branch: Option<&str>,
    now: i64,
) -> bool {
    if has_repo_grant(db, repo, now) {
        return true;
    }
    match branch {
        Some(b) => covers_repo_branch(db, scope, repo, b, now),
        None => scope
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != NO_CHAT)
            .and_then(|s| job_cards::active_for_scope(db, s, now).ok().flatten())
            .is_some_and(|row| row.repo.eq_ignore_ascii_case(repo.trim())),
    }
}

/// Whether publishing `branch` of `repo` (as the host observed the worktree's `origin`) is already
/// allowed by the card `session` started under. Any doubt is `false`, and the owner is asked as
/// before: a card in force that names exactly this repository and this branch is the only yes.
pub(super) fn allows_publish(
    db: &Database,
    session: &str,
    (host, repo, branch): (&str, &str, &str),
    now: i64,
) -> bool {
    use hq_core::envelope::Action;
    let Ok(Some(row)) = job_cards::active_for_session(db, session, now) else {
        return false;
    };
    if row.host != host {
        return false;
    }
    // A publish is a push and a pull request, and the card must cover both.
    let push = Action::PushBranch { repo, branch };
    let pr = Action::OpenPr { repo };
    let covered = super::envelope::check(db, &row, Some(session), &push, now).is_covered()
        && super::envelope::check(db, &row, Some(session), &pr, now).is_covered();
    if !covered {
        tracing::info!(
            session,
            "job card does not cover this publish, asking the owner"
        );
    }
    covered
}

/// What ending or sweeping did: the helpers stopped, and the ones that could not be.
#[derive(Debug, Default)]
pub struct Swept {
    pub cards: usize,
    pub stopped: Vec<String>,
    pub not_stopped: Vec<(String, String)>,
}

fn is_running(db: &Arc<Database>, session: &str) -> bool {
    db.with_conn(|c| registry::get(c, session))
        .ok()
        .flatten()
        .is_some_and(|r| r.status == registry::STATUS_RUNNING)
}

fn stop_sessions(db: &Arc<Database>, sessions: Vec<String>, out: &mut Swept) {
    for session in sessions {
        if !is_running(db, &session) {
            continue;
        }
        match super::control::stop(db, &session) {
            Ok(_) => out.stopped.push(session),
            Err(e) => out.not_stopped.push((session, e.to_string())),
        }
    }
}

/// How far back the sweep looks for helpers of ended cards that may still run.
const LOOK_BACK_SECS: i64 = 7 * 24 * 3600;

/// The supervisor's sweep. A card past its time is ended first (from then on it admits and
/// pre-approves nothing, ended or not), then every running helper of an ended card is stopped. A
/// helper that cannot be stopped is tried again on the next sweep.
pub fn sweep(db: &Arc<Database>, now: i64) -> Swept {
    let mut out = Swept::default();
    for row in job_cards::expired(db, now).unwrap_or_default() {
        if job_cards::end_card(db, &row.id, "time ran out", now).is_ok() {
            out.cards += 1;
            super::envelope::brief::tell_owner(db, &row, now);
        }
    }
    let sessions = job_cards::sessions_of_ended_since(db, now - LOOK_BACK_SECS).unwrap_or_default();
    stop_sessions(db, sessions, &mut out);
    // Dollar caps and halts: pause, then stop what still runs.
    out.stopped.extend(super::envelope::sweep_pauses(db, now));
    out
}

/// Ends the card in force for `scope` at the owner's word: the card first, then its running
/// helpers. `None` when there was no card in force, which the caller must say plainly.
pub fn end_for_scope(db: &Arc<Database>, scope: &str, now: i64) -> Result<Option<Swept>> {
    let Some(card) = job_cards::end_scope(db, scope, "ended by the owner", now)? else {
        return Ok(None);
    };
    let mut out = Swept {
        cards: 1,
        ..Swept::default()
    };
    stop_sessions(db, job_cards::sessions_of(db, &card)?, &mut out);
    Ok(Some(out))
}

#[cfg(test)]
mod tests;
