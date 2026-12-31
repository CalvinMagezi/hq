//! Publishing an approved branch and watching its pull request. A refusal that only a change to
//! the work can fix parks the task. A push that waits for the owner (an approval, a paused
//! helper, a host login) or fails for a passing reason (a host out of reach, a flaky network) is
//! not a verdict on the work: it is tried again on a growing delay, the owner hears once when it
//! needs them, and only a limit reached parks it.

use super::*;
use serde::{Deserialize, Serialize};

/// Delays before each new try of a push that failed for a passing reason: five tries in all.
const TRANSIENT_DELAYS_SECS: [i64; 4] = [60, 300, 900, 1800];
/// How often a push waiting for the owner is looked at again, and how long it waits in all.
const OWNER_POLL_SECS: i64 = 300;
pub(super) const OWNER_WAIT_SECS: i64 = 24 * 60 * 60;
const WHY_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Transient,
    Owner,
    /// The computer the branch is on is out of reach (a laptop asleep).
    Host,
}

/// A publish that is waiting, as kept on the reviewer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Waiting {
    pub kind: Kind,
    pub attempts: u32,
    pub since: i64,
    pub next_at: i64,
}

/// What a failed publish says about the work.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fault {
    /// Only a change to the work, or the owner's word, can fix it.
    Park(String),
    /// It may pass by itself.
    Transient(String),
    /// It waits for the owner to do something outside the work.
    Owner(String),
    /// The computer cannot be reached: a night asleep is not five failed tries.
    Host(String),
}

/// Reads what the publish tool answered. The host's refusals carry their code in the text
/// (`publish refused (refused): ...`); a transport fault says `publish failed:`.
pub(super) fn classify(error: &str) -> Fault {
    let low = error.to_ascii_lowercase();
    let why = settle::one_line(error, WHY_CHARS);
    if low.contains("declined pull requests")
        || low.contains("declined pushing")
        || low.contains("turned off")
    {
        return Fault::Park(why);
    }
    // A replacement that git refused because the branch moved on GitHub since HQ pushed it: the
    // rebase must not overwrite what someone else added, and a retry would be refused again.
    if low.contains("stale info") || low.contains("force-with-lease") {
        return Fault::Park(format!(
            "The branch changed on GitHub after HQ pushed it, so HQ did not overwrite it: {why}"
        ));
    }
    // A host older than HQ does not know a field of the request: the owner updates it, and the
    // same push then goes through. Parking would blame work that is fine.
    if low.contains("publish waiting:") && low.contains("older than hq") {
        return Fault::Owner(why);
    }
    if low.contains("is paused")
        || low.contains("pending_owner_approval")
        || [
            "authentication failed",
            "could not read username",
            "permission denied",
            "not logged in",
            "gh auth login",
            "bad credentials",
            "http 401",
            "http 403",
        ]
        .iter()
        .any(|m| low.contains(m))
    {
        return Fault::Owner(why);
    }
    if low.contains("publish refused (refused)") || low.contains("publish refused (invalid)") {
        return Fault::Park(why);
    }
    if later::out_of_reach(error) {
        return Fault::Host(why);
    }
    Fault::Transient(why)
}

/// What a publish answer that is not `published` says. A review that wants changes will say the
/// same again for an unchanged branch, so it parks the task instead of being retried.
pub(super) fn fault_of(v: &Value) -> Fault {
    let said = v["message"]
        .as_str()
        .unwrap_or("The push is waiting for your approval.");
    match v["status"].as_str() {
        Some("pending_owner_approval") => Fault::Owner(settle::one_line(said, WHY_CHARS)),
        Some("review_changes_needed" | "review_escalated") => {
            let findings = v["findings"]
                .as_array()
                .map(|f| {
                    f.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("; ")
                })
                .unwrap_or_default();
            Fault::Park(settle::one_line(
                &format!("The pre-PR review wants changes: {findings}. {said}"),
                WHY_CHARS,
            ))
        }
        _ => classify(said),
    }
}

pub(super) fn waiting(db: &hq_db::Database, reviewer: &str) -> Option<Waiting> {
    serde_json::from_str(&event_detail(db, reviewer, EVENT_PUBLISH_DEFERRED)?).ok()
}

