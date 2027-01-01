//! HQ's look at itself: takes what `hq_panics` wrote down, compares the last day with the week
//! before (`hq_tools::kept::release`), looks ahead at the disks (`hq_tools::kept::room`) and checks
//! that its jobs and parts are running (`hq_tools::kept::running`). No model is called and nothing
//! leaves the device.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_tools::kept::{release, room, running};
use std::path::Path;

use super::self_watch_parts as parts;

pub async fn run_self_watch(vault_path: &Path, db: &Database, config: &HqConfig) -> Result<()> {
    let db = db.clone();
    let vault_path = vault_path.to_path_buf();
    let config = config.clone();
    let sign_ins = parts::sign_ins().await;
    tokio::task::spawn_blocking(move || {
        let now = chrono::Utc::now().timestamp();
        let panics = HqConfig::hq_dir().join(release::PANICS_FILE);
        if let Err(e) = release::take_panics(&db, &panics) {
            tracing::warn!(error = %e, "self-watch: panics not read");
        }
        release::pass(&db, &release::own_build(), now)?;
        let mut found = parts::look(&config, &vault_path, &db, now);
        found.extend(sign_ins);
        running::pass(&db, &found, now)?;
        let machines = hq_db::machines::list(&db)?;
        room::pass(&db, &room::readings(&vault_path, &machines, now), now)
    })
    .await?
}
