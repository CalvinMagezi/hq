//! CI watches (`pr_watch`): on the session supervisor's minute tick, read the pull requests of
//! every watch that is due through the owner's computer and tell the owner once when they settle
//! (`hq_tools::pr_watch::sweep`). Costs one small query when no watch is running. No model call;
//! nothing leaves the device but the host calls themselves.

use anyhow::Result;
use hq_db::Database;
use std::sync::atomic::{AtomicBool, Ordering};

/// A pass still running (a laptop that is asleep can hold a host call for a while). The next tick
/// skips rather than piling up, and the supervisor that shares the tick never waits for it.
static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

pub async fn run_pr_watch(db: &Database) -> Result<()> {
    if hq_db::pr_watches::watching(db)?.is_empty() {
        return Ok(());
    }
    if IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let db = db.clone();
    // Detached on purpose: a watch ends once (`pr_watches::end` claims the row) and what it says
    // is keyed by watch and event, so a slow pass may finish after the tick that started it.
    tokio::task::spawn_blocking(move || {
        let resolve = |name: Option<&str>| hq_tools::agent_host::host(name);
        match hq_tools::pr_watch::sweep(&db, &resolve, chrono::Utc::now().timestamp()) {
            Ok(s) if s.pinged > 0 || s.finished > 0 => {
                tracing::info!(
                    read = s.read,
                    pinged = s.pinged,
                    finished = s.finished,
                    "pr-watch: swept"
                )
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "pr-watch: pass failed"),
        }
        IN_FLIGHT.store(false, Ordering::Release);
    });
    Ok(())
}
