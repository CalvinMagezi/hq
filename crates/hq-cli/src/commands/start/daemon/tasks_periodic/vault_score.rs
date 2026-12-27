//! `vault-score`: once a week, run the owner's question sheet through each read path and save the
//! places beside it (`hq vault score` does the same by hand). Nothing runs where no sheet is kept,
//! or while the machine is hot or a phone is off its charger. Off with `daemon.vault_score: false`.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use tracing::info;

use crate::commands::vault_score;

pub async fn run_vault_score(db: &Database, config: &HqConfig) -> Result<()> {
    if !config.daemon.vault_score
        || config.profile.is_lite()
        || !vault_score::due(&config.vault_path, chrono::Local::now().date_naive())
        || !hq_tools::night::hub_may_work_hard()
    {
        return Ok(());
    }
    let score = vault_score::refresh(db, config, None).await?;
    info!(saved = %score.saved, "vault-score: wrote the result");
    Ok(())
}
