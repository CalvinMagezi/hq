//! Asks each computer with live work (a job card in force, a pipeline CI watch) to stay awake, and
//! lets go of the ones with none. It rides the session supervisor's one-minute tick; the host keeps
//! the hold as a lease of a few minutes, so a minute is a comfortable renewal. Blocking calls
//! (ssh, the gate) run on the blocking pool, side by side and bounded, so a laptop that is asleep
//! costs the tick nothing. See `hq_tools::awake_hold`.

use anyhow::Result;
use hq_db::Database;

pub async fn run_awake_holds(db: &Database) -> Result<()> {
    let db = db.clone();
    let report = tokio::task::spawn_blocking(move || {
        hq_tools::awake_hold::pass(
            &db,
            &|name| hq_tools::agent_host::host(name),
            chrono::Utc::now().timestamp(),
        )
    })
    .await?;
    if !report.held.is_empty() || !report.released.is_empty() {
        tracing::debug!(
            held = ?report.held,
            released = ?report.released,
            "awake-holds: pass done"
        );
    }
    Ok(())
}
