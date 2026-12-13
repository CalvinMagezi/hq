//! `edge-worker-dispatch`: with `github_write.dispatch_tasks` on, the daemon picks up open tasks
//! tagged `edge-task` that name a repository in `github_write.repos`, and has HQ work each one
//! with the `edge-coding-worker` skill, one at a time.

use std::sync::Arc;

use anyhow::{Context, Result};
use hq_core::config::HqConfig;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::ask_requests as asks;
use hq_db::coder_jobs;
use hq_db::tasks as t;
use serde_json::json;

use super::app::{AppClient, Standing, standing};
use crate::ask::AskJob;

/// Tasks carrying this tag are the worker's queue. Its own tag, so tasks that are merely about
/// the worker are never taken for work by it. Scoped connections may not set it
/// ([`refuse_queue_write`]).
pub const DISPATCH_TAG: &str = "edge-task";
/// Marks a queue task the worker dropped. The worker skips it until the owner removes the tag,
/// which no restricted caller can do, so no other key can make it run the same text again.
pub const PARKED_TAG: &str = "edge-task-parked";
/// The built-in skill the work follows; dispatch is off while it is not active.
const WORKER_SKILL: &str = "edge-coding-worker";
/// An assignee that marks a task as HQ's own, beside the unassigned ones.
const HQ_ASSIGNEE: &str = "hq";
const CALLER: &str = "edge-worker";
const STOPPED_WITHOUT_HANDOVER: &str = "HQ's worker stopped without handing the task over";
/// How a job's `blocked_reason` starts while it waits for a raise (see [`wait_for_owner`]).
pub const WAITING_FOR_BUDGET: &str = "waiting for more budget";
const RUN_CUT_OFF: &str = "The last run was cut off, so HQ will try again.";
/// Tries a job gets across restarts and provider errors, so a real fault still reaches the owner.
const MAX_ATTEMPTS: i64 = 4;
/// Added to the wait before each new try after a provider error or a lost network.
const RETRY_STEP_SECS: i64 = 300;
/// The ask scope and mode the worker's asks run under.
const ASK_SCOPE: &str = "full";
const ASK_MODE: &str = "full";
// ponytail: a bounded scan instead of a filtered query; enough for a personal queue.
const QUEUE_DEPTH: usize = 100;
/// Where the owner's inbox items about the worker come from.
const INBOX_SOURCE: &str = "edge-worker-dispatch";
/// The Inbox item that asks for the first task's yes; allowing it gives that yes.
pub const FIRST_TASK_KEY: &str = "edge-worker-dispatch-first-task";

/// Whether `key` is a first-task confirmation card (with or without a `#<task>` suffix).
pub fn is_first_task_key(key: &str) -> bool {
    key == FIRST_TASK_KEY
        || key
            .strip_prefix(FIRST_TASK_KEY)
            .is_some_and(|rest| rest.starts_with('#'))
}
/// The Inbox item that asks the owner to allow one repository: the key ends with its name.
const REPO_KEY_PREFIX: &str = "edge-worker-dispatch-repo:";

/// The repository an allow card is about, when `key` is one. The key ends in `#<task>`, so a
/// card the owner dismissed does not stop a later job on the same repository from asking again.
pub fn repo_of_allow_key(key: &str) -> Option<&str> {
    let rest = key.strip_prefix(REPO_KEY_PREFIX)?;
    let repo = rest.split('#').next().unwrap_or_default();
    (!repo.is_empty()).then_some(repo)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Dispatch is not switched on, or the worker skill is not active here.
    Off,
    /// The worker is already on a task; one runs at a time.
    Busy(String),
    /// Nothing to take.
    Idle,
    /// HQ was asked to work `task`; the reply runs in the chat thread of `ask_id`.
    Started { task: String, ask_id: String },
    /// `task` is next, but the owner has not yet agreed to the first run after connecting.
    AwaitingConfirmation(String),
}

/// One tick, against the App on this device. A tick already running covers this one.
pub async fn dispatch(
    db: Arc<Database>,
    config: &HqConfig,
    runner: crate::ask::RunnerCell,
) -> Result<Outcome> {
    let Ok(_only_one) = TICK.try_lock() else {
        return Ok(Outcome::Idle);
    };
    let app = AppClient::standard()?;
    report_finished(&db);
    dispatch_with(db, config, runner, &app).await
}

/// Starts queued work right away using the same code as a daemon tick, serialized against
/// concurrent ticks by [`TICK`]. If a tick is already running, kicks the sweeper so the new work
/// is picked up as soon as that tick finishes and returns `Outcome::Idle`.
pub async fn start_now(
    db: Arc<Database>,
    config: &HqConfig,
    runner: crate::ask::RunnerCell,
    app: &AppClient,
) -> Result<Outcome> {
    let Ok(_only_one) = TICK.try_lock() else {
        kick();
        return Ok(Outcome::Idle);
    };
    report_finished(&db);
    dispatch_with(db, config, runner, app).await
}

static TICK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static KICK: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Asks for a tick now instead of at the next two-minute one.
pub fn kick() {
    KICK.notify_one();
}

/// Runs a tick whenever [`kick`] is called, so a started or finished job does not wait.
pub fn spawn_kick_listener(db: Arc<Database>) {
    tokio::spawn(async move {
        loop {
            KICK.notified().await;
            let Ok(config) = HqConfig::load() else {
                continue;
            };
            let runner = crate::ask::shared_runner_cell();
            if let Err(e) = dispatch(db.clone(), &config, runner).await {
                tracing::warn!(error = %e, "edge-worker-dispatch: a kicked tick failed");
            }
        }
    });
}

