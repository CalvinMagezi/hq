//! The two logs the app opens for the programs it starts (`logs/host.log` for HQ's own host,
//! `terminals-host.log` for the terminal host). Both were opened for append and never trimmed: one
//! Mac's `host.log` reached 10 MB in 17 days, and the log sheet shows only its last 200 lines.

use std::path::{Path, PathBuf};

/// Above this size a log is set aside when the program is started again.
pub const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;

/// Where the previous log goes: `host.log` becomes `host.log.1`. One older copy is kept.
pub fn older_copy(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".1");
    PathBuf::from(name)
}

/// Sets `path` aside as its older copy when it is larger than `max`, replacing any earlier copy, so
/// the program about to start writes into a fresh file. Failure to rotate is not an error: the log
/// just keeps growing as before.
pub fn rotate_if_large(path: &Path, max: u64) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    if meta.len() > max {
        let _ = std::fs::rename(path, older_copy(path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_log_is_set_aside_and_a_small_one_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("host.log");
        std::fs::write(&log, "small").unwrap();
        rotate_if_large(&log, 100);
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "small");

        std::fs::write(&log, "x".repeat(200)).unwrap();
        rotate_if_large(&log, 100);
        assert!(!log.exists(), "the big one moved away");
        assert_eq!(
            std::fs::read_to_string(older_copy(&log)).unwrap().len(),
            200
        );

        std::fs::write(&log, "y".repeat(300)).unwrap();
        rotate_if_large(&log, 100);
        assert_eq!(
            std::fs::read_to_string(older_copy(&log)).unwrap().len(),
            300,
            "only one older copy is kept"
        );
    }

    #[test]
    fn a_missing_log_is_not_an_error() {
        rotate_if_large(Path::new("/nonexistent-example/host.log"), 1);
    }
}
