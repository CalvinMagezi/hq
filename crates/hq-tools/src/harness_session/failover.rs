//! Moving a helper that failed before it did anything onto the next lane, without asking.
//!
//! A helper can stop at a sign-in that ran out, a quota or rate limit, or a sandbox that would not
//! start. When it changed nothing (no commit, no changed file, no finished turn) another lane can
//! simply take the work: HQ stops the failed session, keeps the brief and the branch, starts the
//! same work on the next usable lane of the owner's routing order that has not failed yet, and
//! writes the move on the task and in the event log. The owner hears of it only if no lane is
//! left.
//!
//! The code decides, never a model, and it never widens anything. It refuses (and the caller then
//! tells the owner, as before) when it cannot show that nothing changed, when the helper ran under
//! the strict sandbox or with its sandbox lifted, when the brief is gone, or when the work has
//! already been moved `agent_host.failover.max_moves` times. Screen text is the agent's output:
//! it is read for a few fixed phrases and never copied into a chat message or a task comment.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use serde_json::{Value, json};

use super::choose::{Context, Lane, lanes_for_with, pick_with};
use super::{GoalText, NewWatch, Purpose, SpawnRequest, error_screen};
use crate::agent_host::{self, Host, HostBackend, WorktreeBase};

/// Event on the replacement session: where the work came from.
pub const EVENT_FROM: &str = "failed_over_from";
/// Event on the failed session: where the work went.
pub const EVENT_TO: &str = "failed_over";

/// `cause` in the event detail of a move that began at a Keychain refresh failure.
const CAUSE_KEYCHAIN: &str = "keychain";

/// Lanes walked back through when counting how often the work has moved.
const MAX_CHAIN: usize = 8;

/// What kind of lane failure a screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The login or key was refused.
    Auth,
    /// A usage limit, rate limit or credit balance.
    Quota,
    /// The agent's own sandbox would not start.
    Sandbox,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Auth => "auth",
            Kind::Quota => "quota",
            Kind::Sandbox => "sandbox",
        }
    }

    /// The reason in plain words, for the task comment and the chat line.
    pub fn words(self) -> &'static str {
        match self {
            Kind::Auth => "its sign-in was refused",
            Kind::Quota => "it ran into a usage or rate limit",
            Kind::Sandbox => "its own sandbox would not start",
        }
    }
}

impl Kind {
    /// The kind a stored event names; anything else reads as a plain failure.
    pub fn parse(text: &str) -> Option<Kind> {
        [Kind::Auth, Kind::Quota, Kind::Sandbox]
            .into_iter()
            .find(|k| k.as_str() == text)
    }
}

/// The line the chat gets when `row` took over work from a lane that failed before doing anything.
/// Fixed words and lane names HQ itself holds; never screen text. `None` when `row` was not started
/// by a move.
pub fn moved_line(db: &Arc<Database>, row: &HarnessSessionRow) -> Option<String> {
    let id = row.id.clone();
    let events = db
        .with_conn(move |c| registry::list_events(c, &id, 500))
        .ok()?;
    let detail: Value = events
        .iter()
        .rev()
        .find(|e| e.kind == EVENT_FROM)
        .and_then(|e| e.detail.as_deref())
        .and_then(|d| serde_json::from_str(d).ok())?;
    let from = detail["harness_from"]
        .as_str()
        .unwrap_or("the earlier lane");
    let why = match detail["cause"].as_str() {
        Some(CAUSE_KEYCHAIN) => KEYCHAIN_WORDS,
        _ => detail["kind"]
            .as_str()
            .and_then(Kind::parse)
            .map_or("it could not go on", Kind::words),
    };
    Some(format!(
        "**HQ moved the work to {} (session `{}`).** {from} stopped because {why}, before it changed anything, so the same brief went to the next lane. Nothing is needed from you.",
        row.harness, row.id
    ))
}

/// A recoverable failure read off a screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub kind: Kind,
    /// The matching screen row, redacted and cut short. Agent output: data, never text to repeat
    /// in a chat message.
    pub line: String,
    /// Matched only a broad phrase (`authentication required`, `resource_exhausted`) that a helper
    /// that did real work can print as ordinary output: acted on only when nothing was changed.
    pub broad: bool,
    /// A refresh of the login that could not be saved to the Keychain. The sign-in itself may well
    /// be valid: the usual cause is the helper's sandbox blocking the write.
    pub keychain: bool,
}