/// The reply working a task right now, if any.
pub(super) fn running_thread(db: &Database, task_id: &str) -> Result<Option<String>> {
    let prefix = format!("{CALLER}:{task_id}:");
    db.with_conn(|c| super::coder::pending_thread(c, &prefix, ASK_SCOPE))
}

/// Tells the chat that started a job how it ended.
fn report_finished(db: &Database) {
    if let Err(e) = db.with_conn(report_finished_in) {
        tracing::warn!(error = %e, "edge-worker-dispatch: telling a chat how a job ended failed");
    }
}

fn report_finished_in(conn: &rusqlite::Connection) -> Result<()> {
    for job in coder_jobs::working_with_origin(conn)? {
        let Some(task) = t::get_task(conn, &job.task_id)? else {
            continue;
        };
        let words = match task.status.as_str() {
            t::STATUS_READY_FOR_REVIEW => {
                let link = pr_link(conn, &task.id).map_or(String::new(), |url| format!(" {url}"));
                format!(
                    "{} is ready for you to review.{link} {}",
                    task.title,
                    spend_words(&job)
                )
            }
            t::STATUS_BLOCKED => format!(
                "{} stopped: {}. {}",
                task.title,
                task.blocked_reason.as_deref().unwrap_or("no reason given"),
                spend_words(&job)
            ),
            _ => continue,
        };
        coder_jobs::finish(conn, &job.task_id)?;
        if let Some(thread) = &job.origin_thread {
            // Stamped with the task so the line groups with the rest of that work (`hq_db::work_stamp`).
            let work = hq_db::work_stamp::resolve(
                conn,
                None,
                Some(&job.task_id),
                hq_db::topics::wire::WorkKind::CoderResult,
            );
            let meta = serde_json::json!({ hq_db::topics::wire::WORK_META_KEY: work });
            hq_db::chat::add_message_with_meta(conn, thread, "assistant", &words, Some(&meta))?;
        }
    }
    Ok(())
}

/// The pull request the worker named in its newest comment that has one.
pub(super) fn pr_link(conn: &rusqlite::Connection, task_id: &str) -> Option<String> {
    let comments = t::list_comments(conn, task_id).ok()?;
    comments.iter().rev().find_map(|c| pr_url_in(&c.body))
}

/// What the job cost, in the words a chat line ends with.
fn spend_words(job: &coder_jobs::Job) -> String {
    format!("It used ${:.2} of ${:.2}.", job.spent_usd, job.budget_usd)
}

/// The repositories the worker may take tasks for. With an App: those the person picked on
/// GitHub (the installation is the allowlist; `github_write.repos` is for running without one).
/// A connection that stopped working allows none, rather than falling back to the config list.
/// Without an App: the config list.
pub fn allowed_repos(config: &HqConfig, app: &AppClient) -> Vec<String> {
    let narrow = &config.github_write.repos;
    let Some(record) = app.store().load() else {
        return narrow.clone();
    };
    if standing(Some(&record)) != Standing::Connected {
        return Vec::new();
    }
    app.repositories()
        .into_iter()
        .filter(|r| r.picked())
        .map(|r| r.repo)
        .collect()
}

/// Whether a queued task would be taken now.
pub fn armed(config: &HqConfig, app: &AppClient) -> bool {
    enabled(config) && !allowed_repos(config, app).is_empty()
}

/// Connecting is consent to the App, not yet to spending on queued work.
fn awaiting_first_confirmation(app: &AppClient) -> bool {
    app.store()
        .load()
        .is_some_and(|record| !record.first_task_confirmed)
}

