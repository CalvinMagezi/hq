//! Web half of the reactive `pr_watch`: when a watch settles the daemon leaves a wake
//! (`hq_db::pr_watch_wakes`); this pass claims it and either re-runs a flaked CI (bounded, see
//! `hq_tools::pr_watch::react`) or starts a turn in the chat that made the watch, with the failing
//! checks and bounded failure output framed as untrusted data. A real failure on a pull request
//! HQ published starts no turn either: the pipeline's CI-fix state machine
//! (`session_driver::pipeline::ci_fix`) starts one fix helper on the pull request's own branch, or
//! stops and says why, under three guards that never let it loop. Only what it cannot trace falls
//! back to a turn. A green wake starts no turn at all: `green` reads the pull request and raises
//! the owner's merge card itself. A merge always waits for that card. A wake is claimed before
//! acting, and a busy chat gets it handed back.

pub(crate) mod green;

use serde_json::json;
use std::sync::Arc;

use hq_db::pr_watch_wakes as wakes;
use hq_tools::pr_watch::react::{self, GhAccess, Resolved};

use crate::WsState;

const MODE: &str = "pr_watch";

pub(crate) fn spawn_pr_watch_wake(state: Arc<WsState>) {
    tokio::spawn(async move {
        let mut changes = state.db.changes();
        loop {
            run_pass(&state).await;
            // A wake is written by the watcher that saw the CI result, which wakes this at once.
            let next =
                hq_db::pr_watch_wakes::next_due_in(&state.db, chrono::Utc::now().timestamp());
            changes
                .wait(hq_db::changes::sleep_until(
                    next,
                    hq_db::changes::IDLE_FALLBACK,
                ))
                .await;
        }
    });
}

async fn run_pass(state: &Arc<WsState>) {
    let now = chrono::Utc::now().timestamp();
    // Most passes find nothing: one cheap query.
    if !wakes::any_due(&state.db, now) {
        return;
    }
    let claimed = match wakes::claim(&state.db, now) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "pr-watch wake: claim failed");
            return;
        }
    };
    for wake in claimed {
        deliver(state, &wake, now).await;
    }
    let _ = wakes::prune(&state.db, now - 7 * 24 * 3600);
}

async fn deliver(state: &Arc<WsState>, wake: &wakes::Wake, now: i64) {
    if wake.outcome == wakes::GREEN {
        return deliver_green(state, &green::HostReader, wake, now).await;
    }
    let resolved = match react::resolve(&state.db, &GhAccess, wake, now).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(pr = %wake.pr(), error = %e, "pr-watch wake: could not resolve");
            let _ = wakes::finish(&state.db, &wake.id, "error");
            return;
        }
    };
    match resolved {
        None => {
            let _ = wakes::finish(&state.db, &wake.id, "no_chat");
        }
        Some(Resolved::Rerun { .. }) => {
            let _ = wakes::finish(&state.db, &wake.id, "rerun");
        }
        Some(Resolved::Turn { thread, prompt }) => {
            start_turn(state, wake, &thread, prompt, now).await;
        }
        Some(Resolved::Real {
            thread,
            prompt,
            tail,
        }) => {
            if !crate::session_driver::chat_is_open(state, &thread) {
                let _ = wakes::finish(&state.db, &wake.id, "chat_gone");
                return;
            }
            match crate::session_driver::ci_fix_on_failure(state, &GhAccess, wake, &thread, &tail)
                .await
            {
                crate::session_driver::CiFixReaction::Handled { done_as, say } => {
                    let _ = wakes::finish(&state.db, &wake.id, done_as);
                    if let Some(line) = say {
                        crate::ws::post_assistant_message(
                            state,
                            &thread,
                            &line,
                            &json!({"kind": "pr_watch_ci_fix", "pr": wake.pr(), "outcome": done_as}),
                        );
                    }
                    crate::session_driver::broadcast_sync(state, &thread);
                }
                crate::session_driver::CiFixReaction::Fallback => {
                    start_turn(state, wake, &thread, prompt, now).await;
                }
                // Left claimed: it is handed out again once the claim goes stale.
                crate::session_driver::CiFixReaction::Later => {}
            }
        }
    }
}

