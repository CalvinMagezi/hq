//! "Everything that should be running is running."
//!
//! Checked every quarter hour, without a model, from two things: the record each background job
//! leaves as it runs (`hq_db::daemon_jobs`) and what the daemon finds when it looks at HQ's other
//! parts (the chat relays, the search watcher, the embedder, the backup). A job that keeps failing
//! or has stopped running, and a part that is down, are told once each, after they have stayed that
//! way for half an hour, in at most one notice a day. Nothing is repaired.
//!
//! What is only not set up is never told: [`view`] lists it, so chat can say what HQ is lacking.
//!
//! The scheduler cannot report its own death, so [`scheduler_silent`] is read from outside it: by
//! the web server's own timer and by whoever calls `diagnose`.

use std::collections::HashSet;

use anyhow::Result;
use hq_core::types::{SELF_WATCH_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use hq_db::daemon_jobs::{self, Job, SCHEDULER};
use hq_db::kept::{self, Off};
use hq_db::self_watch;
use serde_json::{Value, json};

const RESULT: &str = "all_running";
const STATEMENT: &str = "Everything that should be running is running";
const ITEM_PREFIX: &str = "running:";
const SCHEDULER_KEY: &str = "running:scheduler";

/// A job that fails run after run.
const FAILING: &str = "failing";
/// A job that has not run when it should have.
const STOPPED: &str = "stopped";
/// A part that is down.
const DOWN: &str = "down";
/// A part that is not set up.
const MISSING: &str = "missing";

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// Wrong for this long before the owner hears: a blip, or a look just after the device woke, says
/// nothing.
const HOLD: i64 = 30 * MINUTE;
const FAILS_NEEDED: i64 = 3;
/// Late by this many of its own intervals, and [`LATE_GRACE`], a job counts as stopped.
const LATE_INTERVALS: i64 = 3;
/// Wider than an hour, the longest a job that waits on the database (reminders) goes between runs.
const LATE_GRACE: i64 = 2 * HOUR;
/// The scheduler writes that it is alive every ten minutes; this long without is not a late write.
const SILENT_AFTER: i64 = 35 * MINUTE;
const MAX_ERROR: usize = 100;
const LINES: usize = 4;

/// Jobs that read text from outside HQ: their errors may quote it, so none is repeated.
const READS_OUTSIDE: &[&str] = &[
    "calendar-pull",
    "desk-waits",
    "email-poll",
    "host-builds",
    "host-jobs",
    "inbox-triage",
    "link-capture",
    "meet-captions",
    "meeting-notes",
    "night-tests",
    "outside-work",
    "pr-watch",
    "session-supervisor",
    "stack-dispatch",
    "verify-audit",
    "verify-dispatch",
    "watchers",
];

/// A part of HQ as the daemon found it. The words must stay the same while the trouble does (no
/// ages, no counts), or it is taken for a new one each time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Working,
    Down(String),
    NotSetUp(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: &'static str,
    pub state: State,
}

fn plain(job: &str) -> String {
    job.replace('-', " ")
}

fn span(secs: i64) -> String {
    let (n, unit) = match secs {
        s if s >= 2 * DAY => (s / DAY, "days"),
        s if s >= 2 * HOUR => (s / HOUR, "hours"),
        s => (s.max(0) / MINUTE, "minutes"),
    };
    format!("{n} {unit}")
}

fn failing(job: &Job) -> bool {
    // A daily or weekly job has no second chance for a long while, so one failure is worth saying.
    job.failures >= FAILS_NEEDED || (job.failures > 0 && job.interval_secs >= DAY)
}

fn stopped(job: &Job, now: i64) -> bool {
    let since = job.last_run_at.unwrap_or(job.seen_at);
    now - since > job.interval_secs * LATE_INTERVALS + LATE_GRACE
}

/// The error a job may be shown with: none for one that reads outside text, and otherwise its
/// words with paths, ids and quoted values taken out.
fn shown_error(job: &Job) -> Option<String> {
    if READS_OUTSIDE.contains(&job.name.as_str()) {
        return None;
    }
    let error = job.last_error.as_deref()?;
    let words = hq_db::tool_failures::signature(&super::release::without_quoted(error));
    let words: String = words
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_ERROR)
        .collect();
    (!words.is_empty()).then_some(words)
}