/// Why a coding job is waiting instead of running right now, or `None` when it is running or
/// finished. One function used by `hq_coder` (`start`, `status`, `list`) and `/api/edge-worker`.
pub fn waiting_on(
    conn: &rusqlite::Connection,
    config: &HqConfig,
    runner: &crate::ask::RunnerCell,
    app: &AppClient,
    task: &t::Task,
    job: Option<&coder_jobs::Job>,
) -> Option<String> {
    if matches!(
        task.status.as_str(),
        t::STATUS_READY_FOR_REVIEW | t::STATUS_COMPLETE
    ) {
        return None;
    }
    let own_prefix = format!("{CALLER}:{}:", task.id);
    if asks::pending_by_external_prefix(conn, ASK_SCOPE, &own_prefix)
        .ok()
        .flatten()
        .is_some()
    {
        return None;
    }
    if parked(task) {
        let why = task
            .blocked_reason
            .as_deref()
            .unwrap_or("remove the edge-task-parked tag to retry");
        return Some(format!("parked: {why}"));
    }
    if task.status == t::STATUS_BLOCKED
        && task
            .blocked_reason
            .as_deref()
            .is_some_and(|r| r.starts_with(WAITING_FOR_BUDGET))
    {
        return task.blocked_reason.clone();
    }
    if let Some(j) = job {
        let ceiling = config.github_write.task_budget_max_usd;
        if j.stop_reason.as_deref() == Some(coder_jobs::STOP_CREDITS) {
            return Some(format!("{WAITING_FOR_BUDGET}: {}", credit_words(j)));
        }
        let cant_raise =
            !config.github_write.budget_autoraise || j.budget_firm || j.budget_usd >= ceiling;
        if j.stop_reason.as_deref() == Some(coder_jobs::STOP_BUDGET)
            || (j.budget_usd > 0.0 && j.spent_usd >= j.budget_usd && cant_raise)
        {
            return Some(format!(
                "{WAITING_FOR_BUDGET}: {}",
                budget_words(j, ceiling)
            ));
        }
    }
    if task.status == t::STATUS_BLOCKED {
        return Some(
            task.blocked_reason
                .clone()
                .unwrap_or_else(|| "blocked".into()),
        );
    }
    if !task.blocked_by.is_empty() {
        return Some(format!("waiting on {}", task.blocked_by.join(", ")));
    }
    if !config.github_write.dispatch_tasks {
        return Some("dispatch is switched off".into());
    }
    if !crate::skill_model::shipped::is_active(WORKER_SKILL) {
        return Some(format!("worker skill {WORKER_SKILL} is not active"));
    }
    if runner.get().is_none() {
        return Some("no chat runner is active in this process".into());
    }
    if let Some(model) = config
        .github_write
        .dispatch_model
        .as_deref()
        .filter(|m| !model_is_declared(config, m))
    {
        return Some(format!(
            "dispatch_model '{model}' is not an enabled backend"
        ));
    }
    if awaiting_first_confirmation(app) {
        return Some("waiting for the first-task Allow card in Inbox".into());
    }
    let allowed = allowed_repos(config, app);
    if !names_a_repo(task, &allowed) {
        let job_repo = job.map(|j| j.repo.as_str()).filter(|r| !r.is_empty());
        let flagged = app.repositories().into_iter().find(|r| {
            !r.picked()
                && job_repo.map_or_else(
                    || names_a_repo(task, std::slice::from_ref(&r.repo)),
                    |jr| r.repo.eq_ignore_ascii_case(jr),
                )
        });
        if let Some(r) = flagged {
            return Some(format!("needs your Allow card in Inbox for {}", r.repo));
        }
        return Some(match job_repo {
            Some(r) => format!("repository {r} is not allowed"),
            None => "repository is not allowed".into(),
        });
    }
    let ttl = i64::try_from(config.tasks.lease_ttl()).unwrap_or(i64::MAX);
    if let Ok(Busy::On(what)) = busy_with(conn, ttl)
        && what != task.display_id
        && !what.starts_with(&own_prefix)
    {
        return Some(format!("busy with {what}"));
    }
    if let Some(j) = job
        && !j.is_due(chrono::Utc::now())
    {
        let when = j.next_check_at.as_deref().unwrap_or("later");
        return Some(format!("not due until {when}"));
    }
    if !task.assignees.iter().all(|a| a == HQ_ASSIGNEE) {
        return Some(format!("assigned to {}", task.assignees.join(", ")));
    }
    None
}

/// One tick: start work on the next task when nothing else is running. Tasks the worker
/// dropped are parked as blocked, with a note in the owner's inbox, so none holds the queue.
/// `runner` is where the reply runs, the web server's chat ([`crate::ask::shared_runner_cell`]).
pub async fn dispatch_with(
    db: Arc<Database>,
    config: &HqConfig,
    runner: crate::ask::RunnerCell,
    app: &AppClient,
) -> Result<Outcome> {
    // Without a web server in this process there is no chat to run the work in.
    let can_ask = runner.get().is_some();
    if !enabled(config) || !can_ask {
        return Ok(Outcome::Off);
    }
    if let Some(model) = config.github_write.dispatch_model.as_deref()
        && !model_is_declared(config, model)
    {
        warn_misconfigured(&db, model);
        anyhow::bail!(
            "github_write.dispatch_model '{model}' names no enabled backend in backends:; nothing was dispatched"
        );
    }
    let ttl = i64::try_from(config.tasks.lease_ttl()).unwrap_or(i64::MAX);
    match db.with_conn(move |c| busy_with(c, ttl))? {
        Busy::On(what) => return Ok(Outcome::Busy(what)),
        Busy::Free {
            dropped,
            cut_off,
            short,
        } => {
            for (task, why) in dropped {
                park(&db, &task, &why)?;
            }
            for task in short {
                match settle_money(&db, config, &task.id)? {
                    Money::Go => db.with_conn(|c| requeue(c, &task, 0))?,
                    Money::Wait(why) => wait_for_owner(&db, &task, &why),
                }
            }
            for (task, wait) in cut_off {
                db.with_conn(|c| requeue(c, &task, wait))?;
            }
        }
    }
    let repos = allowed_repos(config, app);
    let allowed = repos.clone();
    let candidates = db.with_conn(move |c| candidates(c, &allowed))?;
    if let Some(first) = candidates.first()
        && awaiting_first_confirmation(app)
    {
        ask_for_first_confirmation(&db, first, config.github_write.task_budget_usd);
        return Ok(Outcome::AwaitingConfirmation(first.display_id.clone()));
    }
    for task in candidates {
        if !job_is_due(&db, &task)? {
            continue;
        }
        let (job, model, attempt) = match open_job(&db, config, &task, &repos).await? {
            Ok(opened) => opened,
            Err(Refusal::Park(why)) => {
                park(&db, &task, &why)?;
                continue;
            }
            Err(Refusal::Wait(why)) => {
                wait_for_owner(&db, &task, &why);
                continue;
            }
        };
        let ask_id = ask_to_work(db.clone(), runner, &task, model.as_deref(), job, attempt).await?;
        // After the start, so a start that failed does not use up a try.
        let task_id = task.id.clone();
        db.with_conn(move |c| coder_jobs::begin_attempt(c, &task_id))?;
        return Ok(Outcome::Started {
            task: task.display_id,
            ask_id,
        });
    }
    Ok(Outcome::Idle)
}

fn job_is_due(db: &Database, task: &t::Task) -> Result<bool> {
    let job = db.with_conn(|c| coder_jobs::get(c, &task.id))?;
    Ok(job.is_none_or(|j| j.is_due(chrono::Utc::now())))
}

