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

use super::*;
use hq_db::pr_tasks;
use std::collections::HashMap;

/// Pull requests newer than this are looked at.
const WINDOW_DAYS: u32 = 14;
const CANDIDATES: usize = 20;
/// Reads of GitHub one pass may make.
const READS_PER_PASS: usize = 4;
/// A pull request that was read and is still open is not read again for this long.
const REREAD_SECS: i64 = 300;
/// The author of the comment a merged task gets.
const AUTHOR: &str = "hq-pipeline";

static CHECKED: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);

fn recently_read(key: &str, now: i64) -> bool {
    CHECKED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(key))
        .is_some_and(|at| now - *at < REREAD_SECS)
}

fn note_read(key: &str, now: i64) {
    let mut guard = CHECKED.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    map.retain(|_, at| now - *at < REREAD_SECS);
    map.insert(key.to_string(), now);
}

/// The merged pull request completes its task, then the next slice starts. `None` while it is
/// open, closed, unreadable or not one HQ is watching for a chat.
pub(super) async fn take(ctx: &Ctx<'_>, candidate: &pr_tasks::OpenPrTask) -> Option<Outcome> {
    let (repo, number) = parse_pr_url(&candidate.pr_url)?;
    let state = ctx
        .ops
        .pr_state(watch_host(ctx, &repo, number).as_deref(), &repo, number)
        .await?;
    if state != "MERGED" {
        return None;
    }
    let task = ctx
        .db
        .with_conn(|c| t::get_task(c, &candidate.task_id))
        .ok()
        .flatten()?;
    let pr = format!("{repo}#{number}");
    let comment = format!(
        "{pr} was merged. HQ completed this slice: its pull request passed an independent review and CI before it was merged."
    );
    set_task_status(ctx, &task, t::STATUS_COMPLETE, None);
    let done = ctx
        .db
        .with_conn(|c| t::get_task(c, &task.id))
        .ok()
        .flatten()
        .is_some_and(|t| t.status == t::STATUS_COMPLETE);
    if !done {
        return None;
    }
    let _ = ctx
        .db
        .with_conn(|c| t::add_comment(c, &task.id, AUTHOR, &comment, None));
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

fn watch_host(ctx: &Ctx<'_>, repo: &str, number: u64) -> Option<String> {
    pr_watches::latest_for(ctx.db, repo, number)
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
        let Some((repo, number)) = parse_pr_url(&candidate.pr_url) else {
            continue;
        };
        // Only a pull request a chat watches has someone to tell and a computer to read it with.
        let Some(thread) = pr_watches::latest_for(&state.db, &repo, number)
            .ok()
            .flatten()
            .and_then(|w| w.owner_thread)
        else {
            continue;
        };
        if !chat_is_open(state, &thread) {
            continue;
        }
        let now = chrono::Utc::now().timestamp();
        let key = format!("{repo}#{number}");
        if recently_read(&key, now) {
            continue;
        }
        note_read(&key, now);
        reads += 1;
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
        if reads >= READS_PER_PASS {
            break;
        }
    }
}
