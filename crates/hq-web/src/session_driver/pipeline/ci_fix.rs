//! A real CI failure on a pull request HQ published, answered without a model turn: the guards in
//! `hq_tools::pr_watch::ci_fix` decide, and when they pass a fix builder starts on the pull
//! request's own `hq/*` branch. Its work then goes through the ordinary pipeline (a detached
//! review, a push to the same branch and pull request, a new watch), so this module only starts
//! the loop and stops it; `pipeline.rs` closes it.
//!
//! Only a pull request HQ can trace is handled: its `hq/*` branch is known from the watch (or from
//! the builder whose last commit is the one CI failed on), the owner's grant covers that branch of
//! that repository, and a task is linked. Anything else is `Reaction::Fallback`: the chat is asked
//! with the failure framed as untrusted data, as before. The CI output reaches the fix builder
//! only inside the untrusted frame and never grants it, or HQ, anything. Nothing here merges.

use super::*;
use hq_db::pr_watch_wakes::Wake;
use hq_tools::pr_watch::ci_fix::{self as guards, Stop, Verdict};
use hq_tools::pr_watch::react::CiAccess;
use hq_tools::pr_watch::wake as words;

/// Rebases HQ tries per pull request.
const REBASE_ROUNDS: u32 = 1;
/// Checkouts looked at when tracing a pull request to its builder.
const CANDIDATES: usize = 10;
/// Failing checks named in the owner's line.
const CHECKS_NAMED: usize = 3;
const CHECK_CHARS: usize = 60;

/// What the web driver does with a failed wake after this module looked at it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Reaction {
    /// HQ cannot act on this pull request by itself: ask the chat, as before.
    Fallback,
    /// Answered. `done_as` is how the wake is recorded; `say` is the one line for the owner.
    Handled {
        done_as: &'static str,
        say: Option<String>,
    },
    /// No agent or computer can take the helper right now. The wake stays open and comes back by
    /// itself (`pr_watch_wakes` hands an unfinished claim out again after a few minutes).
    Later,
}

/// Where the failing pull request's work lives: the grant, the task, and the builder that wrote it.
struct Target {
    scope: Scope,
    task: Task,
    /// The builder session that last committed on the branch, if one is known.
    builder: Option<HarnessSessionRow>,
}

/// The `hq/*` branch of a failing pull request, from HQ's own records and never from the pull
/// request's text: the watch row first, then a builder whose last commit is the one CI ran on.
pub(crate) fn branch_of(db: &hq_db::Database, wake: &Wake) -> Option<String> {
    let known = pr_watches::get(db, &wake.watch_id)
        .ok()
        .flatten()
        .and_then(|w| w.branch)
        .filter(|b| hq_agent::governance::is_hq_branch(b));
    known.or_else(|| {
        db.with_conn(|c| session_checkouts::with_head(c, &wake.sha, CANDIDATES))
            .ok()?
            .into_iter()
            .filter_map(|c| c.branch)
            .find(|b| hq_agent::governance::is_hq_branch(b))
    })
}

async fn target(ctx: &Ctx<'_>, wake: &Wake) -> Option<Target> {
    let watch = pr_watches::get(ctx.db, &wake.watch_id).ok().flatten();
    let branch = branch_of(ctx.db, wake)?;
    let mut candidates = ctx
        .db
        .with_conn(|c| session_checkouts::for_branch(c, &branch, CANDIDATES))
        .ok()?;
    // The builder whose last commit is the one CI failed on comes first.
    candidates.sort_by_key(|c| {
        !c.last_head
            .as_deref()
            .is_some_and(|h| h.eq_ignore_ascii_case(&wake.sha))
    });
    for checkout in candidates {
        let row = ctx
            .db
            .with_conn(|c| registry::get(c, &checkout.session_id))
            .ok()
            .flatten();
        let Some(row) = row.filter(|r| r.purpose != "review") else {
            continue;
        };
        let Some(scope) = scope::resolve_pr(ctx, &row, &checkout, (&wake.repo, &branch)).await
        else {
            continue;
        };
        let task_ref = watch
            .as_ref()
            .and_then(|w| w.task_id.clone())
            .or_else(|| row.mission_id.clone())?;
        let task = ctx
            .db
            .with_conn(|c| t::get_task(c, &task_ref))
            .ok()
            .flatten()?;
        return Some(Target {
            scope,
            task,
            builder: Some(row),
        });
    }
    None
}

