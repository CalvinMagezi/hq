//! Every few minutes, record what the coding agents on this machine and on configured `hq-host`
//! instances report about their own token use.

use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::Result;
use hq_db::Database;
use hq_tools::agent_host::{AgentHostError, Host};
use hq_tools::harness_usage_collect::{ScanReport, host_cursors, ingest_host_deltas};
use tracing::{debug, warn};

/// Maximum `host.usage` pages pulled per host in one periodic pass.
const MAX_HOST_PAGES: usize = 10;

/// What went wrong with each host the last time it was asked.
static LAST_TROUBLE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// Remembers how asking `host` went (`None` for well) and says whether that trouble is new. A
/// computer that sleeps all night fails the same way every five minutes: once in the log is enough.
fn is_new_trouble(host: &str, trouble: Option<&str>) -> bool {
    let mut last = LAST_TROUBLE.lock().unwrap_or_else(|e| e.into_inner());
    let last = last.get_or_insert_default();
    match trouble {
        None => {
            last.remove(host);
            false
        }
        Some(now) => last.insert(host.into(), now.into()).as_deref() != Some(now),
    }
}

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
            let synced = sync_host(&remote_db, &host);
            let trouble = synced.as_ref().err().map(|e| e.to_string());
            let new_trouble = is_new_trouble(host.name(), trouble.as_deref());
            match synced {
                Ok(report) if report.calls_recorded > 0 => {
                    debug!(
                        host = host.name(),
                        calls = report.calls_recorded,
                        sources = report.sources_read,
                        "host harness usage synced"
                    );
                }
                Ok(_) => {}
                Err(e) if new_trouble => {
                    warn!(host = host.name(), error = %e, "host harness usage sync failed")
                }
                Err(e) => {
                    debug!(host = host.name(), error = %e, "host harness usage sync still failing")
                }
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

#[cfg(test)]
mod tests {
    use super::is_new_trouble;

    #[test]
    fn a_computer_that_stays_away_is_logged_once_until_it_answers_or_fails_another_way() {
        let host = "trouble-test-host";
        assert!(is_new_trouble(host, Some("unreachable")));
        assert!(!is_new_trouble(host, Some("unreachable")));
        assert!(is_new_trouble(host, Some("refused")));
        assert!(!is_new_trouble(host, None));
        assert!(is_new_trouble(host, Some("refused")));
    }
}
