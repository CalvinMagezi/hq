//! Every few minutes, record what the coding agents on this machine and on configured `hq-host`
//! instances report about their own token use.

use anyhow::Result;
use hq_db::Database;
use hq_tools::agent_host::{AgentHostError, Host};
use hq_tools::harness_usage_collect::{ScanReport, host_cursors, ingest_host_deltas};
use tracing::{debug, warn};

/// Maximum `host.usage` pages pulled per host in one periodic pass.
const MAX_HOST_PAGES: usize = 10;

/// Pulls incremental harness usage deltas from one `hq-host` into `task_outcomes`.
pub fn sync_host(db: &Database, host: &Host) -> Result<ScanReport> {
    let host_name = host.name();
    let mut total = ScanReport::default();
    for _ in 0..MAX_HOST_PAGES {
        let cursors = host_cursors(db, host_name)?;
        let reply = match host.usage_deltas(&cursors, hq_host::DEFAULT_USAGE_LIMIT) {
            Ok(r) => r,
            Err(AgentHostError::Api { code, .. })
                if code == "unsupported" || code == "unknown_method" =>
            {
                break;
            }
            Err(e) => return Err(e.into()),
        };
        let has_more = reply.has_more && !reply.events.is_empty();
        let batch = ingest_host_deltas(db, host_name, &reply)?;
        total.sources_read += batch.sources_read;
        total.calls_recorded += batch.calls_recorded;
        if !has_more {
            break;
        }
    }
    Ok(total)
}

pub async fn run_harness_usage(db: &Database) -> Result<()> {
    let local_db = db.clone();
    if let Some(home) = dirs::home_dir() {
        // Reads files and SQLite databases, so it stays off the runtime threads.
        match tokio::task::spawn_blocking(move || {
            hq_tools::harness_usage_collect::scan(&local_db, &home)
        })
        .await
        {
            Ok(Ok(report)) if report.calls_recorded > 0 => {
                debug!(
                    calls = report.calls_recorded,
                    sources = report.sources_read,
                    "harness usage recorded"
                );
            }
            Ok(Ok(_)) => {}
            Ok(Err(e)) => warn!(error = %e, "harness usage scan failed"),
            Err(e) => warn!(error = %e, "harness usage scan was cancelled"),
        }
    }

    let remote_db = db.clone();
    match tokio::task::spawn_blocking(move || {
        let hosts = match hq_tools::agent_host::all_hosts() {
            Ok(h) => h,
            Err(e) => {
                warn!(error = %e, "harness usage: could not enumerate configured hosts");
                return;
            }
        };
        for host in hosts {
            match sync_host(&remote_db, &host) {
                Ok(report) if report.calls_recorded > 0 => {
                    debug!(
                        host = host.name(),
                        calls = report.calls_recorded,
                        sources = report.sources_read,
                        "host harness usage synced"
                    );
                }
                Ok(_) => {}
                Err(e) => warn!(host = host.name(), error = %e, "host harness usage sync failed"),
            }
        }
    })
    .await
    {
        Ok(()) => {}
        Err(e) => warn!(error = %e, "host harness usage sync task was cancelled"),
    }
    Ok(())
}
