//! Every half hour: after a meeting, reads its notes document from the account's Drive, files one
//! note and holds the owner's actions as proposed tasks (`hq_tools::intake::meetings`). No model
//! is called, and only meetings from the day this was switched on are looked at.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use hq_core::config::{HqConfig, IntakeAccount};
use hq_db::Database;
use hq_tools::intake::Router;
use hq_tools::intake::gws::SystemGws;
use hq_tools::intake::meetings::{due, pass};
use hq_vault::VaultClient;
use tracing::{info, warn};

use crate::commands::start::daemon::TaskUnconfigured;

/// The accounts to search. Under the data saver only those `gws` reads on another computer: then
/// only the few kilobytes of each new document come here.
fn accounts(config: &HqConfig) -> Vec<IntakeAccount> {
    let mut accounts = config.intake.parsed();
    if config.saves_data() {
        accounts.retain(|a| a.host.is_some());
    }
    accounts
}

/// The names meeting notes may call the owner by.
pub(super) fn owner_names(config: &HqConfig) -> Vec<String> {
    let mut names = config.intake.owner_names.clone();
    if names.is_empty() {
        names.extend(
            config
                .companies
                .iter()
                .map(|c| c.identity.contact_name.clone()),
        );
    }
    names.retain(|n| !n.trim().is_empty());
    names
}

pub async fn run_meeting_notes(vault_path: &Path, db: &Database, config: &HqConfig) -> Result<()> {
    let accounts = accounts(config);
    if accounts.is_empty() {
        return Err(TaskUnconfigured("intake.accounts lists no account to read".into()).into());
    }
    let names = owner_names(config);
    if names.is_empty() {
        warn!("meeting-notes: intake.owner_names is empty, so no actions can be proposed");
    }
    let router = Router::new(
        Arc::new(db.clone()),
        Arc::new(VaultClient::new(vault_path.to_path_buf())?),
    );
    let now = chrono::Utc::now();
    let mut failed = Vec::new();
    let mut searched = 0;
    for account in &accounts {
        if !due(db, &account.label, now)? {
            continue;
        }
        searched += 1;
        match pass(&router, &SystemGws, account, &names, now).await {
            Ok(report) if report.landed + report.waiting > 0 => info!(
                account = %account.label,
                landed = report.landed,
                proposed = report.proposed,
                waiting = report.waiting,
                "meeting-notes: filed"
            ),
            Ok(_) => {}
            Err(e) => {
                warn!(account = %account.label, "meeting-notes: not searched: {e:#}");
                failed.push(format!("{e:#}"));
            }
        }
    }
    // A sleeping computer is ordinary; only nothing searched at all is a failed run.
    if searched > 0 && failed.len() == searched {
        anyhow::bail!(
            "no account's meeting notes could be searched: {}",
            failed[0]
        );
    }
    Ok(())
}
