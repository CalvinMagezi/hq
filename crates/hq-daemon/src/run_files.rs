//! Where the daemon keeps its own machine state, apart from the notes.
//!
//! The status page and the metrics are the daemon's report on itself. They are read by
//! `hq doctor` and by people, never indexed as notes, so they live under `_data/` beside the
//! database, not in the vault root or among the system notes. Earlier versions wrote
//! `DAEMON-STATUS.md` at the vault root and `_system/.daemon-metrics.json`; [`remove_legacy`]
//! clears those so a vault does not keep a stale copy that looks current.

use std::path::{Path, PathBuf};

/// The human-readable status page.
pub fn status_page(vault_path: &Path) -> PathBuf {
    vault_path.join("_data").join("daemon-status.md")
}

/// The structured report `hq doctor` reads.
pub fn metrics(vault_path: &Path) -> PathBuf {
    vault_path.join("_data").join("daemon-metrics.json")
}

/// Remove the files older versions wrote in the vault root and `_system/`. Best effort.
pub fn remove_legacy(vault_path: &Path) {
    for legacy in [
        vault_path.join("DAEMON-STATUS.md"),
        vault_path.join("_system").join(".daemon-metrics.json"),
        vault_path.join("_system").join(".daemon-metrics.json.tmp"),
    ] {
        let _ = std::fs::remove_file(legacy);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reports_sit_under_data_and_the_old_files_are_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(status_page(root), root.join("_data/daemon-status.md"));
        assert_eq!(metrics(root), root.join("_data/daemon-metrics.json"));

        std::fs::create_dir_all(root.join("_system")).unwrap();
        std::fs::write(root.join("DAEMON-STATUS.md"), "old").unwrap();
        std::fs::write(root.join("_system/.daemon-metrics.json"), "{}").unwrap();
        std::fs::write(root.join("_system/SOUL.md"), "keep").unwrap();
        remove_legacy(root);
        assert!(!root.join("DAEMON-STATUS.md").exists());
        assert!(!root.join("_system/.daemon-metrics.json").exists());
        assert!(root.join("_system/SOUL.md").exists());
    }
}
