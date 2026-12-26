//! HQ's look at itself: takes what `hq_panics` wrote down, compares the last day with the week
//! before (`hq_tools::kept::release`) and looks ahead at the disks (`hq_tools::kept::room`). No
//! model is called and nothing leaves the device.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_tools::kept::{release, room};
use std::path::Path;

pub async fn run_self_watch(vault_path: &Path, db: &Database) -> Result<()> {
    let db = db.clone();
    let vault_path = vault_path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let now = chrono::Utc::now().timestamp();
        let panics = HqConfig::hq_dir().join(release::PANICS_FILE);
        if let Err(e) = release::take_panics(&db, &panics) {
            tracing::warn!(error = %e, "self-watch: panics not read");
        }
        release::pass(&db, &release::own_build(), now)?;
        let machines = hq_db::machines::list(&db)?;
        room::pass(&db, &room::readings(&vault_path, &machines, now), now)
    })
    .await?
}
