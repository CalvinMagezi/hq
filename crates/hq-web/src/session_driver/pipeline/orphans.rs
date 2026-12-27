//! A builder that was closed with its work committed and never published: the sweep that takes
//! it into the pipeline anyway.
//!
//! The usual way in is the wake a finished builder leaves. It is lost when the chat's own turn
//! stops the helper first (a stopped session is not an exited one), when HQ restarts, or when the
//! computer is out of reach. What is left is durable: a closed session on an `hq/*` branch with a
//! commit, a task with no pull request. The sweep finds that from the database and the repository
//! and starts the same review the wake would have, so the work continues to publish and watch
//! instead of waiting for the owner to ask. A step that needs the owner is said once, as always.

use super::*;
use std::collections::HashMap;

/// A closed builder is left alone this long, so the ordinary wake acts first.
const GRACE_SECS: u64 = 180;
/// Work closed longer ago than this is the owner's to ask about.
const WINDOW_HOURS: u64 = 72;
/// New reviews one pass may start.
const MAX_PER_PASS: usize = 2;
/// Candidates read per pass.
const CANDIDATES: usize = 40;
/// How long a builder whose computer or repository could not be read is left before it is looked
/// at again.
const RETRY_SECS: i64 = 600;
/// On a builder the sweep decided about, with the reason: never decided about twice.
pub(super) const EVENT_ORPHAN: &str = "pipeline_orphan";

static LATER: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);

fn retry_not_before(session: &str, now: i64) -> bool {
    LATER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(session))
        .is_some_and(|until| *until > now)
}

fn retry_later(session: &str, now: i64) {
    let mut guard = LATER.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    map.retain(|_, until| *until > now);
    map.insert(session.to_string(), now + RETRY_SECS);
}

fn decided(ctx: &Ctx<'_>, session: &str, why: &str) {
    let _ = ctx.db.with_conn(|c| {
        registry::record_event(c, session, EVENT_ORPHAN, registry::ACTOR_HQ, Some(why))
    });
}

/// Whether the task already has a pull request, which the watch and the CI loop own from there.
fn has_pull_request(db: &hq_db::Database, task: &Task) -> bool {
    db.with_conn(|c| t::list_task_links(c, &task.id))
        .map(|links| links.iter().any(|l| l.kind == t::LINK_PR))
        .unwrap_or(false)
}

/// Takes one closed builder into the pipeline when its work is committed, unpublished and covered
/// by the owner's grant. `None` when it is not (or cannot be told now): nothing is said.
pub(super) async fn take(ctx: &Ctx<'_>, row: &HarnessSessionRow) -> Option<Outcome> {
    if has_event(ctx.db, &row.id, EVENT_REVIEW_STARTED)
        || has_event(ctx.db, &row.id, EVENT_ORPHAN)
        || later::waiting(ctx.db, &row.id).is_some_and(|w| ctx.now < w.next_at + RETRY_SECS)
        || retry_not_before(&row.id, ctx.now)
    {
        return None;
    }
    // The owner turning Drive off, or a guard, is a decision; the session simply ending is not.
    if !ctx
        .db
        .with_conn(|c| Ok(chain::driven_until_close(c, row)))
        .unwrap_or(false)
    {
        decided(ctx, &row.id, "drive was switched off");
        return None;
    }
    let mission = row.mission_id.as_deref()?;
    let task = ctx
        .db
        .with_conn(|c| t::get_task(c, mission))
        .ok()
        .flatten()?;
    // A task blocked only because its builder was stopped still has that builder's commits.
    let stopped_part_way = task.status == t::STATUS_BLOCKED
        && task
            .blocked_reason
            .as_deref()
            .is_some_and(|why| why.contains(t::STOPPED_UNFINISHED));
    if !stopped_part_way
        && !matches!(
            task.status.as_str(),
            t::STATUS_TO_DO | t::STATUS_IN_PROGRESS | t::STATUS_READY_FOR_REVIEW
        )
    {
        decided(ctx, &row.id, "the task is not open for review");
        return None;
    }
    if has_pull_request(ctx.db, &task) {
        decided(ctx, &row.id, "the task already has a pull request");
        return None;
    }
    let checkout = ctx
        .db
        .with_conn(|c| session_checkouts::get(c, &row.id))
        .ok()
        .flatten()?;
    let Some(scope) = scope::resolve(ctx, row, Some(&checkout)).await else {
        // Not granted, or the computer cannot say: try again later, never loudly.
        retry_later(&row.id, ctx.now);
        return None;
    };
    let Some((tip, ahead)) = ctx
        .ops
        .unpushed(&row.host, &scope.folder, &scope.branch)
        .await
    else {
        retry_later(&row.id, ctx.now);
        return None;
    };
    if ahead == 0 {
        decided(ctx, &row.id, "every commit is already on the remote");
        return None;
    }
    decided(ctx, &row.id, &tip);
    let _ = ctx
        .db
        .with_conn(|c| session_checkouts::note_head(c, &row.id, &tip));
    let mut out = builder_done(ctx, row, &task, &scope, Some(tip)).await;
    out.digest.insert(
        0,
        format!(
            "{} was closed with {ahead} unpublished commit(s) on `{}`; HQ takes it into review.",
            task.display_id, scope.branch
        ),
    );
    Some(finish(ctx, out, Some(&task), Some(&scope)).await)
}

/// One pass over the closed builders, at most [`MAX_PER_PASS`] taken.
pub(crate) async fn sweep(state: &Arc<WsState>, cfg: &hq_core::config::AgentHostConfig) {
    let rows = match state
        .db
        .with_conn(|c| registry::closed_builders(c, GRACE_SECS, WINDOW_HOURS, CANDIDATES))
    {
        Ok(rows) if !rows.is_empty() => rows,
        _ => return,
    };
    let ops = HostOps(state);
    let allowed_repos = hq_core::config::HqConfig::load_cached()
        .map(|c| c.github_write.repos)
        .unwrap_or_default();
    let mut taken = 0;
    for row in rows {
        let Some(thread) = row.owner_thread.clone() else {
            continue;
        };
        if !chat_is_open(state, &thread) {
            continue;
        }
        let ctx = Ctx {
            db: &state.db,
            ops: &ops,
            thread: &thread,
            now: chrono::Utc::now().timestamp(),
            cap: cfg.driven_session_cap(),
            allowed_repos: &allowed_repos,
        };
        if let Some(out) = take(&ctx, &row).await {
            deliver(state, &thread, &row.id, out);
            taken += 1;
            if taken >= MAX_PER_PASS {
                break;
            }
        }
    }
}
