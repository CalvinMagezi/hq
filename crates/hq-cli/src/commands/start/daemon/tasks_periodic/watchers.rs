//! Watches (`watcher`): once a minute, look at the ones that are due and say what happened
//! (`hq_tools::watcher::sweep`). One small query when nothing is watched. No model call; a look
//! goes only to the site, computer, note or connected app the watch names.

use anyhow::Result;
use hq_db::Database;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A pass still running (a slow site, a sleeping computer). The next tick skips it.
static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

pub async fn run_watchers(vault_path: &Path, db: &Database) -> Result<()> {
    if hq_db::watches::open(db)?.is_empty() {
        return Ok(());
    }
    if IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let db = db.clone();
    let senses = hq_tools::watcher::senses(
        Arc::new(hq_tools_web::web::WatchReach),
        hq_tool_catalogue::watch_apps(vault_path.to_path_buf()),
        vault_path.to_path_buf(),
    );
    // Detached, so one slow site never holds up the scheduler. What a watch says is keyed by
    // watch and firing, so a pass that outlives its tick adds nothing twice.
    tokio::task::spawn_blocking(move || {
        match hq_tools::watcher::sweep(&db, &senses, chrono::Utc::now().timestamp()) {
            Ok(s) if s.fired > 0 || s.ended > 0 => {
                tracing::info!(
                    looked = s.looked,
                    fired = s.fired,
                    ended = s.ended,
                    "watchers: swept"
                )
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "watchers: pass failed"),
        }
        IN_FLIGHT.store(false, Ordering::Release);
    });
    Ok(())
}