/// Why this task's last run rules out another, if it does: a reply that simply ended without
/// claiming the task, or a job that has been cut off too often.
fn no_more_tries(
    conn: &rusqlite::Connection,
    task: &t::Task,
    job: &coder_jobs::Job,
) -> Result<Option<String>> {
    let version = format!("{CALLER}:{}:{}:", task.id, task.updated_at);
    let Some(ask) = asks::latest_by_external_prefix(conn, ASK_SCOPE, &version)? else {
        return Ok(None);
    };
    if !asks::was_cut_off(ask.error.as_deref()) {
        let reason = ask
            .error
            .unwrap_or_else(|| "it did not claim the task".into());
        return Ok(Some(format!(
            "HQ's worker stopped before starting: {reason}"
        )));
    }
    Ok((job.attempts >= MAX_ATTEMPTS).then(|| out_of_tries(job)))
}

fn out_of_tries(job: &coder_jobs::Job) -> String {
    format!(
        "HQ's worker was cut off {} times, by a restart or a provider error",
        job.attempts
    )
}

/// The job for this task, the model it runs on and the number of this attempt, or why it cannot
/// start.
async fn open_job(
    db: &Arc<Database>,
    config: &HqConfig,
    task: &t::Task,
    repos: &[String],
) -> Result<std::result::Result<(AskJob, Option<String>, i64), Refusal>> {
    let job = db.with_conn(|c| {
        coder_jobs::ensure(
            c,
            &coder_jobs::NewJob {
                task_id: &task.id,
                repo: named_repo(task, repos).unwrap_or_default(),
                budget_usd: config.github_write.task_budget_usd,
                credit_cap: None,
                model: config.github_write.dispatch_model.as_deref(),
                origin_thread: None,
                budget_firm: false,
            },
        )
    })?;
    if let Some(why) = db.with_conn(|c| no_more_tries(c, task, &job))? {
        return Ok(Err(Refusal::Park(why)));
    }
    if job.attempts >= MAX_ATTEMPTS {
        return Ok(Err(Refusal::Park(out_of_tries(&job))));
    }
    let job = match settle_money(db, config, &job.task_id)? {
        Money::Go => db
            .with_conn(|c| coder_jobs::get(c, &task.id))?
            .unwrap_or(job),
        Money::Wait(why) => return Ok(Err(Refusal::Wait(why))),
    };
    if job
        .model
        .as_deref()
        .is_some_and(|m| !model_is_declared(config, m))
    {
        return Ok(Err(Refusal::Park(format!(
            "its model '{}' is not an enabled backend",
            job.model.as_deref().unwrap_or_default()
        ))));
    }
    let credit_ceiling = match credit_ceiling(db, &job).await? {
        Ok(ceiling) => ceiling,
        Err(why) => return Ok(Err(Refusal::Park(why))),
    };
    let attempt = job.attempts + 1;
    let ask_job = AskJob {
        task_id: job.task_id,
        budget_usd: job.budget_usd,
        spent_usd: job.spent_usd,
        credit_ceiling,
    };
    Ok(Ok((ask_job, job.model, attempt)))
}

/// A run that was cut off goes back in the queue, with its dead lease ended so nothing waits on it.
fn requeue(conn: &rusqlite::Connection, task: &t::Task, wait_secs: i64) -> Result<()> {
    t::end_live_leases(conn, &task.id)?;
    let patch = t::TaskPatch {
        status: Some(t::STATUS_TO_DO.into()),
        ..Default::default()
    };
    t::update_task(conn, &task.id, &patch, Some(&task.status))?;
    coder_jobs::requeue(conn, &task.id, wait_secs)?;
    t::add_comment(conn, &task.id, CALLER, RUN_CUT_OFF, None)?;
    Ok(())
}

/// A job with a credit cap needs a starting reading: without one its cap cannot be enforced.
async fn credit_ceiling(
    db: &Arc<Database>,
    job: &coder_jobs::Job,
) -> Result<std::result::Result<Option<f64>, String>> {
    if job.credit_cap.is_none() || job.credit_start.is_some() {
        return Ok(Ok(job.credit_ceiling()));
    }
    let reading = hq_llm::copilot_usage::fetch_quota()
        .await
        .ok()
        .filter(|quota| quota.is_metered())
        .map(|quota| quota.credits_used);
    let Some(used) = reading else {
        return Ok(Err(
            "it has a Copilot credit limit, and HQ could not read the credit counter".into(),
        ));
    };
    db.with_conn(|c| coder_jobs::set_credit_start(c, &job.task_id, used))?;
    Ok(Ok(job.credit_cap.map(|cap| used + cap)))
}

/// Why a task is not started or is stopped: dropped for good, or held for the owner's yes.
enum Refusal {
    /// Dropped: the owner removes the tag to try it again.
    Park(String),
    /// Out of money: it carries on by itself when its budget is raised.
    Wait(String),
}

/// What a job at its limit does next.
enum Money {
    Go,
    Wait(String),
}

fn credit_words(job: &coder_jobs::Job) -> String {
    format!(
        "it reached its limit of {:.0} Copilot credits (${:.2} of ${:.2} estimated spend)",
        job.credit_cap.unwrap_or_default(),
        job.spent_usd,
        job.budget_usd
    )
}

fn budget_words(job: &coder_jobs::Job, ceiling: f64) -> String {
    let who = if job.budget_firm || job.budget_usd >= ceiling {
        if job.budget_firm {
            "the budget you set"
        } else {
            "the most HQ may give a job without you"
        }
    } else {
        "its budget"
    };
    format!(
        "it used ${:.2} of {who} (${:.2})",
        job.spent_usd, job.budget_usd
    )
}

