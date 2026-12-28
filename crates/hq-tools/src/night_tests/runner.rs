//! One look, every few minutes: close what finished or was lost, start what is due, and tell the
//! owner about a night that is over.

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hq_core::config::{HqConfig, NightTestsConfig};
use hq_db::Database;
use hq_db::harness_sessions_registry::settle::{done_report, review_verdict_of};
use hq_db::harness_sessions_registry::{self as registry};
use hq_db::night_tests::{self as store, NewRun, Run};
use serde_json::{Value, json};
use std::sync::Arc;

use super::{Kind, brief, plan, report};
use crate::agent_host;
use crate::harness_session::choose::Lane;

/// How long a helper may run before it is stopped.
const MOST_SECONDS: i64 = 3 * 3600;
/// How long after a helper says it is done its verdict is still waited for.
const VERDICT_GRACE_SECONDS: i64 = 15 * 60;
/// How far back a cut-off helper is still looked for, to be stopped when its computer returns.
const LEFTOVER_SECONDS: i64 = 48 * 3600;

/// The computers and helpers, as the runner reaches them. Tests script it.
#[async_trait]
pub trait Fleet: Send + Sync {
    /// The computers HQ knows.
    async fn computers(&self) -> Vec<String>;
    /// The agents on `computer` that could take a helper that must report. An error means it did
    /// not answer.
    async fn lanes(&self, computer: &str) -> Result<Vec<Lane>>;
    /// Starts a helper and returns its session id.
    async fn start(&self, args: Value) -> Result<String>;
    async fn stop(&self, session_id: &str) -> Result<()>;
}

struct HqFleet {
    db: Arc<Database>,
    cfg: HqConfig,
}