/// The turn in the owning chat, with the failure framed as untrusted data.
async fn start_turn(
    state: &Arc<WsState>,
    wake: &wakes::Wake,
    thread: &str,
    prompt: String,
    now: i64,
) {
    if !crate::session_driver::chat_is_open(state, thread) {
        let _ = wakes::finish(&state.db, &wake.id, "chat_gone");
        return;
    }
    let meta = build_wake_meta(&state.db, wake, thread, now);
    match crate::ws::start_driver_turn(state, thread, prompt, meta).await {
        crate::ws::DriverStart::Started => {
            let _ = wakes::finish(&state.db, &wake.id, "turn");
            crate::session_driver::broadcast_sync(state, thread);
        }
        crate::ws::DriverStart::Busy | crate::ws::DriverStart::NoConfig => {
            let _ = wakes::release(&state.db, &wake.id);
        }
        crate::ws::DriverStart::Refused => {
            let _ = wakes::finish(&state.db, &wake.id, "refused");
        }
    }
}

/// A green wake: no turn. The merge card and its one line (`green::decide`), then the wake is done.
async fn deliver_green(
    state: &Arc<WsState>,
    reader: &dyn green::Reader,
    wake: &wakes::Wake,
    now: i64,
) {
    let Some(thread) = wake.owner_thread.as_deref() else {
        let _ = wakes::finish(&state.db, &wake.id, "no_chat");
        return;
    };
    if !crate::session_driver::chat_is_open(state, thread) {
        let _ = wakes::finish(&state.db, &wake.id, "chat_gone");
        return;
    }
    let mut decision = green::decide(&state.db, reader, wake, thread).await;
    if decision.rebase {
        // A conflicted pull request HQ made gets one rebase helper before the owner is told. It
        // starts whatever the chat is doing: its notice, if any, is posted as the pipeline's are.
        match crate::session_driver::ci_fix_on_conflict(state, wake, thread).await {
            crate::session_driver::CiFixReaction::Handled { done_as, say } => {
                let _ = wakes::finish(&state.db, &wake.id, done_as);
                if let Some(line) = say {
                    crate::ws::post_assistant_message(
                        state,
                        thread,
                        &line,
                        &json!({"kind": "pr_watch_green", "pr": wake.pr(), "outcome": done_as}),
                    );
                }
                crate::session_driver::broadcast_sync(state, thread);
                return;
            }
            crate::session_driver::CiFixReaction::Fallback => decision.rebase = false,
            crate::session_driver::CiFixReaction::Later => return,
        }
    }
    let busy = state.active_chat_turns.read().await.contains_key(thread);
    if busy && decision.say_is_the_news {
        // The notice would land in the middle of the reply the owner is reading: try again after.
        let _ = wakes::release(&state.db, &wake.id);
        return;
    }
    if decision.rearm {
        react::rearm(&state.db, wake, thread, now);
    }
    let _ = wakes::finish(&state.db, &wake.id, decision.done_as);
    // Beside a card the line is best effort: a reply is running, the card is the news.
    if let Some(line) = decision.say.filter(|_| !busy) {
        crate::ws::post_assistant_message(
            state,
            thread,
            &line,
            &json!({"kind": "pr_watch_green", "pr": wake.pr(), "outcome": decision.done_as}),
        );
        crate::session_driver::broadcast_sync(state, thread);
    }
}

/// Build the driver metadata for a `pr_watch` wake turn, attaching an S1
/// `InternalRepoEvent::CiFailure` when the wake is a CI failure on a known `hq/*` branch.
pub(crate) fn build_wake_meta(
    db: &hq_db::Database,
    wake: &wakes::Wake,
    thread: &str,
    now: i64,
) -> serde_json::Value {
    let mut meta = json!({
        "mode": MODE,
        "pr": wake.pr(),
        "outcome": wake.outcome,
        "sha": wake.sha,
    });
    if wake.outcome == wakes::FAILED {
        // The prompt carries CI output: the turn starts tainted as an internal CI failure.
        meta["untrusted_source"] = json!(hq_agent::governance::INTERNAL_CI_FAILURE_SOURCE);
        if let Some(branch) = ci_failure_hq_branch(db, thread, wake, now) {
            meta["internal_repo_event"] = json!({
                "kind": "ci_failure",
                "repo": wake.repo,
                "pr": wake.number.to_string(),
                "branch": branch,
            });
        }
    }
    meta
}

