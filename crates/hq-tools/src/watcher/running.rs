//! Everything HQ is waiting on or running by itself, as one list: watches, pull request checks,
//! routines and the timed watches of a Telegram or Discord chat. The Work screen shows it and
//! `watcher` list answers "what are you watching" from it, so both say the same.

use anyhow::Result;
use hq_core::watch::Spec;
use hq_db::{Database, background_turns, pr_watches, routines, watches};
use serde::Serialize;

use crate::reminders::fire::when_words;
use crate::routines::schedule::Schedule;

pub const WATCH: &str = "watch";
pub const PULL_REQUESTS: &str = "pull_requests";
pub const ROUTINE: &str = "routine";
pub const CHAT_WATCH: &str = "chat_watch";

const MAX_TITLE: usize = 80;

/// One thing running in the background.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Running {
    pub source: &'static str,
    pub id: String,
    pub title: String,
    /// What it waits for, or when it runs.
    pub about: String,
    /// Minutes between looks, where HQ looks on a clock.
    pub every_minutes: Option<i64>,
    /// When it last found what it waits for, or last ran.
    pub last: Option<String>,
    /// When it ends by itself.
    pub until: Option<String>,
    /// Why it cannot be checked, or what it needs from the owner.
    pub problem: Option<String>,
}

fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > MAX_TITLE {
        format!("{}…", line.chars().take(MAX_TITLE - 1).collect::<String>())
    } else {
        line
    }
}

/// Everything running now, watches first.
pub fn running(db: &Database, now: i64) -> Result<Vec<Running>> {
    let tz = hq_db::owner_prefs::timezone(db).unwrap_or(chrono_tz::UTC);
    let time = |t: i64| when_words(t, now, tz);
    let mut out = Vec::new();
    for w in watches::open(db)? {
        let spec: Option<Spec> = serde_json::from_str(&w.spec).ok();
        let problem = if w.status == watches::WAITING_PHONE {
            Some("Not on yet: turn it on in the phone's Watches settings".to_string())
        } else {
            w.failing_since.and(w.last_error.clone())
        };
        out.push(Running {
            source: WATCH,
            about: spec.as_ref().map(Spec::describe).unwrap_or_default(),
            every_minutes: (w.every_secs > 0).then_some(w.every_secs / 60),
            last: w.last_fired_at.map(time),
            until: Some(time(w.expires_at)),
            problem,
            id: w.id,
            title: w.title,
        });
    }
    for w in pr_watches::watching(db)? {
        let prs = w
            .prs
            .iter()
            .map(|p| format!("{}#{}", p.repo, p.number))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(Running {
            source: PULL_REQUESTS,
            title: "Pull request checks".to_string(),
            about: one_line(&prs),
            every_minutes: None,
            last: None,
            until: Some(time(w.expires_at)),
            problem: w.unreadable_since.and(w.last_error.clone()),
            id: w.id,
        });
    }
    for r in routines::list_active(db)? {
        out.push(Running {
            source: ROUTINE,
            about: Schedule::parse(&r.schedule)
                .map(|s| s.describe())
                .unwrap_or_default(),
            every_minutes: None,
            last: r.last_run_at.map(time),
            until: r.expires_at.map(time),
            problem: None,
            id: r.id,
            title: r.title,
        });
    }
    let turns = db.with_conn(background_turns::list_running)?;
    for row in turns
        .into_iter()
        .filter(|r| r.kind == background_turns::KIND_WATCH)
    {
        out.push(Running {
            source: CHAT_WATCH,
            title: one_line(&row.prompt),
            about: format!("asked in {}", row.platform),
            every_minutes: row.watch_interval_secs.map(|s| s / 60),
            last: row.watch_last_fired.map(time),
            until: row.watch_until.map(time),
            problem: None,
            id: row.id,
        });
    }
    Ok(out)
}

/// Stops one of [`running`]. A routine is paused, so it can be brought back. False when nothing
/// running has that id.
pub fn stop(db: &Database, source: &str, id: &str, now: i64) -> Result<bool> {
    if !running(db, now)?
        .iter()
        .any(|r| r.source == source && r.id == id)
    {
        return Ok(false);
    }
    match source {
        WATCH => watches::cancel(db, id, now),
        PULL_REQUESTS => pr_watches::end(db, id, pr_watches::CANCELLED, now),
        ROUTINE => routines::pause(db, id, now).map(|()| true),
        CHAT_WATCH => db
            .with_conn(|c| background_turns::mark_cancelled(c, id, now))
            .map(|()| true),
        _ => Ok(false),
    }
}
