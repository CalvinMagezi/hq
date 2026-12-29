//! One-time repairs of note files written by older versions, run when the daemon starts. A
//! phone instance has no shell to run `hq vault repair`, so the daemon applies them itself,
//! keeps every original under `_trash/`, and says what it did in the owner's inbox.

use std::path::Path;

use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use tracing::{info, warn};

/// Present once the repair has run, so a later start never touches the notes again. v2 also
/// takes notes whose outer frontmatter gained keys (a pin, a frontmatter update) after writing.
const NESTED_FRONTMATTER_MARKER: &str = "_system/.repairs/nested-frontmatter-v2";
const SOURCE: &str = "note-repair";
const EXAMPLES_SHOWN: usize = 10;

const SOUL_NOTE: &str = "_system/SOUL.md";

/// Every default HQ has shipped for `_system/SOUL.md` before the current one. A note that is still
/// byte for byte one of these was never edited, so nothing of the owner's is lost by replacing it.
const OLD_DEFAULT_SOULS: [&str; 3] = [
    "b3:a6544972b619706a007f51e6292b164521caf07e1bbb9a892e129535a9c3ab41",
    "b3:d46d28e2f4634c3b7c35d412da7e9fa119a1dd01cb835f86bf22d32a20e62874",
    "b3:4f2ef461410195197f05dc744419649c0e9159379ac14827743dceec3ca1d025",
];

/// Brings an untouched default identity note up to the current one. An install keeps the text it
/// was seeded with for good otherwise, however far HQ has moved since. The old text is kept in
/// `_system/history/soul/`.
pub fn refresh_default_soul(vault_path: &Path) {
    replace_untouched_soul(vault_path, &OLD_DEFAULT_SOULS);
}

fn replace_untouched_soul(vault_path: &Path, old_defaults: &[&str]) {
    let path = vault_path.join(SOUL_NOTE);
    let Ok(old) = std::fs::read_to_string(&path) else {
        return;
    };
    if !old_defaults.contains(&hq_db::search::content_hash(&old).as_str()) {
        return;
    }
    let history = vault_path.join("_system/history/soul");
    let kept = history.join(format!(
        "{}.md",
        chrono::Utc::now().format("%Y%m%dT%H%M%SZ")
    ));
    let saved = std::fs::create_dir_all(&history)
        .and_then(|()| std::fs::write(&kept, &old))
        .map_err(anyhow::Error::from)
        .and_then(|()| {
            hq_core::fs_atomic::write_atomic(&path, crate::commands::content::SOUL.as_bytes())
                .map_err(anyhow::Error::from)
        });
    match saved {
        Ok(()) => info!(kept = %kept.display(), "note-repair: updated the default identity note"),
        Err(e) => warn!(error = %e, "note-repair: could not update the identity note"),
    }
}

pub fn repair_nested_frontmatter_once(vault_path: &Path, db: &Database) {
    let marker = vault_path.join(NESTED_FRONTMATTER_MARKER);
    if marker.exists() {
        return;
    }
    let date = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let backup = vault_path
        .join("_trash")
        .join(&date)
        .join("nested-frontmatter");
    let report = match hq_vault::remediation::repair_nested_frontmatter(vault_path, &backup, true) {
        Ok(report) => report,
        Err(e) => {
            warn!(error = %e, "note-repair: nested frontmatter repair failed; will retry next start");
            return;
        }
    };
    if let Some(parent) = marker.parent()
        && let Err(e) =
            std::fs::create_dir_all(parent).and_then(|()| std::fs::write(&marker, &date))
    {
        warn!(error = %e, "note-repair: could not write the marker");
    }
    info!(
        scanned = report.scanned,
        repaired = report.nested.len(),
        "note-repair: nested frontmatter"
    );
    if report.nested.is_empty() {
        return;
    }
    let item = ValueItem::new(
        SOURCE,
        ValueKind::Fyi,
        format!("Repaired tags on {} notes", report.nested.len()),
        summary(&report, &backup, vault_path),
    )
    .with_dedup_key("note-repair-nested-frontmatter-v2".to_string());
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        warn!(error = %e, "note-repair: could not post the report");
    }
}

fn summary(
    report: &hq_vault::remediation::NestedFrontmatterReport,
    backup: &Path,
    vault_path: &Path,
) -> String {
    let shown: Vec<&str> = report
        .nested
        .iter()
        .take(EXAMPLES_SHOWN)
        .map(String::as_str)
        .collect();
    let more = report.nested.len().saturating_sub(EXAMPLES_SHOWN);
    let backup = backup.strip_prefix(vault_path).unwrap_or(backup);
    let mut text = format!(
        "These notes had their frontmatter (and tags) inside the body, left there by an older \
         vault_write_note. It is now the note's own frontmatter, so the tags show up in search \
         and triage. Originals are in {}.\n\n{}",
        backup.display(),
        shown.join("\n")
    );
    if more > 0 {
        text.push_str(&format!("\n...and {more} more"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_untouched_default_identity_note_is_replaced() {
        let vault = tempfile::tempdir().unwrap();
        let path = vault.path().join(SOUL_NOTE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let shipped = "---\npinned: true\n---\nan old default\n";
        let hash = hq_db::search::content_hash(shipped);

        std::fs::write(&path, format!("{shipped}a line of mine\n")).unwrap();
        replace_untouched_soul(vault.path(), &[&hash]);
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .ends_with("a line of mine\n")
        );

        std::fs::write(&path, shipped).unwrap();
        replace_untouched_soul(vault.path(), &[&hash]);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            crate::commands::content::SOUL
        );
        let kept: Vec<_> = std::fs::read_dir(vault.path().join("_system/history/soul"))
            .unwrap()
            .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
            .collect();
        assert_eq!(kept, [shipped]);

        // The current default is not one of the old ones, so a later start leaves it alone.
        assert!(
            !OLD_DEFAULT_SOULS
                .contains(&hq_db::search::content_hash(crate::commands::content::SOUL).as_str())
        );
    }

    #[test]
    fn the_repair_runs_once_and_reports_to_the_inbox() {
        let vault = tempfile::tempdir().unwrap();
        let note = vault.path().join("Notebooks/a.md");
        std::fs::create_dir_all(note.parent().unwrap()).unwrap();
        std::fs::write(
            &note,
            "---\ntitle: A\n---\n\n---\ntags:\n  - x\n---\nbody\n",
        )
        .unwrap();
        let db = Database::open_memory().unwrap();

        repair_nested_frontmatter_once(vault.path(), &db);
        assert!(vault.path().join(NESTED_FRONTMATTER_MARKER).exists());
        let raw = std::fs::read_to_string(&note).unwrap();
        assert_eq!(
            hq_core::frontmatter_utils::extract_tags_from_frontmatter(&raw),
            ["x"]
        );
        let pending =
            hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
        assert_eq!(pending.len(), 1);

        // A note written in the old shape after the marker exists is not touched.
        std::fs::write(
            &note,
            "---\ntitle: A\n---\n\n---\ntags:\n  - y\n---\nbody\n",
        )
        .unwrap();
        repair_nested_frontmatter_once(vault.path(), &db);
        assert!(
            std::fs::read_to_string(&note)
                .unwrap()
                .contains("  - y\n---\nbody")
        );
    }
}
