//! Asks every host which build it runs, so the owner's chat can be told about a host that is behind
//! or not answering without anyone calling a tool. It rides the `lane-quotas` tick (which already
//! reaches every host on a timer) and asks each host one small `host.status` question every ten
//! minutes, side by side, each bounded. Nothing leaves the device: the answers go to one table, and
//! a host that is far behind HQ (or refused a call for being too old) is raised once in Needs you.

use anyhow::Result;
use hq_db::Database;
use std::sync::atomic::{AtomicI64, Ordering};

/// How often the hosts are asked.
const INTERVAL_SECS: i64 = 10 * 60;

/// Unix seconds before which the hosts are not asked again. Set after every attempt, answered or
/// not, so a laptop that sleeps is tried once per interval.
static NEXT_AT: AtomicI64 = AtomicI64::new(0);

pub async fn run_host_builds(db: &Database) -> Result<()> {
    let now = chrono::Utc::now().timestamp();
    if now < NEXT_AT.load(Ordering::Relaxed) {
        return Ok(());
    }
    NEXT_AT.store(now + INTERVAL_SECS, Ordering::Relaxed);
    let db_for_items = db.clone();
    let db = db.clone();
    tokio::task::spawn_blocking(move || match hq_tools::agent_host::all_hosts() {
        Ok(hosts) => hq_tools::host_builds::refresh(&db, hosts),
        Err(e) => tracing::warn!(error = %e, "host-builds: hosts not listed"),
    })
    .await?;
    // Then says so, once, about a computer whose host is older than HQ.
    let db = db_for_items;
    tokio::task::spawn_blocking(move || {
        let own = hq_tools::host_builds::Build::own();
        match hq_tools::host_builds::behind::pass(&db, &own, chrono::Utc::now().timestamp()) {
            Ok((raised, settled)) if raised > 0 || settled > 0 => {
                tracing::debug!(raised, settled, "host-behind: pass done")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "host-behind: pass failed"),
        }
    })
    .await?;
    Ok(())
}