fn job_line(job: &Job, aspect: &str, now: i64) -> String {
    let name = plain(&job.name);
    if aspect == STOPPED {
        let since = job.last_run_at.unwrap_or(job.seen_at);
        return format!(
            "The background job \"{name}\" has not run for {}.",
            span(now - since)
        );
    }
    // No count: a job that keeps failing is only written down now and then.
    let since = span(now - job.failing_since.unwrap_or(now));
    if job.failures == 1 {
        return format!("The background job \"{name}\" failed when it last ran, {since} ago.");
    }
    format!("The background job \"{name}\" has been failing for {since}.")
}

/// One line about one thing that does not hold, or `None` when what it was about is gone.
fn line(off: &Off, jobs: &[Job], now: i64) -> Option<String> {
    let (kind, name) = off.subject.split_once(':')?;
    match kind {
        "job" => jobs
            .iter()
            .find(|j| j.name == name)
            .map(|j| job_line(j, &off.aspect, now)),
        _ => Some(off.mark.clone()),
    }
}

/// What does not hold right now: (subject, aspect, mark).
fn found(jobs: &[Job], parts: &[Part], now: i64) -> Vec<(String, &'static str, String)> {
    let mut out = Vec::new();
    for job in jobs.iter().filter(|j| j.name != SCHEDULER) {
        let subject = format!("job:{}", job.name);
        if stopped(job, now) {
            out.push((subject, STOPPED, STOPPED.to_string()));
        } else if failing(job) {
            out.push((subject, FAILING, FAILING.to_string()));
        }
    }
    for part in parts {
        let subject = format!("part:{}", part.name);
        match &part.state {
            State::Working => {}
            State::Down(why) => out.push((subject, DOWN, why.clone())),
            State::NotSetUp(what) => out.push((subject, MISSING, what.clone())),
        }
    }
    out
}

fn told_key(off: &Off) -> String {
    format!("{ITEM_PREFIX}{}:{}", off.aspect, off.subject)
}

/// One notice about everything long enough wrong and not yet told, at most one a day.
fn tell(db: &Database, jobs: &[Job], now: i64) -> Result<()> {
    let mut untold = Vec::new();
    for off in kept::list(db, RESULT)? {
        if off.aspect != MISSING
            && now - off.since >= HOLD
            && self_watch::told_at(db, &told_key(&off))?.is_none()
        {
            untold.push(off);
        }
    }
    let Some(first) = untold.first() else {
        return Ok(());
    };
    if self_watch::last_told(db, ITEM_PREFIX)?.is_some_and(|at| now - at < DAY) {
        return Ok(());
    }
    let mut body: Vec<String> = untold
        .iter()
        .filter_map(|off| line(off, jobs, now))
        .take(LINES)
        .collect();
    if untold.len() > LINES {
        body.push(format!("And {} more.", untold.len() - LINES));
    }
    body.push(
        "Nothing was changed. Ask \"what is wrong with HQ?\" in chat for the details.".into(),
    );
    let title = if untold.len() == 1 {
        "A part of HQ is not working".to_string()
    } else {
        format!("{} parts of HQ are not working", untold.len())
    };
    let key = format!("{}:{}", told_key(first), now / DAY);
    let item = ValueItem::new(SELF_WATCH_SOURCE, ValueKind::Fyi, title, body.join("\n"))
        .with_dedup_key(key.clone());
    hq_db::value_items::emit(db, &item)?;
    // Held back by the daily budget: said at a later pass.
    if self_watch::item_raised(db, SELF_WATCH_SOURCE, &key)? {
        for off in untold {
            self_watch::note_told(db, &told_key(&off), now)?;
        }
    }
    Ok(())
}

