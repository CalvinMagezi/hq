//! Leaves the record of each job's runs that `hq_tools::kept::running` reads. A record that cannot
//! be written is logged and never stops a job.

use anyhow::Result;
use hq_db::Database;
use hq_db::daemon_jobs::{self, Ran, SCHEDULER};

use super::{DaemonTask, TaskUnconfigured};

/// Work that runs inside another task's tick and handles its own failure: (name, the task).
const SIDE_JOBS: &[(&str, &str)] = &[
    ("awake-holds", "session-supervisor"),
    ("desk-waits", "session-supervisor"),
    ("host-builds", "lane-quotas"),
    ("host-jobs", "session-supervisor"),
    ("pr-watch", "session-supervisor"),
];
/// How often the scheduler is expected to say it is alive.
const ALIVE_SECS: i64 = daemon_jobs::QUIET_SECS;

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn jobs_of(tasks: &[DaemonTask]) -> Vec<(&'static str, i64)> {
    let mut jobs: Vec<(&'static str, i64)> = tasks
        .iter()
        .map(|t| (t.name, t.interval.as_secs() as i64))
        .collect();
    for (side, parent) in SIDE_JOBS {
        if let Some((_, interval)) = jobs.iter().find(|(name, _)| name == parent).copied() {
            jobs.push((side, interval));
        }
    }
    jobs.push((SCHEDULER, ALIVE_SECS));
    jobs
}

/// Notes which jobs are on the schedule, and that the scheduler is up.
pub(super) fn schedule(db: &Database, tasks: &[DaemonTask]) {
    warn_on(
        daemon_jobs::schedule(db, &jobs_of(tasks), now()),
        "schedule",
    );
    alive(db);
}

pub(super) fn alive(db: &Database) {
    note(db, SCHEDULER, Ran::Ok);
}

pub(super) fn skipped(db: &Database, job: &str, why: &str) {
    note(db, job, Ran::Skipped(why));
}

/// How a scheduled run ended.
pub(super) fn ended(
    db: &Database,
    job: &str,
    outcome: &Result<Result<()>, tokio::time::error::Elapsed>,
) {
    match outcome {
        Err(_) => note(db, job, Ran::Failed("timed out")),
        Ok(Ok(())) => note(db, job, Ran::Ok),
        Ok(Err(e)) => match e.downcast_ref::<TaskUnconfigured>() {
            Some(why) => note(db, job, Ran::Skipped(&why.0)),
            None => note(db, job, Ran::Failed(&format!("{e:#}"))),
        },
    }
}

/// A side job's result, which its parent task does not fail on.
pub(super) fn side<T>(db: &Database, job: &str, result: Result<T>) {
    match result {
        Ok(_) => note(db, job, Ran::Ok),
        Err(e) => {
            tracing::warn!(error = %e, job, "daemon: job failed");
            note(db, job, Ran::Failed(&format!("{e:#}")));
        }
    }
}

fn note(db: &Database, job: &str, how: Ran<'_>) {
    warn_on(daemon_jobs::ran(db, job, how, now()), job);
}

fn warn_on(result: Result<()>, what: &str) {
    if let Err(e) = result {
        tracing::warn!(error = %e, what, "daemon: job record not written");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn side_jobs_are_scheduled_only_with_the_task_they_run_in() {
        let task = |name| DaemonTask::new(name, Duration::from_secs(60), Duration::from_secs(30));
        let names = |tasks: &[DaemonTask]| -> Vec<&str> {
            jobs_of(tasks).into_iter().map(|(n, _)| n).collect()
        };
        assert_eq!(names(&[task("reminders")]), ["reminders", SCHEDULER]);
        let with = names(&[task("session-supervisor")]);
        assert!(
            with.contains(&"pr-watch") && !with.contains(&"host-builds"),
            "{with:?}"
        );
    }
}
