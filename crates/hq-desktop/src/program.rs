//! What the chosen `hq` calls itself. The This computer tab asks every few seconds and the answer
//! costs starting the program, so it stands until the file changes.

use crate::host;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long a program that did not say its version is left alone. It may only have been slow.
const SILENT_FOR: Duration = Duration::from_secs(60);

/// The file as it was when asked: an update puts another one in its place.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    path: PathBuf,
    /// The file's identity on Unix. Windows has no stable number for it here, so a replacement
    /// there is seen through its size and time only.
    inode: u64,
    size: u64,
    changed: (i64, i64),
}

fn mark(path: &Path) -> Option<Mark> {
    // Follows a link, so a linked `hq` counts as changed when what it points at does.
    let m = std::fs::metadata(path).ok()?;
    Some(Mark {
        path: path.to_path_buf(),
        inode: identity(&m),
        size: m.len(),
        changed: since_epoch(m.modified().ok()?),
    })
}

#[cfg(unix)]
fn identity(m: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.ino()
}

#[cfg(not(unix))]
fn identity(_: &std::fs::Metadata) -> u64 {
    0
}

fn since_epoch(t: SystemTime) -> (i64, i64) {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, i64::from(d.subsec_nanos())),
        Err(e) => {
            let d = e.duration();
            (-(d.as_secs() as i64), -i64::from(d.subsec_nanos()))
        }
    }
}

#[derive(Default)]
pub struct KnownVersion {
    last: Mutex<Option<(Mark, Option<String>, Instant)>>,
}

impl KnownVersion {
    pub async fn of(&self, path: &Path) -> Option<String> {
        let now = mark(path)?;
        if let Some((mark, version, at)) = &*self.last.lock().unwrap()
            && *mark == now
            && (version.is_some() || at.elapsed() < SILENT_FOR)
        {
            return version.clone();
        }
        let program = path.to_path_buf();
        let version = tokio::task::spawn_blocking(move || {
            host::hq_version_within(&program, host::VERSION_TIMEOUT)
        })
        .await
        .ok()
        .flatten();
        *self.last.lock().unwrap() = Some((now, version.clone(), Instant::now()));
        version
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// An `hq` that says `version` and counts how often it was started.
    #[cfg(unix)]
    fn program(dir: &Path, version: &str) -> PathBuf {
        let path = dir.join("hq");
        let starts = dir.join("starts");
        let script = format!(
            "#!/bin/sh\necho x >> '{}'\necho '{version}'\n",
            starts.display()
        );
        // Written aside and moved in, as an update does.
        let aside = dir.join("hq.new");
        std::fs::write(&aside, script).unwrap();
        std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&aside, &path).unwrap();
        path
    }

    fn starts(dir: &Path) -> usize {
        std::fs::read_to_string(dir.join("starts")).map_or(0, |s| s.lines().count())
    }

    #[tokio::test]
    async fn the_program_is_started_once_until_the_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let hq = program(dir.path(), "hq 1.0.0");
        let known = KnownVersion::default();
        for _ in 0..3 {
            assert_eq!(known.of(&hq).await.as_deref(), Some("hq 1.0.0"));
        }
        assert_eq!(starts(dir.path()), 1);

        program(dir.path(), "hq 1.0.10");
        assert_eq!(known.of(&hq).await.as_deref(), Some("hq 1.0.10"));
        assert_eq!(starts(dir.path()), 2);
    }

    #[tokio::test]
    async fn a_program_that_is_not_hq_is_not_asked_again_and_again() {
        let dir = tempfile::tempdir().unwrap();
        let other = program(dir.path(), "something else 3");
        let known = KnownVersion::default();
        for _ in 0..3 {
            assert_eq!(known.of(&other).await, None);
        }
        assert_eq!(starts(dir.path()), 1);
        assert_eq!(known.of(&dir.path().join("gone")).await, None);
    }
}

#[cfg(test)]
mod mark_tests {
    use super::*;

    #[test]
    fn a_file_replaced_by_another_of_a_different_size_is_a_different_mark() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hq");
        std::fs::write(&path, b"one").unwrap();
        let first = mark(&path).unwrap();
        let aside = dir.path().join("hq.new");
        std::fs::write(&aside, b"two two").unwrap();
        std::fs::rename(&aside, &path).unwrap();
        assert_ne!(mark(&path).unwrap(), first);
    }

    #[test]
    fn a_time_before_the_epoch_keeps_its_sign() {
        let before = UNIX_EPOCH - Duration::from_millis(1500);
        assert_eq!(since_epoch(before), (-1, -500_000_000));
        assert_eq!(since_epoch(UNIX_EPOCH + Duration::from_secs(7)), (7, 0));
    }

    #[test]
    fn a_missing_program_has_no_mark() {
        assert!(mark(Path::new("/definitely/not/here/hq")).is_none());
    }
}