/// Looks again later without counting a try: nothing was asked of the host this time.
pub(super) fn postpone(ctx: &Ctx<'_>, reviewer: &str, wait: &Waiting) -> Outcome {
    let state = Waiting {
        next_at: ctx.now + OWNER_POLL_SECS,
        ..wait.clone()
    };
    let _ = ctx.db.with_conn(|c| {
        registry::record_event(
            c,
            reviewer,
            EVENT_PUBLISH_DEFERRED,
            registry::ACTOR_HQ,
            serde_json::to_string(&state).ok().as_deref(),
        )?;
        registry::set_wake(c, reviewer, WAKE_PUBLISH_RETRY)
    });
    Outcome {
        deferred: true,
        ..Outcome::default()
    }
}

fn pr_summary(ctx: &Ctx<'_>, builder: &str) -> String {
    ctx.db
        .with_conn(|c| settle::done_report(c, builder))
        .ok()
        .flatten()
        .map(|r| settle::one_line(&r.summary, SUMMARY_CHARS))
        .unwrap_or_default()
}

/// Publishes the builder's branch for an approved review, now or when the earlier try is due.
pub(super) async fn publish(
    ctx: &Ctx<'_>,
    task: &Task,
    scope: &Scope,
    builder: &str,
    reviewer: &str,
) -> Outcome {
    let points = followups::points_of(ctx.db, reviewer);
    let closing = if points.is_empty() {
        "Reviewed by an independent helper with no open findings. Merging is left to the owner."
            .to_string()
    } else {
        followups::body_note(&points)
    };
    let mut args = json!({
        "title": format!("{}: {}", task.display_id, task.title),
        "body": format!("{}\n\n{closing}", pr_summary(ctx, builder)),
        CALLER_SESSION_ARG: builder,
    });
    // A rebased branch replaces the push it came from, and only while the remote is still there.
    if let Some(tip) = event_detail(ctx.db, builder, EVENT_REBASE)
        .and_then(|d| d.rsplit_once('@').map(|(_, sha)| sha.to_string()))
    {
        args[hq_tools::harness_session::publish::REPLACE_ARG] = json!(tip);
    }
    let fault = match ctx.ops.call(PUBLISH_TOOL, args).await {
        Ok(v) if v["status"] == "published" => {
            return published(ctx, task, scope, (builder, reviewer), &v).await;
        }
        Ok(v) => fault_of(&v),
        Err(e) => classify(&e.to_string()),
    };
    match fault {
        Fault::Park(why) => park(ctx, task, builder, &format!("The push was refused: {why}")).await,
        Fault::Transient(why) => defer(ctx, task, (builder, reviewer), Kind::Transient, &why).await,
        Fault::Owner(why) => defer(ctx, task, (builder, reviewer), Kind::Owner, &why).await,
        Fault::Host(why) => defer(ctx, task, (builder, reviewer), Kind::Host, &why).await,
    }
}

/// Keeps the approved review waiting: records when to look again and wakes for it then, or parks
/// the task when a limit is reached. The owner is told once when the wait needs them.
async fn defer(
    ctx: &Ctx<'_>,
    task: &Task,
    (builder, reviewer): (&str, &str),
    kind: Kind,
    why: &str,
) -> Outcome {
    let prior = waiting(ctx.db, reviewer);
    let attempts = prior
        .as_ref()
        .filter(|w| w.kind == kind)
        .map_or(1, |w| w.attempts + 1);
    let since = prior.as_ref().map_or(ctx.now, |w| w.since);
    let gave_up = match kind {
        Kind::Transient => attempts as usize > TRANSIENT_DELAYS_SECS.len(),
        Kind::Owner | Kind::Host => ctx.now - since > OWNER_WAIT_SECS,
    };
    if gave_up {
        let why = match kind {
            Kind::Transient => format!("The push kept failing after {attempts} tries: {why}"),
            Kind::Owner => format!("The push was still waiting for you after a day: {why}"),
            Kind::Host => format!("Its computer has been out of reach for a day: {why}"),
        };
        return park(ctx, task, builder, &why).await;
    }
    let delay = match kind {
        Kind::Transient => {
            TRANSIENT_DELAYS_SECS[(attempts as usize - 1).min(TRANSIENT_DELAYS_SECS.len() - 1)]
        }
        Kind::Owner | Kind::Host => OWNER_POLL_SECS,
    };
    let state = Waiting {
        kind,
        attempts,
        since,
        next_at: ctx.now + delay,
    };
    let _ = ctx.db.with_conn(|c| {
        registry::record_event(
            c,
            reviewer,
            EVENT_PUBLISH_DEFERRED,
            registry::ACTOR_HQ,
            serde_json::to_string(&state).ok().as_deref(),
        )?;
        registry::set_wake(c, reviewer, WAKE_PUBLISH_RETRY)
    });
    let mut out = Outcome {
        deferred: true,
        ..Outcome::default()
    };
    // Said when the wait begins, or when it turns into one that needs the owner; never again.
    let first_of_kind = prior.as_ref().is_none_or(|w| w.kind != kind);
    match (kind, first_of_kind) {
        (Kind::Owner, true) => out.notices.push(format!(
            "**Needs you: {} is approved, but its push is waiting.** {why} HQ publishes it as soon as that is settled and watches the pull request.",
            task.display_id
        )),
        (Kind::Transient, true) => out.digest.push(format!(
            "{} is approved; the push failed for now ({why}), so HQ tries again shortly.",
            task.display_id
        )),
        (Kind::Host, true) => out.digest.push(format!(
            "{} is approved; its computer is out of reach, so HQ publishes it once it is back.",
            task.display_id
        )),
        _ => {}
    }
    out
}

