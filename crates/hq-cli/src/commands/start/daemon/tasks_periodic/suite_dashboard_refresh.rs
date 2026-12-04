//! `suite-dashboard-refresh`: a scheduled PDF and PNG snapshot of each dashboard note listed in
//! `suite.dashboard_refresh.notes`, written to `Exports/<yyyy-mm>/` with the date in the name.
//!
//! Off by default (`suite.dashboard_refresh.enabled`). It sends nothing anywhere: the files only
//! land in the vault, and handing one to a chat stays an explicit act (`file_deliver`). One line
//! goes to the daemon log per run, and each snapshot leaves an inbox item that opens its PDF
//! (`SUITE_REFRESH_SOURCE`, never pushed), so a scheduled run is seen and a broken note is not
//! silent. The daemon wakes this task every few minutes; it acts when
//! `every_minutes` have passed since the last run, which is kept in `_data/suite/` in the vault.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use std::path::Path;
#[cfg(feature = "suite")]
use tracing::{info, warn};

#[cfg(feature = "suite")]
use hq_core::config::{DASHBOARD_REFRESH_MAX_NOTES, DASHBOARD_REFRESH_MIN_MINUTES};

/// Where the time of the last run is kept, relative to the vault.
#[cfg(feature = "suite")]
const LAST_RUN_REL: &str = "_data/suite/dashboard-refresh.last";

#[cfg(feature = "suite")]
pub async fn run_suite_dashboard_refresh(
    vault_path: &Path,
    db: &Database,
    config: &HqConfig,
) -> Result<()> {
    let c = &config.suite.dashboard_refresh;
    if !c.enabled || c.notes.is_empty() {
        return Ok(());
    }
    let now = chrono::Local::now();
    let every = i64::from(c.every_minutes.max(DASHBOARD_REFRESH_MIN_MINUTES));
    if !is_due(vault_path, now.timestamp(), every * 60) {
        return Ok(());
    }
    let notes: Vec<String> = c
        .notes
        .iter()
        .take(DASHBOARD_REFRESH_MAX_NOTES)
        .cloned()
        .collect();
    // A day-long cadence names files by date; a shorter one adds the time so runs do not collide.
    let stamp = if every >= 1440 {
        now.format("%Y-%m-%d").to_string()
    } else {
        now.format("%Y-%m-%d-%H%M").to_string()
    };
    let line = refresh_notes(vault_path, &notes, &stamp).await;
    for item in inbox_items(vault_path, &line, &stamp) {
        if let Err(e) = hq_db::value_items::emit(db, &item) {
            warn!("suite-dashboard-refresh: cannot write the inbox item: {e}");
        }
    }
    // Recorded even when a note failed, so a broken note is not retried every few minutes.
    mark_run(vault_path, now.timestamp());
    if line.failed > 0 {
        warn!("suite-dashboard-refresh: {}", line.text);
    } else {
        info!("suite-dashboard-refresh: {}", line.text);
    }
    Ok(())
}

#[cfg(not(feature = "suite"))]
pub async fn run_suite_dashboard_refresh(
    _vault_path: &Path,
    _db: &Database,
    _config: &HqConfig,
) -> Result<()> {
    Ok(())
}

#[cfg(feature = "suite")]
fn is_due(vault: &Path, now: i64, every_secs: i64) -> bool {
    std::fs::read_to_string(vault.join(LAST_RUN_REL))
        .ok()
        .and_then(|t| t.trim().parse::<i64>().ok())
        .is_none_or(|last| now - last >= every_secs)
}

#[cfg(feature = "suite")]
fn mark_run(vault: &Path, now: i64) {
    let file = vault.join(LAST_RUN_REL);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&file, now.to_string()) {
        warn!("suite-dashboard-refresh: cannot record the run time: {e}");
    }
}

#[cfg(feature = "suite")]
struct RefreshLine {
    text: String,
    failed: usize,
    /// One per snapshotted note: the note, and the vault paths of its PDF and PNG.
    made: Vec<(String, Vec<String>)>,
    /// The notes that failed, each with the reason.
    problems: Vec<(String, String)>,
}

