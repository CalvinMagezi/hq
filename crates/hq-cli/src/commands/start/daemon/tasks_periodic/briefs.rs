//! `briefs`: the morning, midday and evening briefs. Wakes every five minutes, reads a clock and
//! three preferences, and does real work only when a slot's time has come. No model, no network.
//! Off with `daemon.daily_brief: false`. Rules: `crates/hq-tools/src/briefs/`, design:
//! `docs/architecture/daily-briefs-2026-12-18.md`.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use tracing::info;

pub async fn run_briefs(db: &Database, config: &HqConfig) -> Result<()> {
    let report = hq_tools::briefs::run_pass(db, config, chrono::Utc::now())?;
    if !report.built.is_empty() || !report.held.is_empty() {
        info!(
            built = report.built.len(),
            held = report.held.len(),
            "briefs: pass done"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_pass_on_an_empty_install_writes_nothing() {
        let db = Database::open_memory().unwrap();
        let config = HqConfig::default();
        run_briefs(&db, &config).await.unwrap();
        let n: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM value_items", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(n, 0);
    }
}
