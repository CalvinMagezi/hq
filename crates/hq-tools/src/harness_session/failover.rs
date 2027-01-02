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
use hq_db::failover_attempts;
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use serde_json::{Value, json};

use super::choose::{Choice, Context, Lane, lanes_for_with, pick_with};
use super::lane_walk::{Try, fall_through};
use super::spawn_limits::{Reservation, reserve};
use super::weight::{self, Signals};
use super::{GoalText, NewWatch, Purpose, SpawnRequest, error_screen, spawn_on_as};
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
    /// What `failover_attempts` keeps, so a move cut off mid-way can be tried again from it.
    pub fn to_json(&self) -> String {
        json!({
            "kind": self.kind.as_str(),
            "line": self.line,
            "broad": self.broad,
            "keychain": self.keychain,
        })
        .to_string()
    }

    /// The failure `to_json` kept; `None` when the stored text is not one.
    pub fn from_json(text: &str) -> Option<Failure> {
        let v: Value = serde_json::from_str(text).ok()?;
        Some(Failure {
            kind: Kind::parse(v["kind"].as_str()?)?,
            line: v["line"].as_str().unwrap_or_default().to_string(),
            broad: v["broad"].as_bool().unwrap_or(false),
            keychain: v["keychain"].as_bool().unwrap_or(false),
        })
    }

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

/// The agents a delegated worker may run as: its delegator's own and the ones the owner opened to
/// teams. `None` for work nobody delegated, which may use any lane of the routing order.
fn delegation_allowed(
    db: &Arc<Database>,
    cfg: &HqConfig,
    row: &HarnessSessionRow,
) -> Option<Vec<String>> {
    let parent = row.parent_session_id.clone()?;
    let parent = db.with_conn(|c| registry::get(c, &parent)).ok().flatten()?;
    let mut allowed = vec![parent.harness];
    allowed.extend(cfg.agent_host.teams.harnesses.iter().cloned());
    Some(allowed)
}

/// The failed session is stopped and no lane took over: record it on the session and its task, in
/// fixed words, and tell the caller (who tells the owner).
fn stranded(
    db: &Arc<Database>,
    row: &HarnessSessionRow,
    failure: &Failure,
    lanes: &[String],
    why: &[(String, String)],
    routing: Value,
) -> Outcome {
    let tried = match lanes.is_empty() {
        true => "no lane".to_string(),
        false => lanes.join(", "),
    };
    let words = |w: &str| match super::fallback::unavailable_kind(w) {
        Some(kind) => kind.words().to_string(),
        None => "it could not be started".to_string(),
    };
    let list: Vec<String> = why
        .iter()
        .map(|(l, w)| format!("{l} ({})", words(w)))
        .collect();
    let message = format!(
        "no other lane could take it over: {}. The work is not running; {} stopped because {}",
        list.join(", "),
        row.harness,
        failure.kind.words()
    );
    let detail =
        json!({ "kind": failure.kind.as_str(), "lanes": lanes, "routing": routing }).to_string();
    let (id, task, text) = (row.id.clone(), row.mission_id.clone(), message.clone());
    let recorded = db.with_conn(move |c| {
        registry::record_event(c, &id, "failover_failed", "hq", Some(&detail))?;
        if let Some(task) = task {
            hq_db::tasks::add_comment(
                c,
                &task,
                "harness-session",
                &format!(
                    "HQ stopped session `{id}` and tried {tried}: {text}. It needs the owner."
                ),
                None,
            )?;
        }
        Ok(())
    });
    if let Err(e) = recorded {
        tracing::warn!(session = %row.id, error = %e, "failover: could not record that no lane took over");
    }
    Outcome::NoLane {
        why: message,
        routing,
    }
}

/// What `attempt` did.
#[derive(Debug)]
pub enum Outcome {
    /// The work runs on `session`, a new one on `harness`.
    Moved(Moved),
    /// HQ did not move it; the reason in a few words, for the log. The caller tells the owner.
    Declined(String),
    /// HQ did not move it because no lane could take it. `routing` is `Choice::to_json` shape:
    /// the lane picked (if any), the reason and every lane passed over with why.
    NoLane { why: String, routing: Value },
    /// The session was moved earlier; this is the session the work runs on now.
    AlreadyMoved(Moved),
    /// The session had already done work, so this was not a failure before the start. The caller
    /// treats the screen as the session's own output, not as a lane problem.
    Worked(String),
    /// A replacement for this move is starting (a launch an earlier try began is still in its
    /// window) or has started but the move could not be written down yet. The attempt stays
    /// open for the next recovery pass, and the caller neither retries nor tells the owner.
    Pending(String),
}