fn names(checks: &[String]) -> String {
    let shown: Vec<String> = checks
        .iter()
        .take(CHECKS_NAMED)
        .map(|c| {
            let one: String = c.split_whitespace().collect::<Vec<_>>().join(" ");
            one.chars().take(CHECK_CHARS).collect()
        })
        .collect();
    if shown.is_empty() {
        "its checks".to_string()
    } else {
        shown.join(", ")
    }
}

/// The one line the owner gets when HQ stops. Check names are bounded; nothing from the log.
fn stop_line(stop: &Stop, pr: &str, task: &Task, checks: &[String]) -> String {
    let id = &task.display_id;
    match stop {
        Stop::Rounds => format!(
            "**Needs you: CI is still red on {pr}.** HQ fixed it {n} times and stopped; {id} is blocked. Failing: {c}.",
            n = words::MAX_CI_FIX_ROUNDS,
            c = names(checks)
        ),
        Stop::SameError => format!(
            "**Needs you: CI failed on {pr} with the same error after HQ's fix.** HQ stopped instead of trying again, because it is likely an unfixed cause or broken CI; {id} is blocked. Failing: {c}.",
            c = names(checks)
        ),
        Stop::BaseBroken(shared) => format!(
            "**Needs you: CI is broken on the default branch too ({c}).** A fix on {pr} cannot help, so HQ started no helper; {id} is blocked until main is green.",
            c = names(shared)
        ),
    }
}

/// Decides one real failure and acts on it. `tail` is the failure output as lines.
pub(super) async fn react(
    ctx: &Ctx<'_>,
    ci: &dyn CiAccess,
    wake: &Wake,
    tail: &[String],
) -> Reaction {
    let Some(target) = target(ctx, wake).await else {
        return Reaction::Fallback;
    };
    let known = pr_watches::get(ctx.db, &wake.watch_id)
        .ok()
        .flatten()
        .and_then(|w| w.last_signature);
    let verdict = match guards::judge(ctx.db, ci, wake, tail, ctx.now).await {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(pr = %wake.pr(), error = %e, "ci fix: the guards could not decide");
            return Reaction::Fallback;
        }
    };
    let pr = wake.pr();
    match verdict {
        Verdict::Silent => Reaction::Handled {
            done_as: "ci_stopped",
            say: None,
        },
        Verdict::Stop(stop) => {
            let line = stop_line(&stop, &pr, &target.task, &wake.checks);
            block(ctx, &target, &line);
            Reaction::Handled {
                done_as: "ci_stopped",
                say: Some(line),
            }
        }
        Verdict::Spawn { round, .. } => {
            let undo = || guards::give_back(ctx.db, wake, known.as_deref(), ctx.now);
            spawn(ctx, wake, &target, round, tail, &undo).await
        }
    }
}

/// Whether a helper that could not start for `why` is tried again later, which `undo` makes
/// possible by giving its round back. The chat reads one line when the wait begins; after a day the
/// caller gives up and says so.
fn waits(
    ctx: &Ctx<'_>,
    wake: &Wake,
    target: &Target,
    why: &str,
    what: &str,
    undo: &(dyn Fn() -> anyhow::Result<()> + Sync),
) -> bool {
    let Some(passing) = later::passing(why, &target.scope.host) else {
        return false;
    };
    if ctx.now - wake.created_at > later::WAIT_SECS {
        return false;
    }
    if let Err(e) = undo() {
        tracing::warn!(pr = %wake.pr(), error = %e, "ci fix: could not give the round back");
        return false;
    }
    let first = hq_db::auto_fix_rounds::try_claim_round(
        ctx.db,
        &format!("ci-waiting:{}", wake.id),
        1,
        ctx.now,
    );
    if matches!(first, Ok(Ok(_))) {
        queue_digest(
            ctx.thread,
            vec![format!(
                "{what} on {pr} waits: {passing}. HQ starts it by itself as soon as it can.",
                pr = wake.pr()
            )],
        );
    }
    true
}

