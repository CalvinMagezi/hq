//! Vault cleanup and maintenance tasks: trash and record purges, DB vacuuming,
//! and cap enforcement.

use anyhow::Result;
use hq_db::Database;
use std::path::Path;
use tracing::info;

use super::super::helpers::{has_run_today, mark_run_today};

/// How long the record of who wrote a deleted note is kept, in days.
const DELETED_PROVENANCE_DAYS: i64 = 90;

/// Daily vault cleanup: purge expired trash and provenance records of deleted notes, and clear
/// dead presence files.
pub async fn run_vault_cleanup(vault_path: &Path, db: &Database) -> Result<()> {
    if !has_run_today(vault_path, "vault-cleanup") {
        let mut actions = Vec::new();

        // Purge _trash/ folders past the 30-day retention window
        match hq_vault::reorg::purge_trash(vault_path, hq_vault::reorg::TRASH_RETENTION_DAYS) {
            Ok(0) => {}
            Ok(n) => actions.push(format!("Purged {n} expired _trash day-folders")),
            Err(e) => tracing::warn!(%e, "vault-cleanup: trash purge failed"),
        }

        // Full tool outputs and compacted turns kept for tool_output_read, past their retention.
        let spill_age =
            std::time::Duration::from_secs(hq_tools::spill::SPILL_RETENTION_DAYS * 86_400);
        match hq_tools::spill::prune(vault_path, spill_age) {
            0 => {}
            n => actions.push(format!(
                "Removed {n} spilled tool output(s) older than {} days",
                hq_tools::spill::SPILL_RETENTION_DAYS
            )),
        }

        // Who wrote a note is kept for a while after the note is deleted, then dropped.
        match db.with_conn(|conn| hq_db::provenance::purge_deleted(conn, DELETED_PROVENANCE_DAYS)) {
            Ok(0) => {}
            Ok(n) => actions.push(format!(
                "Dropped {n} provenance record(s) of notes deleted over {DELETED_PROVENANCE_DAYS} days ago"
            )),
            Err(e) => tracing::warn!(%e, "vault-cleanup: provenance purge failed"),
        }

        // Closed months of the agent ledger go to `_data/ledger/` first; then reads past 90 days
        // and everything past 365 days leave the database. Nothing is pruned unless it is in a file.
        match db.with_conn(|conn| {
            hq_tools::trace_export::run_monthly(vault_path, conn, chrono::Utc::now())
        }) {
            Ok(r) if r.rows_written == 0 && r.rows_pruned == 0 => {}
            Ok(r) => actions.push(format!(
                "Ledger: wrote {} row(s) to monthly files, dropped {} old row(s) from the database",
                r.rows_written, r.rows_pruned
            )),
            Err(e) => tracing::warn!(%e, "vault-cleanup: ledger export failed, nothing pruned"),
        }

        // Earlier note texts HQ kept for Undo, past their retention or over the size bound.
        match db.with_conn(|conn| {
            hq_db::note_keep::prune_prev(
                conn,
                hq_db::note_keep::PREV_RETENTION_DAYS,
                hq_db::note_keep::PREV_TOTAL_BYTES,
            )
        }) {
            Ok(0) => {}
            Ok(n) => actions.push(format!("Dropped {n} kept earlier note text(s)")),
            Err(e) => tracing::warn!(%e, "vault-cleanup: earlier-text prune failed"),
        }

        // Links from a chat turn to the notes it wrote, past their retention.
        match db.with_conn(|conn| {
            hq_db::turn_sessions::prune(conn, hq_db::turn_sessions::RETENTION_DAYS)
        }) {
            Ok(0) => {}
            Ok(n) => actions.push(format!("Dropped {n} old turn link(s)")),
            Err(e) => tracing::warn!(%e, "vault-cleanup: turn link prune failed"),
        }
        if let Err(e) = db.with_conn(|conn| {
            hq_db::turn_actions::prune(conn, hq_db::turn_sessions::RETENTION_DAYS)
        }) {
            tracing::warn!(%e, "vault-cleanup: turn action prune failed");
        }

        // Raw skill invocations past the retention window become monthly counts; the skills and
        // their audit trail are not touched.
        match db.with_conn(|conn| {
            hq_db::skill_invocations::apply_retention(
                conn,
                hq_db::skill_invocations::RETENTION_DAYS,
            )
        }) {
            Ok(kept) if kept.rolled_up == 0 => {}
            Ok(kept) => actions.push(format!(
                "Rolled {} skill invocation(s) older than {} days into monthly counts",
                kept.rolled_up,
                hq_db::skill_invocations::RETENTION_DAYS
            )),
            Err(e) => tracing::warn!(%e, "vault-cleanup: skill telemetry retention failed"),
        }

        if !actions.is_empty() {
            info!(?actions, "vault-cleanup: completed");
        }

        mark_run_today(vault_path, "vault-cleanup");
    }
    Ok(())
}