#[derive(Debug)]
pub struct Moved {
    pub session: String,
    pub harness: String,
    pub from_harness: String,
    /// What routing decided: the chosen lane, the reason and every skipped lane with why.
    pub routing: Value,
}

/// `Choice::to_json` for the lane that finally took the work (or none), with every lane passed
/// over on the way added to the skipped list.
fn routing_json(
    choice: Option<&Choice>,
    chosen: Option<&str>,
    rejected: &[(String, String)],
) -> Value {
    let mut c = choice.cloned().unwrap_or_else(|| Choice {
        harness: String::new(),
        reason: "no lane could take the work".into(),
        skipped: Vec::new(),
        then: Vec::new(),
        fallback: None,
    });
    if let Some(chosen) = chosen {
        c.harness = chosen.to_string();
    }
    c.skipped.extend(rejected.iter().cloned());
    let mut out = c.to_json();
    if chosen.is_none() {
        out["harness"] = Value::Null;
    }
    out
}

/// The skipped lanes in words for a task comment.
fn skipped_words(routing: &Value) -> String {
    let list: Vec<String> = routing["skipped"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| {
                    format!(
                        "{} ({})",
                        s["harness"].as_str().unwrap_or("?"),
                        s["why"].as_str().unwrap_or("?")
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    match list.is_empty() {
        true => "none".to_string(),
        false => list.join(", "),
    }
}

/// The session that took over from `row`, following moves to the newest one. `None` when `row`
/// was never moved. Queries specifically for `EVENT_TO` so busy sessions with many events cannot
/// hide an earlier move behind a fixed event-window limit.
pub fn already_moved(db: &Arc<Database>, row: &HarnessSessionRow) -> Option<Moved> {
    let mut current = row.clone();
    let mut last: Option<Moved> = None;
    for _ in 0..MAX_CHAIN {
        let id = current.id.clone();
        let Some(detail) = db
            .with_conn(move |c| registry::latest_event_of(c, &id, &[EVENT_TO]))
            .ok()
            .flatten()
            .and_then(|(e, _)| e.detail)
            .and_then(|d| serde_json::from_str::<Value>(&d).ok())
        else {
            break;
        };
        let Some(to) = detail["to"].as_str().map(str::to_string) else {
            break;
        };
        let next = db.with_conn(|c| registry::get(c, &to)).ok().flatten();
        let harness = detail["harness_to"].as_str().unwrap_or_default();
        last = Some(Moved {
            session: to,
            harness: next
                .as_ref()
                .map_or_else(|| harness.to_string(), |n| n.harness.clone()),
            from_harness: current.harness.clone(),
            routing: detail["routing"].clone(),
        });
        match next {
            Some(n) if n.id != current.id => current = n,
            _ => break,
        }
    }
    last
}

/// Safe fixed reason when a lane was turned down by HQ's spawn limits or budgets.
/// Returns `None` for any other error so raw CLI or stderr text is never persisted or echoed.
fn limit_reason(text: &str) -> Option<&'static str> {
    if text.contains("max_live_per_harness")
        || (text.contains("lane ") && text.contains(" is full"))
    {
        Some("its lane live limit was reached")
    } else if text.contains("max_live_sessions") || text.contains("live cap") {
        Some("the live session limit was reached")
    } else if text.contains("max_spawns_per_hour") || text.contains("rate limit") {
        Some("the hourly start limit was reached")
    } else if text.contains("budget") && text.contains("is used up") {
        Some("the harness budget is used up")
    } else {
        None
    }
}

/// Canonical, case-folded lane name for matching `exclude` entries and tried lanes.
fn canonical_lane(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    super::spec::canonical_name(&lower).to_string()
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
    attempt_with_exclude(db, cfg, row, failure, host, &[]).await
}

async fn attempt_with_exclude(
    db: &Arc<Database>,
    cfg: &HqConfig,
    row: &HarnessSessionRow,
    failure: &Failure,
    host: Host,
    exclude: &[String],
) -> Outcome {
    // Held for the whole move, so the supervisor, a Drive turn and a recovery pass that all see
    // the same failure cannot start two replacements.
    let Some(_flight) = FlightGuard::take(&row.id) else {
        return decline("a move of this session is already under way");
    };
    let outcome = match try_attempt(db, cfg, row, failure, host, exclude).await {
        Ok(outcome) => outcome,
        // Once a replacement exists the move is not declined: the attempt stays open and the
        // next recovery pass adopts that replacement and writes the move down.
        Err(e) if replacement_exists(db, &row.id) => Outcome::Pending(format!(
            "a replacement started but the move could not be recorded: {e}"
        )),
        Err(e) => decline(format!("the move failed: {e}")),
    };
    // An attempt this call began and did not finish as a move is over: the caller reports it. Only
    // a move whose future was dropped stays `started`, which is what `recover` looks for.
    if let Outcome::Declined(why) | Outcome::Worked(why) | Outcome::NoLane { why, .. } = &outcome {
        settle(db, &row.id, failover_attempts::DECLINED, None, Some(why));
    }
    outcome
}

/// Whether a session already stands for the move of `id`.
fn replacement_exists(db: &Arc<Database>, id: &str) -> bool {
    let nonce = failover_attempts::nonce_for(id);
    db.with_conn(move |c| failover_attempts::landed_replacement(c, &nonce))
        .ok()
        .flatten()
        .is_some()
}

fn settle(
    db: &Arc<Database>,
    id: &str,
    status: &str,
    replacement: Option<&str>,
    note: Option<&str>,
) {
    let (id, status, replacement, note) = (
        id.to_string(),
        status.to_string(),
        replacement.map(str::to_string),
        note.map(str::to_string),
    );
    let now = chrono::Utc::now().timestamp();
    if let Err(e) = db.with_conn(move |c| {
        failover_attempts::settle(
            c,
            &id,
            &status,
            replacement.as_deref(),
            note.as_deref(),
            now,
        )
    }) {
        tracing::warn!(error = %e, "failover: could not settle the attempt record");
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
    exclude: &[String],
) -> Outcome {
    if !chat.driver_turn || chat.from_ask {
        return decline("failover is permitted only during a Drive turn");
    }
    let current = db.with_conn(|c| registry::get(c, &row.id));
    let Ok(Some(current)) = current else {
        return decline("the session is gone");
    };
    if current.owner_thread.as_deref() == Some(chat.thread.as_str())
        && let Some(moved) = already_moved(db, &current)
    {
        return Outcome::AlreadyMoved(moved);
    }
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
    attempt_with_exclude(db, cfg, &current, &failure, host, exclude).await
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

/// Whether a move of `id` is running in this process right now. Per process only: another daemon
/// on the same vault does not show here, so a `started` row it owns can look interrupted.
pub fn in_flight(id: &str) -> bool {
    #[cfg(test)]
    let id = &format!("{:?}:{id}", std::thread::current().id());
    IN_FLIGHT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|h| h == id)
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        let mut held = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        held.retain(|h| h != &self.0);
    }
}

/// The agent on `host` that an earlier try started for the attempt with this `nonce`, on any lane
/// (`hs-<lane>-<nonce>`), if its process still runs.
fn live_replacement(
    host: &dyn HostBackend,
    nonce: &str,
) -> Result<Option<String>, crate::agent_host::AgentHostError> {
    let tail = format!("-{nonce}");
    Ok(host
        .agents()?
        .into_iter()
        .filter(|a| !a.exited)
        .filter_map(|a| a.name)
        .find(|n| n.starts_with("hs-") && n.ends_with(&tail)))
}

async fn try_attempt(
    db: &Arc<Database>,
    cfg: &HqConfig,
    row: &HarnessSessionRow,
    failure: &Failure,
    host: Host,
    exclude: &[String],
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
    // A session that was already moved is not moved again from a stale copy of its row.
    let id = row.id.clone();
    if let Some((moved, _)) = db
        .with_conn(move |c| registry::latest_event_of(c, &id, &[EVENT_TO]))
        .ok()
        .flatten()
    {
        let to = moved
            .detail
            .as_deref()
            .and_then(|d| serde_json::from_str::<Value>(d).ok())
            .and_then(|v| v["to"].as_str().map(str::to_string));
        settle(db, &row.id, failover_attempts::MOVED, to.as_deref(), None);
        return Ok(decline("this session was already moved to another lane"));
    }
    // A move cut off earlier may have started its replacement before it was dropped: that session
    // is the move. Starting another beside it is what this record exists to prevent.
    let nonce = failover_attempts::nonce_for(&row.id);
    let landed = {
        let nonce = nonce.clone();
        db.with_conn(move |c| failover_attempts::landed_replacement(c, &nonce))?
    };
    if let Some(new_id) = landed {
        let to = db
            .with_conn(|c| registry::get(c, &new_id))?
            .map_or_else(|| "another lane".to_string(), |r| r.harness);
        let id = row.id.clone();
        let checkout = db.with_conn(move |c| hq_db::session_checkouts::get(c, &id))?;
        let routing = json!({
            "harness": to,
            "reason": "adopted a replacement an earlier try started before it was cut off",
            "skipped": [],
        });
        return finish_move(db, &row, failure, &new_id, &to, checkout.as_ref(), routing);
    }
    // A retry of a move whose launch was cut off: that launch may be in its window still (its pane
    // is up and its row not yet written), on any lane. Starting beside it would double the work.
    let retry = {
        let id = row.id.clone();
        db.with_conn(move |c| failover_attempts::get(c, &id))?
            .is_some_and(|a| a.status == failover_attempts::STARTED)
    };
    if retry {
        let (host2, nonce2) = (host.clone(), nonce.clone());
        match agent_host::blocking(move || live_replacement(&*host2, &nonce2)).await? {
            Ok(None) => {}
            Ok(Some(name)) => {
                return Ok(Outcome::Pending(format!(
                    "a replacement ({name}) from an earlier try is still starting"
                )));
            }
            Err(e) => {
                return Ok(Outcome::Pending(format!(
                    "HQ could not tell whether an earlier try already started a replacement ({e})"
                )));
            }
        }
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
            // A retry of a stopped or exited source: the first try saw nothing changed before it
            // stopped the session, and a stopped session changes nothing since. Its folder may be
            // unreadable now (worktree gone, pane closed), which is not a reason to leave the work.
            Work::Unknown(_) if retry && row.status != registry::STATUS_RUNNING => {}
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
    let tried: Vec<String> = chain.iter().map(|r| canonical_lane(&r.harness)).collect();
    let ctx = {
        let (db2, cfg2) = (db.clone(), cfg.clone());
        // As heavy as it was when it was first started: a large piece of work is not handed to a
        // lane trusted only with errands because the first one could not sign in.
        let work = weight::assess(&Signals {
            purpose: Some(purpose),
            brief_chars: brief.chars().count(),
            ..Default::default()
        });
        agent_host::blocking(move || {
            Context::load(&db2, purpose).with_work(&cfg2.agent_host, &work)
        })
        .await?
    };
    // What the work was started under, kept on the replacement: a delegated worker stays inside
    // the lanes its team allows, a reviewer keeps avoiding the agents of the sessions it watches,
    // and an explicit model is not dropped.
    let allowed = delegation_allowed(db, cfg, &row);
    let observed = {
        let id = row.id.clone();
        db.with_conn(move |c| registry::observed_by(c, &id))?
    };
    let avoid: Vec<String> = observed
        .iter()
        .filter_map(|id| db.with_conn(|c| registry::get(c, id)).ok().flatten())
        .map(|r| r.harness)
        .collect();
    let model = row.model.clone();
    let lanes: Vec<Lane> = {
        let (db2, cfg2, host2, ctx2) = (db.clone(), cfg.clone(), host.clone(), ctx.clone());
        let allowed2 = allowed.clone();
        agent_host::blocking(move || {
            lanes_for_with(&db2, &cfg2, &*host2, purpose, allowed2.as_deref(), &ctx2)
        })
        .await?
    };
    let excluded: Vec<String> = exclude.iter().map(|e| canonical_lane(e)).collect();
    // Lanes taken out before routing looks: the work already failed there, or the caller asked
    // for them to be left out. Narrowing only; nothing here can add or prefer a lane, and a
    // caller cannot exclude every other healthy lane to pin the one remaining lane.
    let mut rejected: Vec<(String, String)> = Vec::new();
    let mut usable: Vec<Lane> = Vec::new();
    let mut healthy_before_exclude = 0usize;
    let mut healthy_after_exclude = 0usize;
    for lane in &lanes {
        let canon = canonical_lane(&lane.name);
        if tried.contains(&canon) {
            rejected.push((lane.name.clone(), "the work already failed there".into()));
        } else {
            let is_healthy = lane.unusable.is_none();
            if is_healthy {
                healthy_before_exclude += 1;
            }
            if excluded.contains(&canon) {
                rejected.push((lane.name.clone(), "left out by the caller".into()));
            } else {
                if is_healthy {
                    healthy_after_exclude += 1;
                }
                usable.push(lane.clone());
            }
        }
    }
    if healthy_before_exclude >= 2 && healthy_after_exclude == 1 {
        return Ok(decline(
            "exclude cannot narrow multiple healthy lanes down to a single forced lane",
        ));
    }
    let Some(choice) = pick_with(&usable, cfg.agent_host.routing.spread(), &avoid, &ctx) else {
        let mut why: Vec<String> = usable
            .iter()
            .map(|l| {
                format!(
                    "{} ({})",
                    l.name,
                    l.unusable.as_deref().unwrap_or("unusable")
                )
            })
            .collect();
        why.extend(
            rejected
                .iter()
                .filter(|(_, w)| w.starts_with("left out"))
                .map(|(l, w)| format!("{l} ({w})")),
        );
        let mut all = rejected.clone();
        all.extend(
            usable
                .iter()
                .map(|l| (l.name.clone(), l.unusable.clone().unwrap_or_default())),
        );
        return Ok(Outcome::NoLane {
            why: match why.is_empty() {
                true => "no other lane is in the routing order".to_string(),
                false => format!("no other lane can take it: {}", why.join(", ")),
            },
            routing: routing_json(None, None, &all),
        });
    };
    let choice = Choice {
        skipped: choice
            .skipped
            .iter()
            .cloned()
            .chain(rejected.iter().cloned())
            .collect(),
        ..choice
    };
    // The lanes to try, best first. One that cannot run the model the work was asked to use is not
    // eligible: the model is kept, never dropped quietly.
    let mut eligible: Vec<String> = Vec::new();
    let mut refused: Vec<(String, String)> = Vec::new();
    for lane in std::iter::once(&choice.harness).chain(choice.then.iter()) {
        match super::spec::resolve(lane).and_then(|h| h.with_model(model.as_deref())) {
            Ok(_) => eligible.push(lane.clone()),
            Err(_) => refused.push((lane.clone(), "it cannot run the model asked for".into())),
        }
    }
    let now = chrono::Utc::now().timestamp();
    // Everything that can say no is asked before the failed session is stopped, so a refusal
    // leaves the work where it is and running.
    if let Some(task) = row.mission_id.as_deref()
        && let Ok(task) = db.with_conn(|c| super::mission::resolve_task(c, task))
        && let Err(e) = super::grant_guard::check_spawn_replacing(
            db,
            &task,
            purpose == Purpose::Code,
            now,
            Some(&row.id),
        )
    {
        return Ok(Outcome::NoLane {
            why: e.to_string(),
            routing: routing_json(Some(&choice), None, &refused),
        });
    }
    // The failed session is about to stop, so it does not count against the live limit.
    let mut limits = cfg.agent_host.spawn_limits.clone();
    if row.status == registry::STATUS_RUNNING && row.parent_session_id.is_none() {
        limits.max_live_sessions = limits.max_live_sessions.saturating_add(1);
    }
    let mut first_slot: Option<(usize, Reservation)> = None;
    for (at, lane) in eligible.iter().enumerate() {
        match reserve(db, &limits, &cfg.budgets, lane, now) {
            Ok(slot) => {
                first_slot = Some((at, slot));
                break;
            }
            Err(e) => {
                let reason = limit_reason(&e.to_string())
                    .unwrap_or("it could not reserve a slot")
                    .to_string();
                refused.push((lane.clone(), reason));
            }
        }
    }
    let Some((first_at, first_slot)) = first_slot else {
        let why: Vec<String> = refused.iter().map(|(l, w)| format!("{l} ({w})")).collect();
        return Ok(Outcome::NoLane {
            why: match why.is_empty() {
                true => "no other lane could take it".to_string(),
                false => format!("no other lane could take it: {}", why.join(", ")),
            },
            routing: routing_json(Some(&choice), None, &refused),
        });
    };

    // Written before the failed session is stopped or anything is started: if this future is
    // dropped from here on (the supervisor's sweep timeout), the next sweep finds the row.
    let began = {
        let (id, text, now) = (
            row.id.clone(),
            failure.to_json(),
            chrono::Utc::now().timestamp(),
        );
        db.with_conn(move |c| failover_attempts::begin(c, &id, &text, now))?
    };
    if began.status == failover_attempts::MOVED {
        return Ok(decline("this session was already moved to another lane"));
    }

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
                super::control::stop_on(&db2, &host2, &row2, agent, registry::STOP_FAILURE)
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
    });
    let parent = row
        .parent_session_id
        .as_deref()
        .map(|p| (p, row.spawn_depth));
    // The first lane already holds its slot; a later one claims its own, and one the limits
    // refuse is passed over, not rested.
    let held = std::sync::Mutex::new(Some(first_slot));
    let try_lane = |lane: String| {
        let (held, limits, observed, folder, owns, base, policy, brief, row, model, nonce) = (
            &held, &limits, &observed, &folder, &owns, &base, &policy, &brief, &row, &model, &nonce,
        );
        let (watch, host) = (&watch, &host);
        async move {
            let slot = match held.lock().unwrap_or_else(|e| e.into_inner()).take() {
                Some(slot) => slot,
                None => match reserve(
                    db,
                    limits,
                    &cfg.budgets,
                    &lane,
                    chrono::Utc::now().timestamp(),
                ) {
                    Ok(slot) => slot,
                    Err(e) => return Try::Skipped(e.to_string()),
                },
            };
            let started = spawn_on_as(
                db,
                host.clone(),
                SpawnRequest {
                    origin: Some(row.origin.as_str()),
                    host: Some(row.host.as_str()),
                    harness: &lane,
                    prompt: Some(brief.as_str()),
                    cwd: Path::new(folder),
                    label: &row.label,
                    mission_id: row.mission_id.as_deref(),
                    watch: *watch,
                    parent,
                    goal: GoalText {
                        goal: row.goal.as_deref(),
                        done_criteria: row.done_criteria.as_deref(),
                    },
                    purpose: Some(purpose),
                    observe: observed,
                    model: model.as_deref(),
                    worktree: base.clone(),
                    owns,
                    policy: policy.as_deref(),
                },
                Some(nonce.as_str()),
            )
            .await;
            drop(slot);
            Try::from(started)
        }
    };
    let walk = fall_through(
        db,
        host.name(),
        true,
        eligible[first_at..].to_vec(),
        try_lane,
    )
    .await;
    let mut passed_over = refused;
    // What a failed start printed is not copied: every reason is mapped to fixed words so raw
    // CLI or stderr text is never persisted or echoed.
    let start_words = |e: &anyhow::Error| {
        if super::brain_guard::is_refusal(e) {
            return "it draws on the subscription HQ's own brain runs on".to_string();
        }
        let text = e.to_string();
        match super::fallback::unavailable_kind(&text) {
            Some(kind) => kind.words().to_string(),
            None => limit_reason(&text)
                .unwrap_or("it could not be started")
                .to_string(),
        }
    };
    passed_over.extend(
        walk.passed_over
            .iter()
            .map(|(l, e)| (l.clone(), start_words(e))),
    );
    if let Some((lane, e)) = &walk.stopped {
        passed_over.push((lane.clone(), start_words(e)));
    }
    let Some((lane, report)) = walk.started else {
        // The failed session is stopped and nothing took over. Say so where the owner looks, in
        // fixed words (never what a screen or an error printed), instead of leaving the work
        // with no session and no record.
        let lanes: Vec<String> = passed_over.iter().map(|(l, _)| l.clone()).collect();
        let routing = routing_json(Some(&choice), None, &passed_over);
        return Ok(stranded(db, &row, failure, &lanes, &passed_over, routing));
    };
    let routing = routing_json(Some(&choice), Some(&lane), &passed_over);
    let choice = Choice {
        harness: lane,
        ..choice
    };
    let new_id = report["session_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if new_id.is_empty() {
        return Ok(decline("the new session did not report an id"));
    }
    finish_move(
        db,
        &row,
        failure,
        &new_id,
        &choice.harness,
        checkout.as_ref(),
        routing,
    )
}

/// The replacement `new_id` is running: hand it the failed session's checkout, write the move on
/// both sessions and the task, wake the chat, and close the attempt record. No await in here, and
/// every write is one transaction: a failure part way leaves nothing half done and the attempt
/// still open, so a later pass adopts the replacement and writes the move again.
fn finish_move(
    db: &Arc<Database>,
    row: &HarnessSessionRow,
    failure: &Failure,
    new_id: &str,
    to_harness: &str,
    checkout: Option<&hq_db::session_checkouts::Checkout>,
    routing: Value,
) -> Result<Outcome> {
    let moves = lineage(db, row).len();
    let from_detail = json!({
        "from": row.id,
        "harness_from": row.harness,
        "kind": failure.kind.as_str(),
        "cause": failure.keychain.then_some(CAUSE_KEYCHAIN),
        "line": failure.line,
        "attempt": moves,
        "routing": routing,
    })
    .to_string();
    let to_detail = json!({
        "to": new_id,
        "harness_to": to_harness,
        "kind": failure.kind.as_str(),
        "cause": failure.keychain.then_some(CAUSE_KEYCHAIN),
        "routing": routing,
    })
    .to_string();
    let reason = routing["reason"]
        .as_str()
        .unwrap_or("adopted a replacement an earlier try started");
    let comment = format!(
        "HQ moved this work from {} to {} because {} before it changed anything. Session `{}` took over; nothing was asked of the owner. Routing: {} ({}). Passed over: {}.",
        row.harness,
        to_harness,
        failure.words(),
        new_id,
        to_harness,
        reason,
        skipped_words(&routing)
    );
    let (old_id, task, new2) = (row.id.clone(), row.mission_id.clone(), new_id.to_string());
    let moved_checkout = checkout.filter(|c| c.worktree.is_some()).cloned();
    let now = chrono::Utc::now().timestamp();
    db.with_conn(move |conn| {
        hq_db::write_tx::atomically(conn, "failover_finish_move", || {
            if let Some(c) = &moved_checkout {
                hq_db::session_checkouts::record(
                    conn,
                    &hq_db::session_checkouts::NewCheckout {
                        session_id: &new2,
                        folder: &c.folder,
                        worktree: c.worktree.as_deref(),
                        repo: c.repo.as_deref(),
                        branch: c.branch.as_deref(),
                        detached: c.detached.as_deref(),
                        owns: &c.owns,
                        head: c.start_head.as_deref(),
                    },
                )?;
                // Transfer ownership so stopping the old session later cannot remove the
                // replacement's worktree.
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
                )?;
            }
            registry::record_event(conn, &new2, EVENT_FROM, "hq", Some(&from_detail))?;
            registry::record_event(conn, &old_id, EVENT_TO, "hq", Some(&to_detail))?;
            hq_db::goals::move_helper(conn, &old_id, &new2, now)?;
            if let Some(task) = &task {
                hq_db::tasks::add_comment(conn, task, "harness-session", &comment, None)?;
            }
            // The chat hears it as one plain line, never as a turn to steer.
            registry::set_wake(conn, &new2, registry::WAKE_MOVED)?;
            failover_attempts::settle(
                conn,
                &old_id,
                failover_attempts::MOVED,
                Some(&new2),
                None,
                now,
            )?;
            Ok(())
        })
    })?;
    Ok(Outcome::Moved(Moved {
        session: new_id.to_string(),
        harness: to_harness.to_string(),
        from_harness: row.harness.clone(),
        routing,
    }))
}

#[cfg(test)]
mod tests;