/// One pass: what is not running now, then the notice.
pub fn pass(db: &Database, parts: &[Part], now: i64) -> Result<()> {
    let jobs = daemon_jobs::list(db)?;
    let found = found(&jobs, parts, now);
    let current: HashSet<(&str, &str)> = found
        .iter()
        .map(|(subject, aspect, _)| (subject.as_str(), *aspect))
        .collect();
    for off in kept::list(db, RESULT)? {
        if !current.contains(&(off.subject.as_str(), off.aspect.as_str())) {
            kept::note_holds(db, RESULT, &off.subject, &off.aspect)?;
            self_watch::forget_told(db, &told_key(&off))?;
        }
    }
    // A notice may name several things, so it is taken back only when all of them came right.
    if found.iter().all(|(_, aspect, _)| *aspect == MISSING) {
        self_watch::expire_items(db, SELF_WATCH_SOURCE, ITEM_PREFIX, now)?;
    }
    for (subject, aspect, mark) in &found {
        kept::note_off(db, RESULT, subject, aspect, mark, None, now)?;
    }
    kept::note_checked(db, RESULT, now)?;
    tell(db, &jobs, now)
}

/// Minutes since the scheduler last said it was alive, when that is too long. `None` while it is
/// alive, and for an HQ whose daemon never ran here.
pub fn scheduler_silent(db: &Database, now: i64) -> Option<i64> {
    let jobs = daemon_jobs::list(db).ok()?;
    let seen = jobs.iter().find(|j| j.name == SCHEDULER)?.last_run_at?;
    (now - seen > SILENT_AFTER).then(|| (now - seen) / MINUTE)
}

/// Says that the background work stopped, once a day. Called from outside the scheduler.
pub fn tell_scheduler_stopped(db: &Database, now: i64) -> Result<()> {
    let item = ValueItem::new(
        SELF_WATCH_SOURCE,
        ValueKind::Fyi,
        "HQ's background work has stopped",
        "Reminders, watches, helper checks and other jobs are not running. Restarting HQ starts \
         them again."
            .to_string(),
    )
    .with_dedup_key(format!("{SCHEDULER_KEY}:{}", now / DAY));
    hq_db::value_items::emit(db, &item)
}

/// The result as it stands: `None` before the first check.
pub fn view(db: &Database, now: i64) -> Option<Value> {
    let checked = kept::checked_at(db, RESULT).ok()??;
    let jobs = daemon_jobs::list(db).ok()?;
    let mut not_running = Vec::new();
    let mut not_set_up = Vec::new();
    for off in kept::list(db, RESULT).ok()? {
        let Some(problem) = line(&off, &jobs, now) else {
            continue;
        };
        if off.aspect == MISSING {
            not_set_up.push(problem);
            continue;
        }
        let mut row =
            json!({ "problem": problem, "for_minutes": (now - off.since).max(0) / MINUTE });
        let error = off
            .subject
            .strip_prefix("job:")
            .and_then(|name| jobs.iter().find(|j| j.name == name))
            .filter(|_| off.aspect == FAILING)
            .and_then(shown_error);
        if let Some(error) = error {
            row["error"] = json!(error);
        }
        not_running.push(row);
    }
    if let Some(minutes) = scheduler_silent(db, now) {
        not_running = vec![json!({
            "problem": "HQ's background work has stopped: no job is running.",
            "for_minutes": minutes,
        })];
    }
    Some(json!({
        "result": STATEMENT,
        "holds": (now - checked <= HOUR || !not_running.is_empty()).then_some(not_running.is_empty()),
        "checked_minutes_ago": (now - checked).max(0) / MINUTE,
        "not_running": not_running,
        "not_set_up": not_set_up,
    }))
}

/// Every background job and how it last went.
pub fn jobs(db: &Database, now: i64) -> Result<Vec<Value>> {
    let ago = |at: Option<i64>| at.map(|at| (now - at).max(0) / MINUTE);
    Ok(daemon_jobs::list(db)?
        .iter()
        .filter(|j| j.name != SCHEDULER)
        .map(|j| {
            let mut row = json!({
                "job": j.name,
                "every_minutes": j.interval_secs / MINUTE,
                "last_ran_minutes_ago": ago(j.last_run_at),
                "last_worked_minutes_ago": ago(j.last_ok_at),
            });
            if j.failures > 0 {
                row["failing_for_minutes"] = json!(ago(j.failing_since));
                if let Some(error) = shown_error(j) {
                    row["error"] = json!(error);
                }
            }
            if j.skipped.is_some() {
                row["nothing_to_do"] = json!(true);
            }
            row
        })
        .collect())
}

#[cfg(test)]
mod tests;