#[async_trait]
impl Fleet for HqFleet {
    async fn computers(&self) -> Vec<String> {
        agent_host::blocking(|| {
            agent_host::all_hosts()
                .map(|hosts| hosts.iter().map(|h| h.name().to_string()).collect())
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default()
    }

    async fn lanes(&self, computer: &str) -> Result<Vec<Lane>> {
        crate::harness_session::review_run::review_lanes_on(&self.db, &self.cfg, Some(computer))
            .await
    }

    async fn start(&self, args: Value) -> Result<String> {
        let report = crate::harness_session::tools::start_unwatched(self.db.clone(), args).await?;
        report["session_id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| anyhow!("the start gave no session"))
    }

    async fn stop(&self, session_id: &str) -> Result<()> {
        let (db, id) = (self.db.clone(), session_id.to_string());
        agent_host::blocking(move || crate::harness_session::stop(&db, &id).map(drop)).await?
    }
}

/// The daemon's look. Does nothing until the owner lists a repository, apart from closing and
/// stopping what an earlier night left.
pub async fn pass(db: &Arc<Database>, cfg: &HqConfig) -> Result<()> {
    let fleet = HqFleet {
        db: db.clone(),
        cfg: cfg.clone(),
    };
    pass_with(db, &cfg.night_tests, &fleet, Utc::now()).await
}

pub async fn pass_with(
    db: &Arc<Database>,
    cfg: &NightTestsConfig,
    fleet: &dyn Fleet,
    now: DateTime<Utc>,
) -> Result<()> {
    reconcile(db, cfg, fleet, now.timestamp()).await?;
    let night = plan::night(db, now, cfg.start_hour);
    if night.open && !cfg.repos.is_empty() {
        start_due(db, cfg, fleet, &night.date, now.timestamp()).await?;
    }
    tell(db, &night, now.timestamp())
}

async fn reconcile(
    db: &Arc<Database>,
    cfg: &NightTestsConfig,
    fleet: &dyn Fleet,
    now: i64,
) -> Result<()> {
    for run in store::running(db)? {
        if let Err(e) = look_at(db, cfg, fleet, &run, now).await {
            tracing::warn!(session = %run.session_id, error = %e, "night tests: run not looked at");
        }
    }
    // A helper cut off by a power cut may still be there when its computer returns.
    for run in store::cut_off_since(db, now - LEFTOVER_SECONDS)? {
        let row = db.with_conn(|c| registry::get(c, &run.session_id))?;
        if row.is_some_and(|r| r.status == registry::STATUS_RUNNING)
            && let Err(e) = fleet.stop(&run.session_id).await
        {
            tracing::debug!(session = %run.session_id, error = %e, "night tests: not stopped yet");
        }
    }
    Ok(())
}

async fn look_at(
    db: &Arc<Database>,
    cfg: &NightTestsConfig,
    fleet: &dyn Fleet,
    run: &Run,
    now: i64,
) -> Result<()> {
    let id = run.session_id.as_str();
    // Failover may have moved the work to another agent.
    let moved = db.with_conn(|c| hq_db::failover_attempts::get(c, id))?;
    if let Some(attempt) = &moved {
        if let Some(next) = &attempt.replacement_id {
            return store::move_to(db, run.id, next);
        }
        if attempt.status == "started" && now - attempt.updated_at < VERDICT_GRACE_SECONDS {
            return Ok(());
        }
    }
    let kind = Kind::parse(&run.kind).ok_or_else(|| anyhow!("unknown kind {}", run.kind))?;
    if let Some(verdict) = db.with_conn(|c| review_verdict_of(c, id))? {
        match report::faults(kind, &verdict) {
            Ok(found) => {
                // Filed before the run is closed: a failure here is tried again next time.
                report::file(db, run, kind, &found)?;
                store::finish(db, run.id, store::DONE, found.len() as i64, now)?;
            }
            Err(e) => {
                tracing::warn!(session = id, error = %e, "night tests: unreadable verdict");
                store::finish(db, run.id, store::NO_REPORT, 0, now)?;
            }
        }
        return stop(fleet, id).await;
    }
    if !cfg.repos.contains(&run.repo) {
        stop(fleet, id).await?;
        store::set_note(db, run.id, "stopped, night testing was turned off for it")?;
        return store::finish(db, run.id, store::INTERRUPTED, 0, now);
    }
    let row = db.with_conn(|c| registry::get(c, id))?;
    let gone = row.as_ref().is_none_or(|r| {
        r.status == registry::STATUS_STOPPED || r.status == registry::STATUS_EXITED
    });
    if gone {
        return store::finish(db, run.id, store::NO_REPORT, 0, now);
    }
    if db.with_conn(|c| done_report(c, id))?.is_some() {
        if run
            .done_seen_at
            .is_some_and(|at| now - at >= VERDICT_GRACE_SECONDS)
        {
            stop(fleet, id).await?;
            return store::finish(db, run.id, store::NO_REPORT, 0, now);
        }
        return store::note_done_seen(db, run.id, now);
    }
    if now - run.started_at >= MOST_SECONDS {
        let answers = fleet.lanes(&run.host).await.is_ok();
        stop(fleet, id).await?;
        let state = if answers {
            store::TIMED_OUT
        } else {
            store::INTERRUPTED
        };
        return store::finish(db, run.id, state, 0, now);
    }
    Ok(())
}

/// A stop that fails (the computer is off) is left to the sweep of cut-off helpers.
async fn stop(fleet: &dyn Fleet, session_id: &str) -> Result<()> {
    if let Err(e) = fleet.stop(session_id).await {
        tracing::debug!(session = session_id, error = %e, "night tests: helper not stopped");
    }
    Ok(())
}

/// Starts runs while the night has room, one to a computer at a time.
async fn start_due(
    db: &Arc<Database>,
    cfg: &NightTestsConfig,
    fleet: &dyn Fleet,
    night: &str,
    now: i64,
) -> Result<()> {
    let mut free: Option<(Vec<(String, Lane)>, bool)> = None;
    loop {
        let tonight = store::of_night(db, night)?;
        if !plan::room(&tonight, cfg.runs_per_night) {
            return Ok(());
        }
        let Some((repo, kind)) = plan::next_job(&cfg.repos, &tonight, &store::last_turns(db)?)
        else {
            return Ok(());
        };
        let busy: Vec<String> = store::running(db)?.into_iter().map(|r| r.host).collect();
        // Computers are asked once a look, and only when there is something to start.
        let (lanes, answered) = match &mut free {
            Some(asked) => asked,
            None => free.insert(ask(cfg, fleet, &busy).await),
        };
        lanes.retain(|(host, _)| !busy.contains(host));
        let Some((host, harness)) = plan::pick(lanes, &tonight, cfg.min_allowance_left) else {
            if tonight.is_empty() {
                let why = if *answered {
                    format!(
                        "No coding agent that can report had at least {}% of its allowance left.",
                        cfg.min_allowance_left
                    )
                } else {
                    "No computer answered.".to_string()
                };
                store::set_waiting(db, night, &why)?;
            }
            return Ok(());
        };
        let args = json!({
            "harness": harness,
            "host": host,
            "purpose": "review",
            "policy": "builder",
            "label": format!("night test {} {}", brief::short_name(&repo), kind.id()),
            "prompt": brief::prompt(&repo, kind),
            "goal": format!("Test {repo} ({}) and report.", kind.words()),
            "done_criteria": "A verdict filed with report_review.",
        });
        let started = fleet.start(args).await;
        let (session_id, state, note) = match &started {
            Ok(id) => (id.as_str(), store::RUNNING, String::new()),
            Err(e) => ("", store::FAILED, e.to_string().chars().take(200).collect()),
        };
        store::insert(
            db,
            &NewRun {
                night,
                repo: &repo,
                kind: kind.id(),
                host: &host,
                harness: &harness,
                session_id,
                state,
                note: &note,
            },
            now,
        )?;
        store::set_waiting(db, night, "")?;
    }
}

/// The lanes of every free computer the owner allows, and whether any computer answered.
async fn ask(
    cfg: &NightTestsConfig,
    fleet: &dyn Fleet,
    busy: &[String],
) -> (Vec<(String, Lane)>, bool) {
    let mut found = Vec::new();
    let mut answered = false;
    for computer in fleet.computers().await {
        if busy.contains(&computer)
            || (!cfg.computers.is_empty() && !cfg.computers.contains(&computer))
        {
            continue;
        }
        match fleet.lanes(&computer).await {
            Ok(lanes) => {
                answered = true;
                found.extend(lanes.into_iter().map(|l| (computer.clone(), l)));
            }
            Err(e) => tracing::debug!(computer, error = %e, "night tests: no answer"),
        }
    }
    (found, answered)
}

/// Raises the one item for each night that is over and not yet told.
fn tell(db: &Arc<Database>, current: &plan::Night, now: i64) -> Result<()> {
    for night in store::unreported(db)? {
        if night == current.date && current.open {
            continue;
        }
        let runs = store::of_night(db, &night)?;
        if runs.iter().any(|r| r.state == store::RUNNING) {
            continue;
        }
        if let Some(item) = report::item(&night, &runs, &store::waiting(db, &night)?) {
            hq_db::value_items::emit(db, &item)?;
        }
        store::mark_reported(db, &night, now)?;
    }
    Ok(())
}