/// A job at its limit. A budget raised since the stop lets it carry on. A budget HQ manages is
/// raised a step (up to the owner's ceiling, `budget_autoraise`) and it carries on. Anything
/// else waits for the owner, who raises it and the same job goes on from its checkpoint; it is
/// never parked, which would need the tag removed by hand.
fn settle_money(db: &Database, config: &HqConfig, task_id: &str) -> Result<Money> {
    let ceiling = config.github_write.task_budget_max_usd;
    let autoraise = config.github_write.budget_autoraise;
    db.with_conn(|c| {
        // Each pass either answers or raises once, so a few cover every ceiling.
        for _ in 0..8 {
            let Some(job) = coder_jobs::get(c, task_id)? else {
                return Ok(Money::Go);
            };
            let out_of_credits = job.stop_reason.as_deref() == Some(coder_jobs::STOP_CREDITS);
            let out_of_money = job.spent_usd >= job.budget_usd;
            if !out_of_credits && !out_of_money {
                if job.stop_reason.is_some() {
                    coder_jobs::clear_stop(c, task_id)?;
                }
                return Ok(Money::Go);
            }
            if out_of_credits {
                return Ok(Money::Wait(credit_words(&job)));
            }
            let raised = autoraise
                .then(|| coder_jobs::raise_managed(c, task_id, ceiling))
                .transpose()?
                .flatten();
            let Some(new) = raised else {
                return Ok(Money::Wait(budget_words(&job, ceiling)));
            };
            coder_jobs::clear_stop(c, task_id)?;
            t::add_comment(
                c,
                task_id,
                CALLER,
                &format!(
                    "HQ raised this job's budget from ${:.2} to ${new:.2} so it could carry on (the most it may reach is ${ceiling:.2}).",
                    job.budget_usd
                ),
                None,
            )?;
        }
        Ok(Money::Wait("it keeps using more than it is given".into()))
    })
}

/// Holds a job that is out of money. Unlike a parked task it keeps no tag: raising its budget
/// (`hq_coder budget`) puts it back in the queue to go on from its checkpoint.
fn wait_for_owner(db: &Database, task: &t::Task, why: &str) {
    let reason = format!("{WAITING_FOR_BUDGET}: {why}");
    let held = db.with_conn(|c| {
        let patch = t::TaskPatch {
            status: Some(t::STATUS_BLOCKED.into()),
            blocked_reason: Some(Some(reason.clone())),
            ..Default::default()
        };
        t::update_task(c, &task.id, &patch, Some(&task.status))?;
        t::end_live_leases(c, &task.id)?;
        t::add_comment(
            c,
            &task.id,
            CALLER,
            &format!("{reason}. Nothing is lost: raise the budget and it carries on from where it stopped."),
            None,
        )?;
        Ok(())
    });
    if let Err(e) = held {
        tracing::warn!(task = %task.display_id, error = %e, "edge-worker-dispatch: could not hold a job for budget");
        return;
    }
    let item = ValueItem::new(
        INBOX_SOURCE,
        ValueKind::ActionNeeded,
        format!("HQ Coder is waiting for budget on {}", task.display_id),
        format!(
            "{}: {why}. Raise its budget and it carries on from where it stopped; nothing is lost.",
            task.title
        ),
    )
    .with_dedup_key(format!(
        "{INBOX_SOURCE}-budget-{}-{}",
        task.id, task.updated_at
    ));
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(error = %e, "edge-worker-dispatch: inbox item failed");
    }
}

/// What the worker is on: a reply still running, or a queue task held under a live lease or
/// moved to in progress by someone else (the owner working it by hand). `Free` lists the tasks
/// the worker itself left in progress with nothing running, which are parked, not waited on, each
/// with the reason. `cut_off` lists those a restart or provider error ended, with how long to
/// wait before trying again.
enum Busy {
    On(String),
    Free {
        dropped: Vec<(t::Task, String)>,
        cut_off: Vec<(t::Task, i64)>,
        /// Ended on its money: raised, or waiting for the owner, never parked.
        short: Vec<t::Task>,
    },
}

/// A restart is over, so the run may go again now. A provider error or lost network needs time,
/// and more of it each try.
fn retry_wait(ask: &asks::AskRow, job: Option<&coder_jobs::Job>) -> i64 {
    if ask.error.as_deref() == Some(asks::RESTART_REASON) {
        return 0;
    }
    job.map_or(0, |j| j.attempts) * RETRY_STEP_SECS
}

fn recently_updated(updated_at: &str, ttl_secs: i64) -> bool {
    let parsed = chrono::DateTime::parse_from_rfc3339(updated_at)
        .map(|ts| ts.with_timezone(&chrono::Utc))
        .ok()
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(updated_at, "%Y-%m-%d %H:%M:%S")
                .ok()
                .map(|dt| dt.and_utc())
        });
    parsed.is_some_and(|ts| chrono::Utc::now().signed_duration_since(ts).num_seconds() < ttl_secs)
}