fn block(ctx: &Ctx<'_>, target: &Target, why: &str) {
    set_task_status(ctx, &target.task, t::STATUS_BLOCKED, Some(why));
}

/// Starts a builder on the pull request's own branch, driven by the chat, marked with `event`.
/// A builder still holding the branch lets go first (a branch is checked out in one worktree
/// only). `Err` is the reason in words, for the owner.
async fn start_builder(
    ctx: &Ctx<'_>,
    target: &Target,
    (label, prompt): (String, String),
    (event, detail): (&str, &str),
) -> Result<String, String> {
    if let Some(old) = target
        .builder
        .as_ref()
        .filter(|b| b.status == registry::STATUS_RUNNING)
        && let Err(e) = ctx.ops.stop(&old.id).await
    {
        return Err(format!(
            "The earlier builder's worktree could not be released: {e}."
        ));
    }
    let args = builder_args(
        ctx,
        &target.scope,
        &target.task,
        &target.scope.branch,
        (label, Some(prompt)),
    );
    let started = ctx.ops.call(SPAWN_TOOL, args).await;
    let Some(id) = started.as_ref().ok().and_then(session_id_of) else {
        return Err(match started {
            Err(e) => format!("The helper could not start: {e}."),
            Ok(_) => "The helper started without a session id.".to_string(),
        });
    };
    adopt(ctx, &id, true);
    let _ = ctx
        .db
        .with_conn(|c| registry::record_event(c, &id, event, registry::ACTOR_HQ, Some(detail)));
    set_task_status(ctx, &target.task, t::STATUS_IN_PROGRESS, None);
    Ok(id)
}

async fn spawn(
    ctx: &Ctx<'_>,
    wake: &Wake,
    target: &Target,
    round: u32,
    tail: &[String],
    undo: &(dyn Fn() -> anyhow::Result<()> + Sync),
) -> Reaction {
    let pr = wake.pr();
    let prompt = words::ci_fix_prompt(
        (&pr, &wake.sha),
        (&target.task.display_id, round),
        &wake.checks,
        tail,
    );
    let label = format!("ci fix {} round {round}", target.task.display_id);
    match start_builder(ctx, target, (label, prompt), (EVENT_CI_FIX, &pr)).await {
        Ok(fixer) => {
            queue_digest(
                ctx.thread,
                vec![format!(
                    "CI failed on {pr} ({c}); CI fix round {round} of {max} started in `{fixer}` for {id}.",
                    c = names(&wake.checks),
                    max = words::MAX_CI_FIX_ROUNDS,
                    id = target.task.display_id
                )],
            );
            Reaction::Handled {
                done_as: "ci_fix",
                say: None,
            }
        }
        Err(why) if waits(ctx, wake, target, &why, "The CI fix", undo) => Reaction::Later,
        Err(why) => {
            // The round was claimed, so the owner hears this once and the task waits for them.
            let said = guards::note_stopped(ctx.db, &wake.repo, wake.number, ctx.now);
            let line = format!(
                "**Needs you: CI failed on {pr} and the fix could not start.** {why} {} is blocked.",
                target.task.display_id
            );
            block(ctx, target, &line);
            Reaction::Handled {
                done_as: "ci_stopped",
                say: said.then_some(line),
            }
        }
    }
}

