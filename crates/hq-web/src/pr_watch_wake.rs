//! Web half of the reactive `pr_watch`: when a watch settles the daemon leaves a wake
//! (`hq_db::pr_watch_wakes`); this pass claims it and either re-runs a flaked CI (bounded, see
//! `hq_tools::pr_watch::react`) or starts a turn in the chat that made the watch, with the failing
//! checks and bounded failure output framed as untrusted data, or with a request to check
//! mergeability once CI is green. The turn can propose and show cards; a merge still waits for
//! the owner's approval card. A wake is claimed before acting, and a busy chat gets it handed back.

use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

use hq_db::pr_watch_wakes as wakes;
use hq_tools::pr_watch::react::{self, GhAccess, Resolved};

use crate::WsState;

const PASS_EVERY: Duration = Duration::from_secs(15);
const MODE: &str = "pr_watch";

pub(crate) fn spawn_pr_watch_wake(state: Arc<WsState>) {
    tokio::spawn(async move {
        let mut pass = tokio::time::interval(PASS_EVERY);
        loop {
            pass.tick().await;
            run_pass(&state).await;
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
            if !crate::session_driver::chat_is_open(state, &thread) {
                let _ = wakes::finish(&state.db, &wake.id, "chat_gone");
                return;
            }
            let mut meta = json!({
                "mode": MODE,
                "pr": wake.pr(),
                "outcome": wake.outcome,
                "sha": wake.sha,
            });
            if wake.outcome == wakes::FAILED {
                // The prompt carries CI output: the turn starts tainted.
                meta["untrusted_source"] = json!("CI failure output");
            }
            match crate::ws::start_driver_turn(state, &thread, prompt, meta).await {
                crate::ws::DriverStart::Started => {
                    let _ = wakes::finish(&state.db, &wake.id, "turn");
                    crate::session_driver::broadcast_sync(state, &thread);
                }
                crate::ws::DriverStart::Busy | crate::ws::DriverStart::NoConfig => {
                    let _ = wakes::release(&state.db, &wake.id);
                }
                crate::ws::DriverStart::Refused => {
                    let _ = wakes::finish(&state.db, &wake.id, "refused");
                }
            }
        }
    }
}
