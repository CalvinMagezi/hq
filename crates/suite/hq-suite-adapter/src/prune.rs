//! `hq suite prune`: the vault, the clock and the answer from the chat history given to the pure
//! logic in `hq-suite-governor::prune`. A dry run unless asked to apply.

use std::path::Path;
use std::time::SystemTime;

use anyhow::Result;
use hq_suite_governor::prune::{self, DEFAULT_KEEP_SNAPSHOTS, DEFAULT_MIN_AGE_DAYS, LOG_REL};
pub use hq_suite_governor::prune::{Kind, Mentions, Plan, PruneSettings};
use hq_suite_store::SuitePaths;

/// How many files a report lists before saying "and N more".
const LIST_LIMIT: usize = 40;

/// The snapshot stems of the configured dashboards, split into those that name one dashboard and
/// those two notes share (their snapshots cannot be told apart, so they are left alone).
pub fn split_ambiguous(stems: Vec<String>) -> (Vec<String>, Vec<String>) {
    let mut seen = std::collections::BTreeMap::<String, u32>::new();
    for s in stems {
        *seen.entry(s).or_default() += 1;
    }
    let (ok, shared): (Vec<_>, Vec<_>) = seen.into_iter().partition(|(_, n)| *n == 1);
    (
        ok.into_iter().map(|(s, _)| s).collect(),
        shared.into_iter().map(|(s, _)| s).collect(),
    )
}

pub fn settings(dashboards: Vec<String>, keep: Option<usize>) -> PruneSettings {
    PruneSettings {
        keep_snapshots: keep.unwrap_or(DEFAULT_KEEP_SNAPSHOTS).max(1),
        min_age_days: DEFAULT_MIN_AGE_DAYS,
        dashboards,
    }
}

/// What a prune would remove, or, with `apply`, what it removed.
pub fn run(
    vault: &Path,
    settings: &PruneSettings,
    chat: &dyn Mentions,
    apply: bool,
) -> Result<Plan> {
    let paths = SuitePaths::new(vault);
    let found = prune::plan(&paths, settings, chat, SystemTime::now());
    if !apply || found.candidates.is_empty() {
        return Ok(found);
    }
    let now = chrono::Local::now();
    let done = prune::apply(
        &paths,
        &found,
        &now.format("%Y-%m-%d").to_string(),
        &now.to_rfc3339(),
    )?;
    Ok(done)
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let (mut v, mut i) = (bytes as f64, 0);
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// The report in plain words. `applied` says whether the files were moved or only found.
pub fn text(
    plan: &Plan,
    settings: &PruneSettings,
    applied: bool,
    shared_stems: &[String],
) -> String {
    let mut out = Vec::new();
    let n = |k| plan.count(k);
    if plan.candidates.is_empty() {
        out.push("Nothing to prune.".to_string());
    } else if applied {
        out.push(format!(
            "Moved {} of {} files to the trash ({} found).",
            plan.moved.len(),
            plan.candidates.len(),
            size(plan.bytes())
        ));
    } else {
        out.push(format!(
            "Would move {} files to the trash, {}. Nothing has been changed.",
            plan.candidates.len(),
            size(plan.bytes())
        ));
    }
    if n(Kind::Snapshot) > 0 {
        out.push(format!(
            "  Old dashboard snapshots: {} ({})",
            n(Kind::Snapshot),
            size(plan.bytes_of(Kind::Snapshot))
        ));
    }
    if n(Kind::Duplicate) > 0 {
        out.push(format!(
            "  Duplicate uploads: {} ({})",
            n(Kind::Duplicate),
            size(plan.bytes_of(Kind::Duplicate))
        ));
    }
    if plan.kept_referenced > 0 {
        out.push(format!(
            "Kept {} more ({}) because a note or a chat message refers to them.",
            plan.kept_referenced,
            size(plan.kept_referenced_bytes)
        ));
    }
    for s in shared_stems {
        out.push(format!(
            "Left alone: two dashboard notes are both called \"{s}\", so their snapshots cannot be told apart."
        ));
    }
    for s in &plan.skipped {
        out.push(format!("Skipped: {s}"));
    }
    for f in &plan.failed {
        out.push(format!("Not moved: {f}"));
    }
    if !plan.candidates.is_empty() {
        out.push(String::new());
        for c in plan.candidates.iter().take(LIST_LIMIT) {
            out.push(format!(
                "  {:<9} {:>9}  {}  ({})",
                c.kind.label(),
                size(c.bytes),
                c.rel,
                c.because
            ));
        }
        if plan.candidates.len() > LIST_LIMIT {
            out.push(format!(
                "  ... and {} more",
                plan.candidates.len() - LIST_LIMIT
            ));
        }
        out.push(String::new());
        if applied {
            out.push(format!(
                "Each move is logged in {LOG_REL}. Files stay recoverable in _trash/ until the vault's 30-day clean-up."
            ));
        } else {
            out.push(format!(
                "Rule: the newest {} snapshots of each listed dashboard stay, and nothing younger than {} days is touched; a duplicate needs identical bytes and nothing pointing at it.",
                settings.keep_snapshots, settings.min_age_days
            ));
            out.push(
                "Run again with --apply to move them to the trash (recoverable for 30 days)."
                    .into(),
            );
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoChat;
    impl Mentions for NoChat {
        fn mentions(&self, _: &str) -> Option<bool> {
            Some(false)
        }
    }

    fn put(dir: &Path, rel: &str, bytes: &[u8], age_days: u64) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(age_days * 86_400))
            .unwrap();
    }

    #[test]
    fn two_notes_with_one_name_are_left_alone() {
        let (ok, shared) = split_ambiguous(vec!["Sales".into(), "Stock".into(), "Sales".into()]);
        assert_eq!(ok, ["Stock"]);
        assert_eq!(shared, ["Sales"]);
    }

    #[test]
    fn a_dry_run_reports_and_changes_nothing_and_apply_then_moves() {
        let d = tempfile::tempdir().unwrap();
        for day in 1..=9 {
            put(
                d.path(),
                &format!("Exports/2026-10/Sales-2026-10-{day:02}.pdf"),
                b"s",
                30,
            );
        }
        put(d.path(), "_media/web/2026-11-01/1-0-a.png", b"dup", 30);
        put(d.path(), "_media/2026-11-02/dc-1-a.png", b"dup", 29);
        let s = settings(vec!["Sales".into()], None);
        let dry = run(d.path(), &s, &NoChat, false).unwrap();
        assert_eq!(dry.candidates.len(), 3);
        let t = text(&dry, &s, false, &[]);
        assert!(
            t.contains("Would move 3 files") && t.contains("--apply"),
            "{t}"
        );
        assert!(
            d.path()
                .join("Exports/2026-10/Sales-2026-10-01.pdf")
                .exists()
        );
        assert!(!d.path().join(LOG_REL).exists());

        let done = run(d.path(), &s, &NoChat, true).unwrap();
        assert_eq!(done.moved.len(), 3);
        assert!(
            !d.path()
                .join("Exports/2026-10/Sales-2026-10-01.pdf")
                .exists()
        );
        let t = text(&done, &s, true, &[]);
        assert!(t.starts_with("Moved 3 of 3"), "{t}");
        assert_eq!(
            run(d.path(), &s, &NoChat, false).unwrap().candidates.len(),
            0
        );
    }

    #[test]
    fn sizes_read_in_plain_units() {
        assert_eq!(size(12), "12 B");
        assert_eq!(size(2048), "2.0 KB");
        assert_eq!(size(5 * 1024 * 1024), "5.0 MB");
    }
}
