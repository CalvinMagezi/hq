//! Asks every host which build it runs, so the owner's chat can be told about a host that is behind
//! or not answering without anyone calling a tool. It rides the `lane-quotas` tick (which already
//! reaches every host on a timer) and asks each host one small `host.status` question every ten
//! minutes, side by side, each bounded (and, in the same pass, for the machine registry's facts,
//! sooner while a machine is outside its targets). Nothing leaves the device: the answers go to one table, and
//! a host that is behind HQ for a day, far behind it, or too old for something is updated by HQ
//! itself (`host_update::keep`), or raised once in Needs you when it cannot be. Whether every
//! computer answers and is current is checked here too (`kept::computers`).

use anyhow::Result;
use hq_db::Database;
use std::sync::atomic::{AtomicI64, Ordering};

/// How often the hosts are asked.
const INTERVAL_SECS: i64 = 10 * 60;
/// How often they are asked again while a machine is outside its targets (a full disk, a flat
/// battery), so the registry notices it recover or worsen without waiting out the full interval.
const BREACH_INTERVAL_SECS: i64 = 2 * 60;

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
    let (breach, readings) =
        tokio::task::spawn_blocking(move || match hq_tools::agent_host::all_hosts() {
            Ok(hosts) => {
                let readings = hq_tools::host_builds::refresh(&db, hosts.clone());
                // The same question, the same rhythm: each machine's typed facts for the registry.
                (hq_tools::machines::refresh(&db, hosts), Some(readings))
            }
            Err(e) => {
                tracing::warn!(error = %e, "host-builds: hosts not listed");
                (false, None)
            }
        })
        .await?;
    if breach {
        NEXT_AT.store(now + BREACH_INTERVAL_SECS, Ordering::Relaxed);
    }
    // Then checks that every computer answers and is current (`kept::computers`), from what they
    // answered just now, and says so, once, about one the owner has to see to.
    let db = db_for_items;
    tokio::task::spawn_blocking(move || {
        let own = hq_tools::host_builds::Build::own();
        let now = chrono::Utc::now().timestamp();
        let found = readings
            .and_then(|r| {
                hq_tools::kept::computers::pass(&db, &r, &own, now)
                    .map_err(|e| tracing::warn!(error = %e, "kept: computers not checked"))
                    .ok()
            })
            .unwrap_or_default();
        match hq_tools::host_builds::behind::pass(&db, &own, &found.stuck, now) {
            Ok((raised, settled)) if raised > 0 || settled > 0 => {
                tracing::debug!(raised, settled, "host-behind: pass done")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "host-behind: pass failed"),
        }
        // And brings the ones on other computers up to date, while nothing is working there.
        let kept = hq_tools::agent_host::all_hosts().and_then(|hosts| {
            let now = chrono::Utc::now().timestamp();
            let db = std::sync::Arc::new(db);
            hq_tools::host_update::keep::pass(&db, hosts, &own, &found.update, now)
        });
        if let Err(e) = kept {
            tracing::warn!(error = %e, "host-keep: pass failed");
        }
    })
    .await?;
    Ok(())
}