/// Rebases a conflicted pull request: one helper, once. A green watch whose pull request cannot
/// merge for a conflict starts a builder on the branch to rebase it onto the default branch; its
/// work goes through the same review, and the push replaces what HQ pushed only while the remote
/// is still at that commit. The cap is one try per pull request (`rebase:<repo>#<n>`), so a
/// conflict that comes back stops and is said once.
pub(super) async fn rebase(ctx: &Ctx<'_>, wake: &Wake) -> Reaction {
    let Some(target) = target(ctx, wake).await else {
        return Reaction::Fallback;
    };
    let pr = wake.pr();
    let key = format!("rebase:{}#{}", wake.repo.to_ascii_lowercase(), wake.number);
    match hq_db::auto_fix_rounds::try_claim_round(ctx.db, &key, REBASE_ROUNDS, ctx.now) {
        Ok(Ok(_)) => {}
        Ok(Err(_)) => {
            let line = format!(
                "**Needs you: {pr} has a merge conflict again after HQ's rebase.** HQ rebases a pull request once and stopped; {} is blocked until the branch is updated.",
                target.task.display_id
            );
            block(ctx, &target, &line);
            let first = guards::note_stopped(ctx.db, &wake.repo, wake.number, ctx.now);
            return Reaction::Handled {
                done_as: "blocked",
                say: first.then_some(line),
            };
        }
        Err(_) => return Reaction::Fallback,
    }
    let prompt = rebase_prompt(&pr, &target.task.display_id);
    let label = format!("rebase {}", target.task.display_id);
    let at = format!("{pr}@{}", wake.sha);
    match start_builder(ctx, &target, (label, prompt), (EVENT_REBASE, &at)).await {
        Ok(helper) => {
            queue_digest(
                ctx.thread,
                vec![format!(
                    "{pr} has a merge conflict; a rebase helper started in `{helper}` for {}.",
                    target.task.display_id
                )],
            );
            Reaction::Handled {
                done_as: "rebase",
                say: None,
            }
        }
        Err(why)
            if waits(ctx, wake, &target, &why, "The rebase", &|| {
                hq_db::auto_fix_rounds::give_back_round(ctx.db, &key, ctx.now)
            }) =>
        {
            Reaction::Later
        }
        Err(why) => {
            let line = format!(
                "**Needs you: {pr} has a merge conflict and the rebase could not start.** {why} {} is blocked.",
                target.task.display_id
            );
            block(ctx, &target, &line);
            Reaction::Handled {
                done_as: "blocked",
                say: Some(line),
            }
        }
    }
}

/// The rebase builder's brief: no text from GitHub in it, and no push, merge or force.
fn rebase_prompt(pr: &str, task: &str) -> String {
    format!(
        "Task {task}: pull request {pr} has a merge conflict with the default branch. Rebase the branch you were started on onto the latest default branch: run `git fetch origin`, then `git rebase origin/<default branch>` (usually main), resolve every conflict so the change keeps its meaning and nothing from the default branch is lost, run the tests that cover the files you touched, leave `git status` clean, then call `report_done`. Change nothing unrelated to the conflicts. Do not merge, push or use --force: HQ has the result reviewed and publishes it. If you cannot fetch or the conflict is not yours to resolve, call `report_blocked` and say why."
    )
}

/// The pipeline's context for a wake from the PR watch.
macro_rules! with_ctx {
    ($state:expr, $thread:expr, |$ctx:ident| $body:expr) => {{
        let ops = HostOps($state);
        let config = hq_core::config::HqConfig::load_cached().ok();
        let allowed_repos = config
            .as_ref()
            .map(|c| c.github_write.repos.clone())
            .unwrap_or_default();
        let $ctx = Ctx {
            db: &$state.db,
            ops: &ops,
            thread: $thread,
            now: chrono::Utc::now().timestamp(),
            cap: config
                .as_ref()
                .map_or(1, |c| c.agent_host.driven_session_cap()),
            allowed_repos: &allowed_repos,
        };
        $body
    }};
}

/// The hook `pr_watch_wake` calls for a real failure whose output was read.
pub(crate) async fn on_real_failure(
    state: &Arc<WsState>,
    ci: &dyn CiAccess,
    wake: &Wake,
    thread: &str,
    tail: &[String],
) -> Reaction {
    with_ctx!(state, thread, |ctx| react(&ctx, ci, wake, tail).await)
}

/// The hook `pr_watch_wake` calls for a green pull request that cannot merge for a conflict.
pub(crate) async fn on_conflict(state: &Arc<WsState>, wake: &Wake, thread: &str) -> Reaction {
    with_ctx!(state, thread, |ctx| rebase(&ctx, wake).await)
}

#[cfg(test)]
#[path = "ci_fix_tests.rs"]
mod tests;