/// What the owner sees for one run: an item per snapshot that opens its PDF, and one item naming
/// the notes that failed. The titles carry the note's file name, never its contents; the source is
/// device-only, so none of it goes through a push service.
#[cfg(feature = "suite")]
fn inbox_items(vault: &Path, line: &RefreshLine, stamp: &str) -> Vec<hq_core::types::ValueItem> {
    use hq_core::types::{SUITE_REFRESH_SOURCE, ValueItem, ValueKind};
    let mut items = Vec::new();
    for (note, files) in &line.made {
        let name = hq_tool_api::files::dashboard_snapshot_stem(note);
        let Some(pdf) = files.first() else { continue };
        let folder = Path::new(pdf)
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let item = ValueItem::new(
            SUITE_REFRESH_SOURCE,
            ValueKind::Fyi,
            format!("{name} snapshot is ready"),
            format!(
                "A PDF and a picture of {note} were saved in {folder}. They show the note as it is now; the note's own data is not refreshed by this."
            ),
        )
        .with_dedup_key(format!("suite-dashboard-refresh-{note}-{stamp}"));
        match hq_tools::deliver::checked_vault_file(vault, pdf) {
            Ok(rel) => items.push(item.with_file(rel)),
            Err(_) => items.push(item),
        }
    }
    if !line.problems.is_empty() {
        let list: Vec<String> = line
            .problems
            .iter()
            .map(|(note, why)| format!("{note}: {why}"))
            .collect();
        items.push(
            ValueItem::new(
                SUITE_REFRESH_SOURCE,
                ValueKind::Fyi,
                "A dashboard snapshot did not work",
                format!(
                    "These notes could not be snapshotted:\n{}\nThe next run is at the usual time.",
                    list.join("\n")
                ),
            )
            .with_dedup_key(format!("suite-dashboard-refresh-failed-{stamp}")),
        );
    }
    items
}

/// Snapshots every note as PDF and PNG and says what happened in one line.
#[cfg(feature = "suite")]
async fn refresh_notes(vault: &Path, notes: &[String], stamp: &str) -> RefreshLine {
    let (mut files, mut failed) = (0usize, 0usize);
    let mut problems: Vec<String> = Vec::new();
    let mut made: Vec<(String, Vec<String>)> = Vec::new();
    let mut failures: Vec<(String, String)> = Vec::new();
    for note in notes {
        match snapshot_note(vault, note, stamp).await {
            Ok(paths) => {
                files += paths.len();
                made.push((note.clone(), paths));
            }
            Err(e) => {
                failed += 1;
                problems.push(format!("{note}: {e:#}"));
                failures.push((note.clone(), format!("{e:#}")));
            }
        }
    }
    let mut text = format!(
        "{} of {} notes snapshotted ({files} files in Exports)",
        notes.len() - failed,
        notes.len()
    );
    if !problems.is_empty() {
        text.push_str(&format!("; failed: {}", problems.join("; ")));
    }
    RefreshLine {
        text,
        failed,
        made,
        problems: failures,
    }
}