/// Resolve the `hq/*` branch for a failing PR from HQ's own records: the watch row that woke us,
/// then a builder whose last commit is the commit CI failed on. Never "the latest checkout of the
/// repository": with several pull requests open that names another one's branch. Last of all, an
/// active job card on this chat for the repository.
fn ci_failure_hq_branch(
    db: &hq_db::Database,
    thread: &str,
    wake: &wakes::Wake,
    now: i64,
) -> Option<String> {
    if let Some(branch) = crate::session_driver::ci_fix_branch(db, wake) {
        return Some(branch);
    }
    let scope = format!("web:{thread}");
    hq_db::job_cards::active_for_scope(db, &scope, now)
        .ok()
        .flatten()
        .filter(|card| {
            card.repo.eq_ignore_ascii_case(&wake.repo)
                && hq_agent::governance::is_hq_branch(&card.branch)
        })
        .map(|card| card.branch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_wake(outcome: &str) -> wakes::Wake {
        wakes::Wake {
            id: "w1".into(),
            watch_id: "pw1".into(),
            owner_thread: Some("th-1".into()),
            repo: "acme/app".into(),
            number: 42,
            outcome: outcome.into(),
            sha: "abc1234".into(),
            attempt: 1,
            checks: vec!["clippy".into()],
            others: vec![],
            host: None,
            created_at: 1000,
        }
    }

    #[test]
    fn failed_wake_with_active_job_card_wires_ci_failure_internal_repo_event() {
        let db = hq_db::Database::open_memory().unwrap();
        let now = 1_000;
        hq_db::job_cards::create(
            &db,
            "web:th-1",
            ("/work/app", "local", "acme/app", "hq/fix-ci"),
            (3600, 4),
            now,
        )
        .unwrap();

        let meta = build_wake_meta(&db, &sample_wake(wakes::FAILED), "th-1", now + 10);
        assert_eq!(
            meta["untrusted_source"],
            hq_agent::governance::INTERNAL_CI_FAILURE_SOURCE
        );
        assert_eq!(meta["internal_repo_event"]["kind"], "ci_failure");
        assert_eq!(meta["internal_repo_event"]["repo"], "acme/app");
        assert_eq!(meta["internal_repo_event"]["pr"], "42");
        assert_eq!(meta["internal_repo_event"]["branch"], "hq/fix-ci");

        let record = crate::ws::TurnRecord::with_driver(meta);
        assert_eq!(
            record.internal_repo_event(),
            Some(hq_agent::governance::InternalRepoEvent::CiFailure {
                repo: "acme/app".into(),
                pr: "42".into(),
                branch: "hq/fix-ci".into(),
            })
        );
    }

    #[test]
    fn with_two_pull_requests_open_the_failing_one_is_traced_by_its_commit_not_the_latest_checkout()
    {
        let db = hq_db::Database::open_memory().unwrap();
        db.with_conn(|c| {
            for (id, branch, head) in [("hs-a", "hq/a", "aaa1111"), ("hs-b", "hq/b", "bbb2222")] {
                hq_db::session_checkouts::record(
                    c,
                    &hq_db::session_checkouts::NewCheckout {
                        session_id: id,
                        folder: "/work/app",
                        worktree: None,
                        repo: None,
                        branch: Some(branch),
                        detached: None,
                        owns: &[],
                        head: Some(head),
                    },
                )?;
            }
            Ok(())
        })
        .unwrap();
        let mut wake = sample_wake(wakes::FAILED);
        wake.sha = "aaa1111".into();
        let meta = build_wake_meta(&db, &wake, "th-1", 1_000);
        assert_eq!(
            meta["internal_repo_event"]["branch"], "hq/a",
            "hq/b was recorded later but is another pull request's branch"
        );
        // Nothing traces the commit: no branch is guessed.
        wake.sha = "zzz9999".into();
        let meta = build_wake_meta(&db, &wake, "th-1", 1_000);
        assert!(meta.get("internal_repo_event").is_none());
    }

    #[test]
    fn green_wake_does_not_attach_ci_failure_event() {
        let db = hq_db::Database::open_memory().unwrap();
        let meta = build_wake_meta(&db, &sample_wake(wakes::GREEN), "th-1", 1_000);
        assert!(meta.get("internal_repo_event").is_none());
        let record = crate::ws::TurnRecord::with_driver(meta);
        assert_eq!(record.internal_repo_event(), None);
    }
}