async fn published(
    ctx: &Ctx<'_>,
    task: &Task,
    scope: &Scope,
    (builder, reviewer): (&str, &str),
    done: &Value,
) -> Outcome {
    let url = done["url"].as_str().unwrap_or_default();
    let pr = parse_pr_url(url);
    if let Some((repo, n)) = &pr {
        // The approved review is tied to its pull request, so the CI result can score its lane.
        let _ = ctx
            .db
            .with_conn(|c| hq_db::review_outcomes::note_pr(c, builder, repo, *n));
    }
    let watching = pr.is_some_and(|(repo, n)| watch_pr(ctx, &repo, n, (scope, task)));
    set_task_status(ctx, task, t::STATUS_READY_FOR_REVIEW, None);
    if let Err(e) = ctx.ops.stop(builder).await {
        tracing::debug!(session = builder, error = %e, "pipeline: could not stop the published builder");
    }
    let watch_note = if watching {
        ""
    } else {
        " (no PR watch could be registered)"
    };
    // A CI fix updates the pull request that was already open: say that, not "published".
    let rebased = event_detail(ctx.db, builder, EVENT_REBASE);
    let line = match event_detail(ctx.db, builder, EVENT_CI_FIX) {
        _ if rebased.is_some() => format!(
            "{} rebased onto the default branch, reviewed and pushed to the same pull request: {url}. HQ is watching its checks again{watch_note}.",
            task.display_id
        ),
        Some(pr) => format!(
            "{} CI fix for {pr} reviewed and pushed: {url}. HQ is watching its checks again{watch_note}.",
            task.display_id
        ),
        None => format!(
            "{} approved and published: {url}{watch_note}.",
            task.display_id
        ),
    };
    let mut digest = vec![line];
    digest.extend(followups::file(
        ctx,
        task,
        &followups::points_of(ctx.db, reviewer),
    ));
    Outcome {
        digest,
        freed: true,
        ..Outcome::default()
    }
}

/// Starts watching the pull request on the computer the work was done on, so its checks are read
/// with that computer's own login (a phone hub has no `gh`). The watch keeps the branch and the
/// task, so a failing run is traced to the right branch whatever else is open in the repository,
/// and takes over what an earlier watch of this pull request learned (the last failure HQ tried
/// to fix), so the same error after a fix attempt is noticed.
fn watch_pr(ctx: &Ctx<'_>, repo: &str, number: u64, (scope, task): (&Scope, &Task)) -> bool {
    let already = pr_watches::watching(ctx.db)
        .unwrap_or_default()
        .iter()
        .any(|w| w.prs.iter().any(|p| p.repo == repo && p.number == number));
    if already {
        return true;
    }
    let prs = [pr_watches::WatchedPr {
        repo: repo.to_string(),
        number,
        state: "unknown".to_string(),
    }];
    let id = uuid::Uuid::new_v4().to_string();
    let before = pr_watches::latest_for(ctx.db, repo, number).ok().flatten();
    pr_watches::create(
        ctx.db,
        &pr_watches::NewWatch {
            id: &id,
            prs: &prs,
            host: Some(&scope.host),
            created_at: ctx.now,
            expires_at: ctx.now + WATCH_SECS,
            first_check_at: ctx.now + FIRST_CHECK_SECS,
            owner_thread: Some(ctx.thread),
            branch: Some(&scope.branch),
            task_id: Some(&task.display_id),
            last_signature: before.as_ref().and_then(|w| w.last_signature.as_deref()),
        },
        MAX_OPEN_WATCHES,
    )
    .is_ok()
}
