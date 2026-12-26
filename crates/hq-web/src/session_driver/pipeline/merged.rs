//! The end of a slice: its pull request merged. A task whose pull request HQ opened stays at
//! `ready_for_review` until something notices the merge, and nothing did: the CI watch ends at
//! green, the owner taps the merge card (or merges on GitHub), and the epic stopped after its
//! first slice. This step reads the pull request's state through the computer's own login, so it
//! sees a merge however it happened, completes the task, and then starts the next ready slice of
//! the same initiative, under the same job card and the same caps the queue always used.
//!
//! The merge itself is still the owner's. A merged pull request is the evidence here: it passed
//! an independent review and CI, and the owner (or their rule) merged it. A closed pull request is
//! left alone. Nothing is started without an active job card; the digest says what is ready.
//!
//! A pull request no open chat watches has nobody to tell and nothing to start. Its task is still
//! marked done, quietly, when a merge alone is enough to say so ([`pr_tasks::merge_settles`]).

use super::*;
use hq_core::merge_check::parse_pr_ref;
use hq_db::pr_tasks;
use std::collections::HashMap;

/// Pull requests newer than this are looked at.
const WINDOW_DAYS: u32 = 14;
const CANDIDATES: usize = 20;
/// Reads of GitHub one pass may make.
const READS_PER_PASS: usize = 4;
/// A pull request that was read and is still open is not read again for this long.
const REREAD_SECS: i64 = 300;
/// The same with no chat waiting on the answer.
const QUIET_REREAD_SECS: i64 = 3600;
/// The author of the comment a merged task gets.
const AUTHOR: &str = "hq-pipeline";

/// When each pull request may be read again.
static NOT_BEFORE: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);

fn recently_read(key: &str, now: i64) -> bool {
    NOT_BEFORE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(key))
        .is_some_and(|until| now < *until)
}

fn note_read(key: &str, now: i64, wait: i64) {
    let mut guard = NOT_BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    map.retain(|_, until| now < *until);
    map.insert(key.to_string(), now + wait);
}

/// The merged pull request completes its task, then the next slice starts. `None` while it is
/// open, closed, unreadable or not one HQ can name.
pub(super) async fn take(ctx: &Ctx<'_>, candidate: &pr_tasks::OpenPrTask) -> Option<Outcome> {
    let (task, pr) = complete_if_merged(ctx.db, ctx.ops, candidate, "this slice").await?;
    let mut out = Outcome::line(format!(
        "{} merged ({pr}); the slice is complete.",
        task.display_id
    ));
    out.freed = true;
    let (lines, summary) = next_slice(ctx, &task).await;
    out.digest.extend(lines);
    // The one message of an epic: said once, when its last slice merges.
    out.notices.extend(summary);
    Some(out)
}

/// The same merge with no chat behind it: the task is marked done, and nothing is started or said.
pub(super) async fn settle(
    db: &hq_db::Database,
    ops: &dyn Ops,
    candidate: &pr_tasks::OpenPrTask,
) -> bool {
    settles(db, candidate)
        && complete_if_merged(db, ops, candidate, "this task")
            .await
            .is_some()
}

fn settles(db: &hq_db::Database, candidate: &pr_tasks::OpenPrTask) -> bool {
    db.with_conn(|c| pr_tasks::merge_settles(c, &candidate.task_id, &candidate.pr_url))
        .unwrap_or(false)
}

/// Marks the task done when its pull request is merged, with a comment saying why.
async fn complete_if_merged(
    db: &hq_db::Database,
    ops: &dyn Ops,
    candidate: &pr_tasks::OpenPrTask,
    what: &str,
) -> Option<(Task, String)> {
    let (repo, number) = parse_pr_ref(&candidate.pr_url)?;
    let state = ops
        .pr_state(watch_host(db, &repo, number).as_deref(), &repo, number)
        .await?;
    if state != "MERGED" {
        return None;
    }
    let pr = format!("{repo}#{number}");
    let comment = format!(
        "{pr} was merged, so HQ marked {what} done. Reopen it if something is left to check."
    );
    let done = db.with_conn(|c| {
        let patch = t::TaskPatch {
            status: Some(t::STATUS_COMPLETE.to_string()),
            ..t::TaskPatch::default()
        };
        t::update_task(c, &candidate.task_id, &patch, None)?;
        t::get_task(c, &candidate.task_id)
    });
    let task = match done {
        Ok(Some(task)) if task.status == t::STATUS_COMPLETE => task,
        Ok(_) => return None,
        Err(e) => {
            tracing::warn!(task = %candidate.task_id, error = %e, "pipeline: could not complete the task");
            return None;
        }
    };
    let _ = db.with_conn(|c| t::add_comment(c, &task.id, AUTHOR, &comment, None));
    Some((task, pr))
}

