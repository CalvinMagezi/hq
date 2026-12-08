//! Background runs on the owner's computers (`host_run` with `background: true`): on the session
//! supervisor's minute tick, notice the ones that ended, post one line each in the main chat, and
//! remove their panes a day later (`hq_tools::host_run::jobs::sweep`). Costs one small query when
//! no job is open. Nothing leaves the device but the host calls themselves.

use anyhow::Result;
use hq_db::Database;
use std::sync::atomic::{AtomicBool, Ordering};

/// A pass still running (a laptop that is asleep can hold a host call for a while). The next tick
/// skips rather than piling up, and the supervisor that shares the tick never waits for it.
static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

pub async fn run_host_jobs(db: &Database) -> Result<()> {
    let now = chrono::Utc::now().timestamp();
    let keep = hq_tools::host_run::jobs::KEEP_ENDED_SECS;
    if hq_db::host_jobs::running(db)?.is_empty()
        && hq_db::host_jobs::to_remove(db, now - keep)?.is_empty()
    {
        return Ok(());
    }
    if IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let db = db.clone();
    // Detached on purpose: ending a job twice is impossible (`host_jobs::end` claims the row and the
    // chat line is posted once), so a slow pass may finish after the tick that started it.
    tokio::task::spawn_blocking(move || {
        let resolve = |name: &str| hq_tools::agent_host::host(Some(name));
        match hq_tools::host_run::jobs::sweep(&db, &resolve, chrono::Utc::now().timestamp()) {
            Ok(s) if s.ended > 0 || s.removed > 0 => {
                tracing::info!(ended = s.ended, removed = s.removed, "host-jobs: swept")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "host-jobs: pass failed"),
        }
        IN_FLIGHT.store(false, Ordering::Release);
    });
    Ok(())
}