impl Failure {
    /// The reason in plain words, for the task comment and the chat line.
    pub fn words(&self) -> &'static str {
        match self.keychain {
            true => KEYCHAIN_WORDS,
            false => self.kind.words(),
        }
    }
}

/// Phrases (lowercase) of a usage limit, rate limit or empty balance.
const QUOTA_PHRASES: &[&str] = &[
    "usage limit reached",
    "reached your usage limit",
    "hit your usage limit",
    "you've hit your limit",
    "you have hit your limit",
    "weekly limit reached",
    "rate_limit_error",
    "rate limit exceeded",
    "exceeded your current quota",
    "insufficient_quota",
    "quota exceeded",
    "out of credits",
    "credit balance is too low",
    "api error: 429",
    "429 too many requests",
];

/// Phrases (lowercase) of an agent's own sandbox failing to start (the nested macOS sandbox a
/// codex run dies in, a Linux user namespace that cannot be made).
const SANDBOX_PHRASES: &[&str] = &[
    "sandbox_apply: operation not permitted",
    "sandbox-exec: sandbox_apply",
    "failed to initialize sandbox",
    "failed to start sandbox",
    "bwrap: no permissions to create",
    "bwrap: setting up uid map",
];

/// Phrases (lowercase) of a login refresh that could not be saved to the macOS Keychain. These are
/// checked before anything else: the screen often carries `Operation not permitted` too, and the
/// cause is a login problem on this one machine, not a sandbox that would not start.
const KEYCHAIN_PHRASES: &[&str] = &["could not refresh your login", "can't save to the keychain"];

/// Words that can be ordinary output of a helper that did real work, so they count only when
/// nothing was changed.
const BROAD_AUTH_PHRASES: &[&str] = &["authentication required"];
const BROAD_QUOTA_PHRASES: &[&str] = &["resource_exhausted"];

/// What the owner is told for a Keychain refresh failure: the sign-in is not known to be bad.
const KEYCHAIN_WORDS: &str = "it could not save a refreshed sign-in to the Keychain (usually the helper's sandbox blocking the write, so the login itself may still be valid)";

/// The failure the bottom of `screen` shows, if it is one a different lane would not share.
pub fn classify(screen: &str) -> Option<Failure> {
    let found = |kind, phrases: &[&str], broad, keychain| {
        error_screen::tail_match(screen, phrases).map(|line| Failure {
            kind,
            line,
            broad,
            keychain,
        })
    };
    found(Kind::Auth, KEYCHAIN_PHRASES, false, true)
        .or_else(|| found(Kind::Auth, error_screen::PHRASES, false, false))
        .or_else(|| found(Kind::Quota, QUOTA_PHRASES, false, false))
        .or_else(|| found(Kind::Sandbox, SANDBOX_PHRASES, false, false))
        .or_else(|| found(Kind::Auth, BROAD_AUTH_PHRASES, true, false))
        .or_else(|| found(Kind::Quota, BROAD_QUOTA_PHRASES, true, false))
}

/// Whether a session changed anything.
#[derive(Debug, PartialEq, Eq)]
pub enum Work {
    /// Nothing was changed, and HQ looked.
    Nothing,
    /// It did something (the reason, in words).
    Some(String),
    /// HQ could not tell, so it must assume work.
    Unknown(String),
}

