//! `scorecard`: once a day, rewrite `HQ/Scorecard.md` from local counts (`hq scorecard` does the
//! same by hand). It reads the ledger, the inbox, the helper registry, the tool log and the skills
//! audit file as aggregates; no chat text, no model, nothing leaves the device. Off with
//! `daemon.scorecard: false`.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use tracing::info;

pub async fn run_scorecard(db: &Database, config: &HqConfig) -> Result<()> {
    if !config.daemon.scorecard {
        return Ok(());
    }
    let snapshot = crate::commands::scorecard::refresh(db, config)?;
    let measured = snapshot
        .measures
        .iter()
        .filter(|m| m.value.is_some())
        .count();
    info!(
        measured,
        total = snapshot.measures.len(),
        "scorecard: wrote the vault note"
    );
    Ok(())
}
