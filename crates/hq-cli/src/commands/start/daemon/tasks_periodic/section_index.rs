//! `section-index`: keep the index of note sections that search answers from. A few changed notes
//! are indexed at any time. The first build, a large catch-up and the vectors wait until the
//! machine may work hard (on its charger and not hot). Vectors are made only on this machine.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::sections::{CATCH_UP, SectionIndex};
use tracing::{info, warn};

/// Sections embedded between two looks at the charger and the heat.
const BATCH: usize = 64;

pub async fn run_section_index(db: &Database, config: &HqConfig) -> Result<()> {
    if config.profile.is_lite() {
        return Ok(());
    }
    let index = SectionIndex::of_vault(&config.vault_path);
    let hard = hq_tools::night::hub_may_work_hard();
    let (db, at) = (db.clone(), index.clone());
    let done = tokio::task::spawn_blocking(move || {
        if !hard && !at.is_built()? {
            return Ok(None);
        }
        let limit = if hard { usize::MAX } else { CATCH_UP };
        db.with_conn(|conn| at.build(conn, limit)).map(Some)
    })
    .await??;
    let Some(done) = done else {
        return Ok(());
    };
    if done.indexed + done.removed > 0 {
        info!(
            indexed = done.indexed,
            removed = done.removed,
            left = done.left,
            "section-index: caught up"
        );
    }
    if hard && config.embeds_locally() {
        let embedded = embed(&index).await?;
        if embedded > 0 {
            info!(embedded, "section-index: made section vectors");
        }
    }
    Ok(())
}

/// Vectors for the sections that have none, while the machine may still work hard. A model that
/// cannot be loaded ends the run, and the next one tries again.
async fn embed(index: &SectionIndex) -> Result<usize> {
    let model = hq_memory::LOCAL_EMBEDDING_MODEL;
    let mut total = 0;
    while hq_tools::night::hub_may_work_hard() {
        let at = index.clone();
        let batch = tokio::task::spawn_blocking(move || at.unembedded(model, BATCH)).await??;
        if batch.is_empty() {
            break;
        }
        let mut made = Vec::with_capacity(batch.len());
        for (id, text) in batch {
            match hq_memory::generate_embedding_local(&text).await {
                Ok(vector) => made.push((id, vector)),
                Err(e) => {
                    warn!("section-index: no vectors this run: {e:#}");
                    return Ok(total);
                }
            }
        }
        total += made.len();
        let at = index.clone();
        tokio::task::spawn_blocking(move || at.keep_vectors(model, &made)).await??;
    }
    Ok(total)
}
