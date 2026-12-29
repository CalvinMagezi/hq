//! Background runs on the owner's computers (`host_run` with `background: true`): on the session
//! supervisor's minute tick, notice the ones that ended, post one line each in the main chat, and
//! remove their panes a day later (`hq_tools::host_run::jobs::sweep`). Costs one small query when
//! no job is open. The same tick delivers the helper stops Stop everything could not at the press.
//! Nothing leaves the device but the host calls themselves.

use anyhow::Result;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_tools::harness_session::owed_stops;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A pass still running (a laptop that is asleep can hold a host call for a while). The next tick
/// skips rather than piling up, and the supervisor that shares the tick never waits for it.
static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

pub async fn run_host_jobs(db: &Database) -> Result<()> {
    let now = chrono::Utc::now().timestamp();
    let keep = hq_tools::host_run::jobs::KEEP_ENDED_SECS;
    if hq_db::host_jobs::running(db)?.is_empty()
        && hq_db::host_jobs::to_remove(db, now - keep)?.is_empty()
        && !owed_stops::any(db)?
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
        deliver_owed_stops(&Arc::new(db));
        IN_FLIGHT.store(false, Ordering::Release);
    });
    Ok(())
}

/// Stops the helpers Stop everything could not reach, and says so in one Inbox line.
fn deliver_owed_stops(db: &Arc<Database>) {
    let delivered = match owed_stops::deliver(db) {
        Ok(0) => return,
        Ok(n) => n,
        Err(e) => return tracing::warn!(error = %e, "stop everything: owed stops not tried"),
    };
    let helpers = if delivered == 1 {
        "1 helper".to_string()
    } else {
        format!("{delivered} helpers")
    };
    let item = ValueItem::new(
        "stop_everything",
        ValueKind::Fyi,
        "A computer answered: the rest is stopped",
        format!(
            "HQ stopped {helpers} it could not reach when you pressed Stop everything. Stopped helpers keep their work and can be resumed."
        ),
    )
    .owner_only(true)
    .with_link("/helpers");
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(error = %e, "stop everything: the Inbox line was not written");
    }
}