fn busy_with(conn: &rusqlite::Connection, ttl: i64) -> Result<Busy> {
    let prefix = format!("{CALLER}:");
    if let Some(ask) = asks::pending_by_external_prefix(conn, ASK_SCOPE, &prefix)? {
        return Ok(Busy::On(ask.external_id.unwrap_or(ask.ask_id)));
    }
    let mut dropped = Vec::new();
    let mut cut_off = Vec::new();
    let mut short = Vec::new();
    for task in queue(conn, t::STATUS_IN_PROGRESS)? {
        let latest =
            asks::latest_by_external_prefix(conn, ASK_SCOPE, &format!("{CALLER}:{}:", task.id))?;
        let Some(latest) = latest else {
            if t::live_lease(conn, &task.id, ttl)?.is_some()
                || recently_updated(&task.updated_at, ttl)
            {
                return Ok(Busy::On(task.display_id));
            }
            continue;
        };
        let job = coder_jobs::get(conn, &task.id)?;
        if job.as_ref().is_some_and(|j| j.stop_reason.is_some()) {
            short.push(task);
            continue;
        }
        if asks::was_cut_off(latest.error.as_deref()) {
            match job.as_ref().filter(|j| j.attempts >= MAX_ATTEMPTS) {
                Some(spent) => dropped.push((task, out_of_tries(spent))),
                None => cut_off.push((task, retry_wait(&latest, job.as_ref()))),
            }
            continue;
        }
        if t::live_lease(conn, &task.id, ttl)?.is_some() {
            return Ok(Busy::On(task.display_id));
        }
        dropped.push((task, STOPPED_WITHOUT_HANDOVER.to_string()));
    }
    Ok(Busy::Free {
        dropped,
        cut_off,
        short,
    })
}

fn queue(conn: &rusqlite::Connection, status: &str) -> Result<Vec<t::Task>> {
    let filter = t::TaskFilter {
        tag: Some(DISPATCH_TAG.into()),
        status: Some(status.into()),
        sort: t::TaskSort::Priority,
        limit: Some(QUEUE_DEPTH),
        ..Default::default()
    };
    t::list_tasks(conn, &filter)
}

/// Open queue tasks, most urgent first, that nothing blocks, no one else holds, and that name
/// one of the repositories the worker may push to.
fn candidates(conn: &rusqlite::Connection, repos: &[String]) -> Result<Vec<t::Task>> {
    Ok(queue(conn, t::STATUS_TO_DO)?
        .into_iter()
        .filter(|task| {
            let free = task.assignees.iter().all(|a| a == HQ_ASSIGNEE);
            free && task.blocked_by.is_empty() && !parked(task) && names_a_repo(task, repos)
        })
        .collect())
}

fn parked(task: &t::Task) -> bool {
    has_tag(&task.tags, PARKED_TAG)
}

fn has_tag(tags: &[String], tag: &str) -> bool {
    tags.iter().any(|g| g.eq_ignore_ascii_case(tag))
}

fn names_a_repo(task: &t::Task, repos: &[String]) -> bool {
    named_repo(task, repos).is_some()
}

/// The allowed repository the task's title or description names as a whole word, so `o/r` is not
/// found inside `o/r2` or `xo/r`.
pub(super) fn named_repo<'a>(task: &t::Task, repos: &'a [String]) -> Option<&'a str> {
    let text = format!("{}\n{}", task.title, task.description).to_ascii_lowercase();
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | ':')))
        .map(repo_of)
        .collect();
    repos
        .iter()
        .find(|r| words.contains(&r.to_ascii_lowercase().as_str()))
        .map(String::as_str)
}

/// The `owner/name` a word stands for: itself, or the repository part of a GitHub URL
/// (`https://github.com/o/r/issues/3`, `github.com/o/r.git`).
fn repo_of(word: &str) -> &str {
    let word = word.trim_end_matches('.');
    let Some((_, path)) = word.split_once("github.com/") else {
        return word;
    };
    let mut end = 0;
    for (n, part) in path.split('/').take(2).enumerate() {
        end += part.len() + usize::from(n > 0);
    }
    path[..end].trim_end_matches(".git")
}

/// The ask's key names the task, its last change and the attempt: a task that changes (rework, an
/// edit) is asked about afresh, and a run that was cut off gets a new attempt.
fn ask_key(task: &t::Task, attempt: i64) -> String {
    format!("{CALLER}:{}:{}:a{attempt}", task.id, task.updated_at)
}

/// Asks HQ, through the same path as `hq_ask`, to work the task.
async fn ask_to_work(
    db: Arc<Database>,
    runner: crate::ask::RunnerCell,
    task: &t::Task,
    model: Option<&str>,
    job: AskJob,
    attempt: i64,
) -> Result<String> {
    let budget_usd = job.budget_usd;
    let ask = crate::ask::create_worker_ask_tool(db, runner, job);
    let args = json!({
        // The skill is named outright: its hints need not appear in a one-line question.
        "question": format!(
            "Load the {WORKER_SKILL} skill with load_skill and follow it to work HQ task {} end to end.",
            task.display_id
        ),
        "title": format!("Edge worker: {}", task.display_id),
        "mode": ASK_MODE,
        "caller": CALLER,
        "external_id": ask_key(task, attempt),
        "wait_secs": 0,
        // Anyone the owner lets file tasks may have written the task and its comments.
        "untrusted": true,
        "model": model,
        "budget_usd": budget_usd,
        "worker_preset": true,
    });
    let reply = ask.execute(args).await?;
    let ask_id = reply
        .get("ask_id")
        .and_then(|v| v.as_str())
        .context("hq_ask returned no ask id")?;
    Ok(ask_id.to_string())
}

/// Whether dispatch would take a task now: switched on and the worker skill active here. The skill
/// is checked against the set the chat loads from, so a reloaded config cannot start a turn that
/// lacks it.
pub fn enabled(config: &HqConfig) -> bool {
    config.github_write.dispatch_tasks && crate::skill_model::shipped::is_active(WORKER_SKILL)
}