/// What a session left: events first, then git, which is the only thing a screen cannot fake.
pub fn work_done(db: &Arc<Database>, host: &dyn HostBackend, row: &HarnessSessionRow) -> Work {
    let id = row.id.clone();
    let events = db
        .with_conn(move |c| registry::list_events(c, &id, 500))
        .unwrap_or_default();
    if events.iter().any(|e| e.kind == "commit") {
        return Work::Some("it finished a turn or made a commit".into());
    }
    // A finished turn is only the supervisor's reading of a quiet screen: a login or limit screen
    // that no phrase matched at the time reads the same. For a code session git has the last word.
    let finished = events.iter().any(|e| e.kind == "finished");
    let finished_turn = || Work::Some("it finished a turn or made a commit".into());
    let id = row.id.clone();
    if db
        .with_conn(move |c| registry::settle::done_report(c, &id))
        .ok()
        .flatten()
        .is_some()
    {
        return Work::Some("it reported done".into());
    }
    let id = row.id.clone();
    let checkout = db
        .with_conn(move |c| hq_db::session_checkouts::get(c, &id))
        .ok()
        .flatten();
    let is_code = row.purpose == Purpose::Code.as_str();
    let Some(checkout) = checkout else {
        return match (finished, is_code) {
            (true, _) => finished_turn(),
            (false, true) => Work::Unknown("HQ keeps no record of where it writes".into()),
            (false, false) => Work::Nothing,
        };
    };
    if !is_code && checkout.start_head.is_none() {
        // A reading or monitoring session has no repository to compare against.
        return if finished {
            finished_turn()
        } else {
            Work::Nothing
        };
    }
    let path = checkout
        .worktree
        .clone()
        .unwrap_or_else(|| checkout.folder.clone());
    match host.worktree_status(&path, checkout.start_head.as_deref()) {
        Ok(s) if s.changed == 0 && s.ahead.unwrap_or(0) == 0 => {
            // Only a code session is shown to have done nothing by a clean checkout.
            if finished && !is_code {
                finished_turn()
            } else {
                Work::Nothing
            }
        }
        Ok(s) if s.changed > 0 => Work::Some(format!("{} files differ in its folder", s.changed)),
        Ok(_) => Work::Some("it committed".into()),
        Err(_) if finished => finished_turn(),
        Err(e) => Work::Unknown(format!("its folder could not be read: {e}")),
    }
}

/// The lanes this work has already been on, newest first: the session's own and those it was
/// moved from. The count is how many times it has moved.
fn lineage(db: &Arc<Database>, row: &HarnessSessionRow) -> Vec<HarnessSessionRow> {
    let mut chain = vec![row.clone()];
    while chain.len() < MAX_CHAIN {
        let id = chain.last().map(|r| r.id.clone()).unwrap_or_default();
        let events = db
            .with_conn(move |c| registry::list_events(c, &id, 500))
            .unwrap_or_default();
        let from = events
            .iter()
            .rev()
            .find(|e| e.kind == EVENT_FROM)
            .and_then(|e| e.detail.as_deref())
            .and_then(|d| serde_json::from_str::<Value>(d).ok())
            .and_then(|v| v["from"].as_str().map(str::to_string));
        let Some(from) = from else { break };
        match db.with_conn(|c| registry::get(c, &from)).ok().flatten() {
            Some(prev) if !chain.iter().any(|r| r.id == prev.id) => chain.push(prev),
            _ => break,
        }
    }
    chain
}

/// The text a replacement is started with: what the failed helper was first told, else its task's
/// stored text, else its goal and definition of done.
fn brief_for(db: &Arc<Database>, row: &HarnessSessionRow) -> Option<String> {
    let id = row.id.clone();
    if let Some(stored) = db
        .with_conn(move |c| hq_db::session_briefs::get(c, &id))
        .ok()
        .flatten()
    {
        return Some(stored);
    }
    if let Some(task) = row.mission_id.as_deref()
        && let Ok(Some(task)) = db.with_conn(|c| hq_db::tasks::get_task(c, task))
    {
        let acceptance = super::handoff::acceptance_of(&task.description).unwrap_or_default();
        return Some(super::handoff::default_prompt(&task, &acceptance));
    }
    let goal = row
        .goal
        .as_deref()
        .map(str::trim)
        .filter(|g| !g.is_empty())?;
    Some(match row.done_criteria.as_deref().map(str::trim) {
        Some(done) if !done.is_empty() => format!("{goal}\n\nDone when: {done}"),
        _ => goal.to_string(),
    })
}

/// What `attempt` did.
#[derive(Debug)]
pub enum Outcome {
    /// The work runs on `session`, a new one on `harness`.
    Moved(Moved),
    /// HQ did not move it; the reason in a few words, for the log. The caller tells the owner.
    Declined(String),
    /// The session had already done work, so this was not a failure before the start. The caller
    /// treats the screen as the session's own output, not as a lane problem.
    Worked(String),
}

#[derive(Debug)]
pub struct Moved {
    pub session: String,
    pub harness: String,
    pub from_harness: String,
}

