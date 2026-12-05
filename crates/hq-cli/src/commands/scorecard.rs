//! `hq scorecard`: write `HQ/Scorecard.md`, the vault note of counts that say whether HQ is
//! getting better, with the change since its last run. The daily daemon task `scorecard` calls the
//! same [`refresh`]. Counts only: nothing here reads a chat message, and nothing leaves the device.
//! The measures and where each comes from: `hq_tools::scorecard`.

use std::sync::Arc;

use anyhow::{Context, Result};
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_tools::scorecard::{self, Inputs, Snapshot};
use hq_vault::VaultClient;

/// Days each count looks back.
const WINDOW_DAYS: i64 = 7;

/// Read every measure and write the note. The tool registry is built only to learn the tool
/// names, so the "tools nobody calls" count has something to compare with.
pub fn refresh(db: &Database, config: &HqConfig) -> Result<Snapshot> {
    let vault = Arc::new(VaultClient::new(config.vault_path.clone()).context("open the vault")?);
    let registry = hq_mcp::registry::create_default_registry(
        vault.clone(),
        Arc::new(db.clone()),
        hq_core::skills_dir(&config.vault_path),
        config.vault_path.join("Agents"),
        Some(config),
    );
    let inputs = Inputs {
        now: chrono::Utc::now(),
        window_days: WINDOW_DAYS,
        skills_dir: Some(scorecard::skills_dir(&config.vault_path)),
        registered_tools: Some(registry.list().into_iter().map(|t| t.name).collect()),
    };
    scorecard::refresh(db, &vault, &inputs)
}

/// `hq scorecard [--print]`.
pub fn run(config: &HqConfig, print: bool) -> Result<()> {
    let db = Database::open(&config.db_path())?;
    let snapshot = refresh(&db, config)?;
    if print {
        for m in &snapshot.measures {
            let value = m
                .value
                .map_or("not measured".to_string(), |v| format!("{v:.1}"));
            println!("{:<44} {value:<14} {}", m.label, m.note);
        }
    } else {
        println!("Wrote {}", scorecard::NOTE_PATH);
    }
    Ok(())
}