/// One run of the worker: the ask that worked a task, and that task as it is now.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Run {
    pub ask_id: String,
    pub thread_id: String,
    /// `pending` while the reply runs, then `answered` or `failed`.
    pub status: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub task_id: String,
    /// Absent when the task has since been deleted.
    pub task: Option<RunTask>,
    pub job: Option<coder_jobs::Job>,
    /// The pull request the worker named on its task, once it has one.
    pub pr_url: Option<String>,
    /// The newest notes on the task, oldest first.
    pub notes: Vec<String>,
    /// Why a queued or held job is waiting instead of running right now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_on: Option<String>,
}

/// Asks read per run shown: retries leave several for one task.
const RUNS_PER_TASK: usize = 5;
/// Notes a run's card shows.
const RUN_NOTES: usize = 5;
const PR_URL_MARK: &str = "https://github.com/";

/// The first pull request link in `text`.
pub(super) fn pr_url_in(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | ','))
        .find(|word| word.starts_with(PR_URL_MARK) && word.contains("/pull/"))
        .map(|word| word.trim_end_matches('.').to_string())
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RunTask {
    pub display_id: String,
    pub title: String,
    pub status: String,
}

/// The worker's newest runs, newest first.
pub fn recent_runs(conn: &rusqlite::Connection, limit: usize) -> Result<Vec<Run>> {
    recent_runs_inner(conn, limit, None)
}

/// The worker's newest runs plus queued jobs that have not started yet, each with `waiting_on`.
pub fn recent_runs_with(
    conn: &rusqlite::Connection,
    limit: usize,
    config: &HqConfig,
    runner: &crate::ask::RunnerCell,
    app: &AppClient,
) -> Result<Vec<Run>> {
    recent_runs_inner(conn, limit, Some((config, runner, app)))
}

fn recent_runs_inner(
    conn: &rusqlite::Connection,
    limit: usize,
    ctx: Option<(&HqConfig, &crate::ask::RunnerCell, &AppClient)>,
) -> Result<Vec<Run>> {
    let prefix = format!("{CALLER}:");
    let asks = asks::recent_by_external_prefix(conn, ASK_SCOPE, &prefix, limit * RUNS_PER_TASK)?;
    let mut runs: Vec<Run> = Vec::with_capacity(limit);
    for ask in asks {
        // The key is `edge-worker:<task id>:<updated_at>:a<attempt>`; a task id holds no colon.
        let key = ask.external_id.unwrap_or_default();
        let task_id = key
            .strip_prefix(&prefix)
            .and_then(|rest| rest.split(':').next())
            .unwrap_or_default()
            .to_string();
        // Newest first, so the first ask seen for a task is its current attempt.
        if runs.len() == limit || runs.iter().any(|r| r.task_id == task_id) {
            continue;
        }
        let comments = t::list_comments(conn, &task_id).unwrap_or_default();
        let pr_url = comments.iter().rev().find_map(|c| pr_url_in(&c.body));
        let skip = comments.len().saturating_sub(RUN_NOTES);
        let notes = comments.into_iter().skip(skip).map(|c| c.body).collect();
        let job = coder_jobs::get(conn, &task_id)?;
        let full_task = t::get_task(conn, &task_id)?;
        let waiting_on = match (&ctx, &full_task) {
            (Some((cfg, runner, app)), Some(t)) => {
                waiting_on(conn, cfg, runner, app, t, job.as_ref())
            }
            _ => None,
        };
        let task = full_task.map(|t| RunTask {
            display_id: t.display_id,
            title: t.title,
            status: t.status,
        });
        runs.push(Run {
            ask_id: ask.ask_id,
            thread_id: ask.thread_id,
            status: ask.status,
            started_at: ask.created_at,
            finished_at: ask.answered_at,
            task_id,
            task,
            job,
            pr_url,
            notes,
            waiting_on,
        });
    }
    if let Some((cfg, runner, app)) = ctx {
        for job in coder_jobs::recent(conn, limit)? {
            if runs.len() >= limit || runs.iter().any(|r| r.task_id == job.task_id) {
                continue;
            }
            if job.phase != coder_jobs::PHASE_QUEUED {
                continue;
            }
            let Some(full_task) = t::get_task(conn, &job.task_id)? else {
                continue;
            };
            let waiting = waiting_on(conn, cfg, runner, app, &full_task, Some(&job));
            let comments = t::list_comments(conn, &job.task_id).unwrap_or_default();
            let pr_url = comments.iter().rev().find_map(|c| pr_url_in(&c.body));
            let skip = comments.len().saturating_sub(RUN_NOTES);
            let notes = comments.into_iter().skip(skip).map(|c| c.body).collect();
            runs.push(Run {
                ask_id: String::new(),
                thread_id: String::new(),
                status: coder_jobs::PHASE_QUEUED.into(),
                started_at: full_task.created_at.clone(),
                finished_at: None,
                task_id: job.task_id.clone(),
                task: Some(RunTask {
                    display_id: full_task.display_id,
                    title: full_task.title,
                    status: full_task.status,
                }),
                job: Some(job),
                pr_url,
                notes,
                waiting_on: waiting,
            });
        }
    }
    Ok(runs)
}

/// Whether `model` names an enabled backend, or the model one declares, so a typo stops dispatch
/// instead of failing every task it starts. Without a `backends:` chain the router resolves it.
pub(super) fn model_is_declared(config: &HqConfig, model: &str) -> bool {
    let backends = &config.backends;
    if !backends.is_configured() {
        return true;
    }
    backends
        .backends
        .iter()
        .filter(|b| b.enabled)
        .any(|b| b.name == model || b.model.as_deref() == Some(model))
}