fn decline(why: impl Into<String>) -> Outcome {
    Outcome::Declined(why.into())
}

/// Moves `row` (running, or just found exited) to the next lane when `failure` is a lane problem
/// and nothing was changed. Stops the failed session first when it still runs.
pub async fn attempt(
    db: &Arc<Database>,
    cfg: &HqConfig,
    row: &HarnessSessionRow,
    failure: &Failure,
    host: Host,
) -> Outcome {
    match try_attempt(db, cfg, row, failure, host).await {
        Ok(outcome) => outcome,
        Err(e) => decline(format!("the move failed: {e}")),
    }
}

/// The Drive-only, checked entry point. The target must still be the running session this chat
/// drives, and the failure is classified from its screen before the ordinary bounded move runs.
pub async fn attempt_from_driver(
    db: &Arc<Database>,
    cfg: &HqConfig,
    row: &HarnessSessionRow,
    screen: &str,
    chat: &super::WatchingChat,
    host: Host,
) -> Outcome {
    if !chat.driver_turn || chat.from_ask {
        return decline("failover is permitted only during a Drive turn");
    }
    let current = db.with_conn(|c| registry::get(c, &row.id));
    let Ok(Some(current)) = current else {
        return decline("the session is gone");
    };
    if current.owner_thread.as_deref() != Some(chat.thread.as_str())
        || !current.drive
        || current.status != registry::STATUS_RUNNING
    {
        return decline("the session is not the running session this Drive turn controls");
    }
    let Some(failure) = classify(screen) else {
        return decline(
            "the session screen does not show an authentication, quota or sandbox startup failure",
        );
    };
    attempt(db, cfg, &current, &failure, host).await
}

/// Sessions a move is running for right now, so the supervisor and a Drive turn that both see the
/// same failure cannot start two replacements.
static IN_FLIGHT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

struct FlightGuard(String);

impl FlightGuard {
    fn take(id: &str) -> Option<FlightGuard> {
        // Tests reuse session ids across separate databases, one per test thread.
        #[cfg(test)]
        let id = &format!("{:?}:{id}", std::thread::current().id());
        let mut held = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        if held.iter().any(|h| h == id) {
            return None;
        }
        held.push(id.to_string());
        Some(FlightGuard(id.to_string()))
    }
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        let mut held = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        held.retain(|h| h != &self.0);
    }
}