/// The most one clean-up hands back: 20,000 pages of 4 KB, about 80 MB.
const VACUUM_PAGES: i64 = 20_000;

/// Weekly: gives the disk back the space deleted rows left in `vault.db`.
pub async fn run_db_vacuum(_vault_path: &Path, db: &Database) -> Result<()> {
    let freed = db
        .call(|conn| hq_db::maintenance::reclaim_space(conn, VACUUM_PAGES))
        .await?;
    info!(pages = freed, "vault.db gave back unused space");
    Ok(())
}

/// Hourly vault size governance. Enforces soft (3 GB) and hard (5 GB) caps.
/// Under soft cap: logs metrics only.
/// Over soft cap: vacuums the databases. Memory pruning belongs to memory-forgetting.
/// Over hard cap: also logs a warning.
pub async fn run_vault_cap_enforcer(vault_path: &Path, db: &Database) -> Result<()> {
    // 1. Measure vault size
    let vault_size_bytes = measure_dir_size(vault_path);
    let vault_size_gb = vault_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0);

    const SOFT_CAP_GB: f64 = 3.0;
    const HARD_CAP_GB: f64 = 5.0;

    info!(
        vault_gb = vault_size_gb,
        soft_cap = SOFT_CAP_GB,
        "vault cap check"
    );

    if vault_size_gb < SOFT_CAP_GB {
        // Under soft cap — nothing to do
        return Ok(());
    }

    // 2. Over soft cap: trigger all cleanup tasks
    info!(
        vault_gb = vault_size_gb,
        "vault over soft cap — triggering cleanup cascade"
    );

    let _ = run_db_vacuum(vault_path, db).await;

    // 3. Over hard cap: CRITICAL alert
    if vault_size_gb >= HARD_CAP_GB {
        tracing::warn!(
            vault_gb = vault_size_gb,
            hard_cap = HARD_CAP_GB,
            "vault HARD CAP exceeded"
        );
    }

    Ok(())
}

/// Recursively measure total size of a directory in bytes.
/// Excludes the Rust target/ directory to avoid counting build artifacts.
fn measure_dir_size(path: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            // Skip build artifact directories
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            if name == "target"
                || name == "node_modules"
                || name == ".git"
                || name == "_embeddings"
                || name == "_data"
            {
                continue;
            }
            if p.is_file() {
                total += std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            } else if p.is_dir() {
                total += measure_dir_size(&p);
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_daily_cleanup_ages_out_skill_telemetry_and_provenance_of_deleted_notes() {
        let vault = tempfile::tempdir().unwrap();
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            use hq_db::skill_invocations::{InvocationTrigger, log_invocation};
            log_invocation(c, "sheets", "s-old", InvocationTrigger::LoadSkill)?;
            log_invocation(c, "sheets", "s-new", InvocationTrigger::LoadSkill)?;
            c.execute(
                "UPDATE skill_invocations SET loaded_at = datetime('now', '-200 days') WHERE session_id = 's-old'",
                [],
            )?;
            // A note deleted long ago keeps its author record only for the retention period.
            let who = hq_db::provenance::Attribution::default();
            hq_db::provenance::record(c, "Notebooks/gone.md", "h1", &who)?;
            hq_db::provenance::record(c, "Notebooks/recent.md", "h2", &who)?;
            hq_db::provenance::mark_deleted(c, "Notebooks/gone.md")?;
            hq_db::provenance::mark_deleted(c, "Notebooks/recent.md")?;
            c.execute(
                "UPDATE note_provenance SET deleted_at = '2020-01-01T00:00:00+00:00' WHERE path = 'Notebooks/gone.md'",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        run_vault_cleanup(vault.path(), &db).await.unwrap();

        let (raw, counted, rollups, provenance): (i64, u32, i64, i64) = db
            .with_conn(|c| {
                Ok((
                    c.query_row("SELECT COUNT(*) FROM skill_invocations", [], |r| r.get(0))?,
                    hq_db::skill_invocations::count_invocations(c, "sheets")?,
                    c.query_row("SELECT COUNT(*) FROM skill_invocation_rollups", [], |r| {
                        r.get(0)
                    })?,
                    c.query_row("SELECT COUNT(*) FROM note_provenance", [], |r| r.get(0))?,
                ))
            })
            .unwrap();
        assert_eq!(raw, 1, "the old raw row is gone");
        assert_eq!(counted, 2, "the count still includes it");
        assert_eq!(rollups, 1);
        assert_eq!(
            provenance, 1,
            "the long-deleted note's record is dropped, the recent one kept"
        );
    }
}
