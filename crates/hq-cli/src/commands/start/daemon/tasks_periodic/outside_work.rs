//! `outside-work`: once an hour, look at the pull requests of the owner's repositories and record
//! which task each belongs to (`hq_tools::work_sweep`). Reads GitHub only, changes no task and
//! blocks no merge; no model. Off with `daemon.outside_work: false`.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use tracing::info;

pub async fn run_outside_work(db: &Database, config: &HqConfig) -> Result<()> {
    if !config.daemon.outside_work {
        return Ok(());
    }
    let swept = hq_tools::work_sweep::run(db, config).await?;
    if swept.unheld > 0 || swept.failed > 0 {
        info!(
            matched = swept.matched,
            unheld = swept.unheld,
            unnamed = swept.unnamed,
            failed = swept.failed,
            "outside-work: swept"
        );
    }
    Ok(())
}