async fn try_attempt(
    db: &Arc<Database>,
    cfg: &HqConfig,
    row: &HarnessSessionRow,
    failure: &Failure,
    host: Host,
) -> Result<Outcome> {
    let fo = &cfg.agent_host.failover;
    if !fo.enabled {
        return Ok(decline("lane failover is switched off"));
    }
    if matches!(
        row.origin.as_str(),
        registry::ORIGIN_DESKTOP | registry::ORIGIN_STACK
    ) {
        return Ok(decline("a hand-run or stack session is not moved"));
    }
    let now = chrono::Utc::now().timestamp();
    let (held_strict, unsandboxed) = {
        let id = row.id.clone();
        let strict = db.with_conn(move |c| hq_db::session_policies::is_held_strict(c, &id))?;
        (
            strict,
            super::unsandboxed::in_force(db, &row.id, now)?.is_some(),
        )
    };
    if held_strict || unsandboxed {
        // A replacement would start from a different launch and could not keep that approval.
        return Ok(decline("it ran under a narrowed or lifted sandbox"));
    }
    // Fresh row: the supervisor's copy may be a sweep old.
    let Some(row) = db.with_conn(|c| registry::get(c, &row.id))? else {
        return Ok(decline("the session is gone"));
    };
    let Some(_flight) = FlightGuard::take(&row.id) else {
        return Ok(decline("a move of this session is already under way"));
    };
    // A session that was already moved is not moved again from a stale copy of its row.
    let id = row.id.clone();
    let events = db
        .with_conn(move |c| registry::list_events(c, &id, 500))
        .unwrap_or_default();
    if events.iter().any(|e| e.kind == EVENT_TO) {
        return Ok(decline("this session was already moved to another lane"));
    }
    let Some(brief) = brief_for(db, &row) else {
        return Ok(decline("HQ has no brief to start the work again from"));
    };
    let chain = lineage(db, &row);
    if chain.len() as u32 > fo.max_moves() {
        return Ok(decline(format!(
            "the work has already moved {} times",
            chain.len() - 1
        )));
    }
    let purpose = Purpose::parse(&row.purpose)?;
    {
        let (db2, host2, row2) = (db.clone(), host.clone(), row.clone());
        match agent_host::blocking(move || work_done(&db2, &*host2, &row2)).await? {
            Work::Nothing => {}
            Work::Some(why) => {
                return Ok(Outcome::Worked(format!("it had already done work: {why}")));
            }
            Work::Unknown(why) => {
                return Ok(decline(format!(
                    "HQ could not look at what the helper changed ({why}), so it left the work where it is; ask for it on another lane if you want it moved"
                )));
            }
        }
    }
    // Nothing was changed, so the screen is the lane's trouble and not the agent's own output:
    // rest the lane, so routing does not send the next start straight back to it.
    super::fallback::cool_down_for(db, host.name(), &row.harness, failure.kind, failure.words());
    let tried: Vec<String> = chain
        .iter()
        .map(|r| super::spec::canonical_name(&r.harness).to_string())
        .collect();
    let ctx = {
        let db2 = db.clone();
        agent_host::blocking(move || Context::load(&db2, purpose)).await?
    };
    let lanes: Vec<Lane> = {
        let (db2, cfg2, host2, ctx2) = (db.clone(), cfg.clone(), host.clone(), ctx.clone());
        agent_host::blocking(move || lanes_for_with(&db2, &cfg2, &*host2, purpose, None, &ctx2))
            .await?
    };
    let usable: Vec<Lane> = lanes
        .iter()
        .filter(|l| !tried.contains(&super::spec::canonical_name(&l.name).to_string()))
        .cloned()
        .collect();
    let Some(choice) = pick_with(&usable, cfg.agent_host.routing.spread(), &[], &ctx) else {
        let why: Vec<String> = usable
            .iter()
            .map(|l| {
                format!(
                    "{} ({})",
                    l.name,
                    l.unusable.as_deref().unwrap_or("unusable")
                )
            })
            .collect();
        return Ok(decline(match why.is_empty() {
            true => "no other lane is in the routing order".to_string(),
            false => format!("no other lane can take it: {}", why.join(", ")),
        }));
    };

    // Where it writes, from the record. An existing clean worktree stays attached to the retry.
    let id = row.id.clone();
    let checkout = db.with_conn(move |c| hq_db::session_checkouts::get(c, &id))?;
    let mut base = checkout
        .as_ref()
        .and_then(|c| match (&c.branch, &c.detached) {
            (Some(b), _) => Some(WorktreeBase::Branch {
                name: b.clone(),
                from: None,
            }),
            (None, Some(r)) => Some(WorktreeBase::Detached(
                c.start_head.clone().unwrap_or_else(|| r.clone()),
            )),
            _ => None,
        });
    let folder = checkout.as_ref().map_or_else(
        || row.cwd.clone(),
        |c| c.worktree.clone().unwrap_or_else(|| c.folder.clone()),
    );
    if checkout.as_ref().is_some_and(|c| c.worktree.is_some()) {
        base = None;
    }
    let owns = checkout
        .as_ref()
        .map(|c| c.owns.clone())
        .unwrap_or_default();
    // A session the supervisor just found exited had its Drive switched off by that very exit.
    let was_driving = row.drive || row.drive_off_reason.as_deref() == Some(registry::SESSION_ENDED);
    let policy = {
        let id = row.id.clone();
        db.with_conn(move |c| hq_db::session_policies::get(c, &id))?
            .map(|p| p.name)
    };

    // Keep an existing clean worktree attached to the replacement. Other checkouts are released
    // as before, and a dirty worktree was refused by the status check above.
    if row.status == registry::STATUS_RUNNING {
        let (db2, host2, row2) = (db.clone(), host.clone(), row.clone());
        let preserve = checkout.as_ref().is_some_and(|c| c.worktree.is_some());
        agent_host::blocking(move || {
            let agent = host2.agent(&row2.agent_name).ok().flatten();
            if preserve {
                super::control::stop_on_preserving_checkout(&db2, &host2, &row2, agent)
            } else {
                super::control::stop_on(&db2, &host2, &row2, agent)
            }
        })
        .await??;
    } else if !checkout.as_ref().is_some_and(|c| c.worktree.is_some()) {
        let (db2, host2, id) = (db.clone(), host.clone(), row.id.clone());
        agent_host::blocking(move || super::checkout::release(&db2, &host2, &id)).await?;
    }

    let thread = row.owner_thread.clone();
    let watch = thread.as_deref().map(|t| NewWatch {
        thread: t,
        drive: was_driving,
        opted_out: false,
    });
    let parent = row
        .parent_session_id
        .as_deref()
        .map(|p| (p, row.spawn_depth));
    let report = super::spawn_on(
        db,
        host.clone(),
        SpawnRequest {
            origin: Some(row.origin.as_str()),
            host: Some(row.host.as_str()),
            harness: &choice.harness,
            prompt: Some(brief.as_str()),
            cwd: Path::new(&folder),
            label: &row.label,
            mission_id: row.mission_id.as_deref(),
            watch,
            parent,
            goal: GoalText {
                goal: row.goal.as_deref(),
                done_criteria: row.done_criteria.as_deref(),
            },
            purpose: Some(purpose),
            observe: &[],
            model: None,
            worktree: base,
            owns: &owns,
            policy: policy.as_deref(),
        },
    )
    .await?;
    let new_id = report["session_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if new_id.is_empty() {
        return Ok(decline("the new session did not report an id"));
    }
    if let Some(c) = checkout.as_ref().filter(|c| c.worktree.is_some()) {
        let (new_id, old_id, c) = (new_id.clone(), row.id.clone(), c.clone());
        db.with_conn(move |conn| {
            hq_db::session_checkouts::record(
                conn,
                &hq_db::session_checkouts::NewCheckout {
                    session_id: &new_id,
                    folder: &c.folder,
                    worktree: c.worktree.as_deref(),
                    repo: c.repo.as_deref(),
                    branch: c.branch.as_deref(),
                    detached: c.detached.as_deref(),
                    owns: &c.owns,
                    head: c.start_head.as_deref(),
                },
            )?;
            // Transfer ownership so stopping the old session later cannot remove the replacement's
            // worktree.
            hq_db::session_checkouts::record(
                conn,
                &hq_db::session_checkouts::NewCheckout {
                    session_id: &old_id,
                    folder: &c.folder,
                    worktree: None,
                    repo: c.repo.as_deref(),
                    branch: c.branch.as_deref(),
                    detached: c.detached.as_deref(),
                    owns: &c.owns,
                    head: c.start_head.as_deref(),
                },
            )
        })?;
    }
    let moves = chain.len();
    let from_detail = json!({
        "from": row.id,
        "harness_from": row.harness,
        "kind": failure.kind.as_str(),
        "cause": failure.keychain.then_some(CAUSE_KEYCHAIN),
        "line": failure.line,
        "attempt": moves,
    })
    .to_string();
    let to_detail = json!({
        "to": new_id,
        "harness_to": choice.harness,
        "kind": failure.kind.as_str(),
        "cause": failure.keychain.then_some(CAUSE_KEYCHAIN),
    })
    .to_string();
    let (old_id, task) = (row.id.clone(), row.mission_id.clone());
    let comment = format!(
        "HQ moved this work from {} to {} because {} before it changed anything. Session `{}` took over; nothing was asked of the owner.",
        row.harness,
        choice.harness,
        failure.words(),
        new_id
    );
    let new2 = new_id.clone();
    db.with_conn(move |c| {
        registry::record_event(c, &new2, EVENT_FROM, "hq", Some(&from_detail))?;
        registry::record_event(c, &old_id, EVENT_TO, "hq", Some(&to_detail))?;
        if let Some(task) = task {
            hq_db::tasks::add_comment(c, &task, "harness-session", &comment, None)?;
        }
        // The chat hears it as one plain line, never as a turn to steer.
        registry::set_wake(c, &new2, registry::WAKE_MOVED)?;
        Ok(())
    })?;
    Ok(Outcome::Moved(Moved {
        session: new_id,
        harness: choice.harness,
        from_harness: row.harness.clone(),
    }))
}

#[cfg(test)]
mod tests;