fn watch_host(db: &hq_db::Database, repo: &str, number: u64) -> Option<String> {
    pr_watches::latest_for(db, repo, number)
        .ok()
        .flatten()
        .and_then(|w| w.host)
}

/// What follows a completed slice: the next ready one starts under an active job card; without
/// one the digest only says what is ready. Says when the initiative has nothing left open.
async fn next_slice(ctx: &Ctx<'_>, task: &Task) -> (Vec<String>, Option<String>) {
    let mut lines = Vec::new();
    let (open, total) = ctx
        .db
        .with_conn(|c| pr_tasks::initiative_progress(c, &task.initiative_id))
        .unwrap_or((1, 1));
    if open == 0 && total > 1 {
        return (Vec::new(), Some(epic_summary(ctx, task, total)));
    }
    match card_for(ctx.db, ctx.thread, ctx.now) {
        Some(card) => lines.extend(slots::refill_from_queue(ctx, &card, &task.initiative_id).await),
        None => {
            let ready = slots::ready_tasks(ctx.db, &task.initiative_id, 3).len();
            if ready > 0 {
                lines.push(format!(
                    "{ready} more slice(s) of this initiative are ready; no job card is active, so none was started."
                ));
            }
        }
    }
    (lines, None)
}

/// What the owner is told when the last slice of an epic merges: the name and every slice with
/// its pull request, read from the same table `epic_plan show` gives. Built from HQ's records,
/// never from a helper's words.
fn epic_summary(ctx: &Ctx<'_>, task: &Task, total: i64) -> String {
    let (name, rows) = ctx
        .db
        .with_conn(|c| {
            let name = t::get_initiative(c, &task.initiative_id)?.map(|i| i.name);
            Ok((name, pr_tasks::epic_rows(c, &task.initiative_id)?))
        })
        .unwrap_or_default();
    let name = name.unwrap_or_else(|| "The epic".to_string());
    format!(
        "**{name} is done: all {total} slices are merged.**\n{}",
        pr_tasks::epic_table(&rows)
    )
}

/// One pass: reads the pull requests of tasks waiting on a merge, a few at a time.
pub(crate) async fn sweep(state: &Arc<WsState>, cfg: &hq_core::config::AgentHostConfig) {
    let candidates = match state
        .db
        .with_conn(|c| pr_tasks::open_pr_tasks(c, WINDOW_DAYS, CANDIDATES))
    {
        Ok(rows) if !rows.is_empty() => rows,
        _ => return,
    };
    let ops = HostOps(state);
    let allowed_repos = hq_core::config::HqConfig::load_cached()
        .map(|c| c.github_write.repos)
        .unwrap_or_default();
    let mut reads = 0;
    for candidate in candidates {
        let Some((repo, number)) = parse_pr_ref(&candidate.pr_url) else {
            continue;
        };
        // An open chat that watches it has someone to tell and a next slice to start.
        let thread = pr_watches::latest_for(&state.db, &repo, number)
            .ok()
            .flatten()
            .and_then(|w| w.owner_thread)
            .filter(|thread| chat_is_open(state, thread));
        if thread.is_none() && !settles(&state.db, &candidate) {
            continue;
        }
        let now = chrono::Utc::now().timestamp();
        let key = format!("{repo}#{number}");
        if recently_read(&key, now) {
            continue;
        }
        let wait = thread.as_ref().map_or(QUIET_REREAD_SECS, |_| REREAD_SECS);
        note_read(&key, now, wait);
        reads += 1;
        match thread {
            Some(thread) => {
                let ctx = Ctx {
                    db: &state.db,
                    ops: &ops,
                    thread: &thread,
                    now,
                    cap: cfg.driven_session_cap(),
                    allowed_repos: &allowed_repos,
                };
                if let Some(out) = take(&ctx, &candidate).await {
                    deliver(state, &thread, &candidate.task_id, out);
                }
            }
            None => {
                settle(&state.db, &ops, &candidate).await;
            }
        }
        if reads >= READS_PER_PASS {
            break;
        }
    }
}