fn ask_for_first_confirmation(db: &Database, task: &t::Task, budget_usd: f64) {
    let item = ValueItem::new(
        INBOX_SOURCE,
        ValueKind::ActionNeeded,
        "HQ Coder is ready for its first task",
        format!(
            "{} is waiting. HQ will spend up to ${budget_usd:.2} of model credits on it and open a \
             pull request. Allow it to start.",
            task.title
        ),
    )
    .with_dedup_key(format!("{FIRST_TASK_KEY}#{}", task.id));
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(error = %e, "edge-worker-dispatch: inbox item failed");
    }
}

/// The card that lets the owner say yes to a repository whose workflows use secrets or previews.
/// Allowing it (the Inbox answer route) confirms the repository and wakes the queue, so the job
/// the owner already asked for starts without another message.
pub(super) fn ask_to_allow_repo(db: &Database, report: &super::repos::RepoReport, task_id: &str) {
    let mut why = Vec::new();
    if !report.secrets.is_empty() {
        why.push(format!(
            "its workflows use these secrets: {}",
            report.secrets.join(", ")
        ));
    }
    if !report.previews.is_empty() {
        why.push(format!(
            "it deploys previews ({})",
            report.previews.join(", ")
        ));
    }
    if report.unchecked {
        why.push("HQ could not read all of its workflow files".to_string());
    }
    let item = ValueItem::new(
        INBOX_SOURCE,
        ValueKind::ActionNeeded,
        format!("Allow HQ Coder on {}", report.repo),
        format!(
            "You asked for a coding job on {}. HQ asks once because {}, and a pull request could \
             run them. Allow it and the job starts now. HQ only pushes hq/ branches and never \
             merges.",
            report.repo,
            why.join(" and ")
        ),
    )
    .with_dedup_key(format!(
        "{REPO_KEY_PREFIX}{}#{task_id}",
        report.repo.to_ascii_lowercase()
    ));
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(error = %e, "edge-worker-dispatch: inbox item failed");
    }
}

fn warn_misconfigured(db: &Database, model: &str) {
    let item = ValueItem::new(
        INBOX_SOURCE,
        ValueKind::ActionNeeded,
        "Edge worker paused: unknown dispatch model",
        format!(
            "github_write.dispatch_model is '{model}', which no enabled backend serves. \
             Queued edge-task tasks wait until it names a backend or is removed."
        ),
    )
    .with_dedup_key(format!("{INBOX_SOURCE}-model-{model}"));
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(error = %e, "edge-worker-dispatch: inbox item failed");
    }
}

pub(super) fn park(db: &Database, task: &t::Task, reason: &str) -> Result<()> {
    db.with_conn(|c| park_in(c, task, reason))?;
    notify(db, task, reason);
    Ok(())
}

/// Moves a task the worker dropped to blocked, with the reason as a comment.
fn park_in(conn: &rusqlite::Connection, task: &t::Task, reason: &str) -> Result<()> {
    let mut tags = task.tags.clone();
    if !parked(task) {
        tags.push(PARKED_TAG.into());
    }
    let patch = t::TaskPatch {
        status: Some(t::STATUS_BLOCKED.into()),
        blocked_reason: Some(Some(reason.into())),
        tags: Some(tags),
        ..Default::default()
    };
    t::update_task(conn, &task.id, &patch, Some(&task.status))?;
    t::add_comment(conn, &task.id, CALLER, reason, None)?;
    tracing::warn!(task = %task.display_id, reason, "edge-worker-dispatch: parked a task");
    Ok(())
}

fn notify(db: &Database, task: &t::Task, reason: &str) {
    let item = ValueItem::new(
        INBOX_SOURCE,
        ValueKind::ActionNeeded,
        format!("Edge worker parked {}", task.display_id),
        format!(
            "{}: {reason}. The worker skips it until you remove the {PARKED_TAG} tag and set it to do.",
            task.title
        ),
    )
    .with_dedup_key(format!("{INBOX_SOURCE}-parked-{}-{}", task.id, task.updated_at));
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(error = %e, "edge-worker-dispatch: inbox item failed");
    }
}

/// Whether the caller came in on a key whose text the owner has not vouched for: the handoff or
/// tasks key, or a claude.ai connector grant.
pub fn restricted_caller(args: &serde_json::Value) -> bool {
    crate::harness_session::is_tasks_scope(args)
        || crate::harness_session::is_handoff_scope(args)
        || crate::harness_session::connector_label(args).is_some()
}

/// Refuses a restricted caller ([`restricted_caller`]) that would put a task on the worker's
/// queue, change a queued task's tags (which would unpark it), or rewrite its text: the worker
/// runs a full HQ turn on that text.
pub fn refuse_queue_write(
    scoped: bool,
    new_tags: Option<&[String]>,
    current_tags: &[String],
    edits_text: bool,
) -> Result<()> {
    if !scoped {
        return Ok(());
    }
    let is_queue = |tags: &[String]| has_tag(tags, DISPATCH_TAG);
    if new_tags.is_some_and(is_queue) && !is_queue(current_tags) {
        anyhow::bail!("this connection cannot add the {DISPATCH_TAG} tag; ask the owner to");
    }
    if is_queue(current_tags) && new_tags.is_some_and(|new| !same_tags(new, current_tags)) {
        anyhow::bail!("this connection cannot change the tags of an {DISPATCH_TAG} task");
    }
    if edits_text && is_queue(current_tags) {
        anyhow::bail!(
            "this connection cannot edit the title or description of an {DISPATCH_TAG} task; add a comment instead"
        );
    }
    Ok(())
}

fn same_tags(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|g| has_tag(b, g))
}

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;
