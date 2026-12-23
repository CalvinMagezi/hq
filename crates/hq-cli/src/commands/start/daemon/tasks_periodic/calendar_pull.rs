//! Every half hour: copies the listed accounts' calendars to this device (`intake.accounts`).
//! Reads only, through `gws` here or on a named computer. It runs under the data saver too: a few
//! kilobytes, and the morning brief needs them.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_tools::intake::gws::SystemGws;
use tracing::{info, warn};

use crate::commands::start::daemon::TaskUnconfigured;

pub async fn run_calendar_pull(db: &Database, config: &HqConfig) -> Result<()> {
    let accounts = config.intake.parsed();
    if accounts.is_empty() {
        return Err(TaskUnconfigured("intake.accounts lists no account".into()).into());
    }
    let pulled =
        hq_tools::intake::calendar::pull(db, &SystemGws, &accounts, chrono::Utc::now()).await?;
    info!(
        events = pulled.events,
        removed = pulled.removed,
        "calendar-pull: calendar copied"
    );
    for (account, why) in &pulled.failed {
        warn!(%account, "calendar-pull: not read: {why}");
    }
    // A sleeping computer is ordinary; only nothing read at all is a failed run.
    if pulled.failed.len() == accounts.len() {
        anyhow::bail!("no calendar account could be read: {}", pulled.failed[0].1);
    }
    Ok(())
}
