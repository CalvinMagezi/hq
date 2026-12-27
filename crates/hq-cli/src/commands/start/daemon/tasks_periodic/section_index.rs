//! `section-index`: keep the index of note sections that search answers from. A few changed notes
//! are indexed at any time. The first build, and a large catch-up, wait until the machine may work
//! hard (on its charger and not hot).

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::sections::{CATCH_UP, SectionIndex};
use tracing::info;

pub async fn run_section_index(db: &Database, config: &HqConfig) -> Result<()> {
    if config.profile.is_lite() {
        return Ok(());
    }
    let index = SectionIndex::of_vault(&config.vault_path);
    let hard = hq_tools::night::hub_may_work_hard();
    let db = db.clone();
    let done = tokio::task::spawn_blocking(move || {
        if !hard && !index.is_built()? {
            return Ok(None);
        }
        let limit = if hard { usize::MAX } else { CATCH_UP };
        db.with_conn(|conn| index.build(conn, limit)).map(Some)
    })
    .await??;
    if let Some(done) = done
        && done.indexed + done.removed > 0
    {
        info!(
            indexed = done.indexed,
            removed = done.removed,
            left = done.left,
            "section-index: caught up"
        );
    }
    Ok(())
}