/// One note as `Exports/<yyyy-mm>/<name>-<stamp>.pdf` and `.png`. Returns the vault paths of the
/// files made, the PDF first.
#[cfg(feature = "suite")]
async fn snapshot_note(vault: &Path, note_rel: &str, stamp: &str) -> Result<Vec<String>> {
    use anyhow::Context;
    let resolved = hq_convert::note_pdf::resolve_note(vault, note_rel)
        .with_context(|| "the note is not in the vault".to_string())?;
    let (v, rel) = (vault.to_path_buf(), note_rel.to_string());
    let prepared =
        tokio::task::spawn_blocking(move || hq_suite_adapter::snapshot::prepare(&v, &rel))
            .await??;
    let dir = vault.join(hq_tool_api::files::exports_month_dir());
    std::fs::create_dir_all(&dir)?;
    let stem = format!(
        "{}-{stamp}",
        hq_tool_api::files::dashboard_snapshot_stem(note_rel)
    );
    let mut made = Vec::new();
    for (format, ext) in [
        (hq_export::Format::Pdf, "pdf"),
        (hq_export::Format::Png, "png"),
    ] {
        let (v, note, text) = (vault.to_path_buf(), resolved.clone(), prepared.text.clone());
        let done = tokio::task::spawn_blocking(move || {
            hq_export::export_note_text(&v, &note, &text, format, None, &[])
        })
        .await?
        .map_err(|e| anyhow::anyhow!("{ext} snapshot failed: {e}"))?;
        let path = hq_tool_api::files::unique_path(&dir, &stem, ext);
        std::fs::write(&path, &done.output.bytes)?;
        if let Ok(rel) = path.strip_prefix(vault) {
            made.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(made)
}

#[cfg(all(test, feature = "suite"))]
mod tests {
    use super::*;

    const DASH: &str = "---\nsuite_kind: dashboard\n---\n# Sales\n\n```sheet name=Stock types=\"text,int\"\n| item | qty |\n|---|---|\n| Sugar | 40 |\n| Salt | 25 |\n```\n\n```tile from=\"B2:B3\" fn=sum label=Units\n```\n";

    fn vault() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
        std::fs::write(d.path().join("Notebooks/Sales.md"), DASH).unwrap();
        d
    }

    #[test]
    fn it_acts_only_when_the_cadence_has_passed() {
        let d = tempfile::tempdir().unwrap();
        assert!(is_due(d.path(), 1_000_000, 600), "never run: due");
        mark_run(d.path(), 1_000_000);
        assert!(!is_due(d.path(), 1_000_599, 600));
        assert!(is_due(d.path(), 1_000_600, 600));
    }

    #[tokio::test]
    async fn a_listed_note_is_snapshotted_as_pdf_and_png_and_a_bad_one_is_named() {
        let d = vault();
        let notes = vec!["Notebooks/Sales.md".to_string(), "Notebooks/Gone.md".into()];
        let line = refresh_notes(d.path(), &notes, "2026-11-20").await;
        assert_eq!(line.failed, 1, "{}", line.text);
        assert!(
            line.text.starts_with("1 of 2 notes snapshotted (2 files")
                && line.text.contains("Notebooks/Gone.md"),
            "{}",
            line.text
        );
        let dir = d.path().join(hq_tool_api::files::exports_month_dir());
        for name in ["Sales-2026-11-20.pdf", "Sales-2026-11-20.png"] {
            let len = std::fs::metadata(dir.join(name)).unwrap().len();
            assert!(len > 100, "{name} is {len} bytes");
        }
        // A second run the same day keeps the first files.
        refresh_notes(d.path(), &notes[..1], "2026-11-20").await;
        assert!(dir.join("Sales-2026-11-20-2.pdf").exists());
    }

    fn pending(db: &Database) -> Vec<hq_core::types::ValueItem> {
        hq_db::value_items::list_by_state(db, hq_core::types::ValueState::Pending).unwrap()
    }

    #[tokio::test]
    async fn each_snapshot_leaves_an_item_that_opens_its_pdf_and_a_failure_is_named() {
        let d = vault();
        let db = Database::open_memory().unwrap();
        let mut config = HqConfig::default();
        config.suite.dashboard_refresh.enabled = true;
        config.suite.dashboard_refresh.notes =
            vec!["Notebooks/Sales.md".into(), "Notebooks/Gone.md".into()];
        run_suite_dashboard_refresh(d.path(), &db, &config)
            .await
            .unwrap();
        let items = pending(&db);
        assert_eq!(items.len(), 2, "{items:?}");
        let ready = items
            .iter()
            .find(|i| i.title == "Sales snapshot is ready")
            .expect("the snapshot item");
        let file = ready.artifact_path.as_deref().expect("it opens a file");
        assert!(
            file.starts_with("Exports/") && file.ends_with(".pdf"),
            "{file}"
        );
        assert!(d.path().join(file).is_file());
        assert_eq!(ready.source_task, hq_core::types::SUITE_REFRESH_SOURCE);
        assert!(
            hq_core::types::DEVICE_ONLY_SOURCES.contains(&ready.source_task.as_str()),
            "a snapshot's note name stays off push services"
        );
        let failed = items
            .iter()
            .find(|i| i.title == "A dashboard snapshot did not work")
            .expect("the failure item");
        assert!(failed.body.contains("Notebooks/Gone.md"), "{}", failed.body);
        assert!(failed.artifact_path.is_none());
    }

    #[tokio::test]
    async fn the_task_does_nothing_while_it_is_off_or_has_no_notes() {
        let d = vault();
        let db = Database::open_memory().unwrap();
        let mut config = HqConfig::default();
        run_suite_dashboard_refresh(d.path(), &db, &config)
            .await
            .unwrap();
        config.suite.dashboard_refresh.enabled = true;
        run_suite_dashboard_refresh(d.path(), &db, &config)
            .await
            .unwrap();
        assert!(!d.path().join("Exports").exists());
        config.suite.dashboard_refresh.notes = vec!["Notebooks/Sales.md".into()];
        run_suite_dashboard_refresh(d.path(), &db, &config)
            .await
            .unwrap();
        assert!(d.path().join(LAST_RUN_REL).exists());
        assert!(d.path().join("Exports").exists());
        // Just ran: the next wake finds it not due.
        let before = std::fs::read_to_string(d.path().join(LAST_RUN_REL)).unwrap();
        run_suite_dashboard_refresh(d.path(), &db, &config)
            .await
            .unwrap();
        assert_eq!(
            before,
            std::fs::read_to_string(d.path().join(LAST_RUN_REL)).unwrap()
        );
    }
}
