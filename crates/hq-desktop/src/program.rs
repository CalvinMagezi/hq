//! What the chosen `hq` calls itself. The This computer tab asks every few seconds and the answer
//! costs starting the program, so it stands until the file changes.

use crate::host;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a program that did not say its version is left alone. It may only have been slow.
const SILENT_FOR: Duration = Duration::from_secs(60);

/// The file as it was when asked: an update puts another one in its place.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    path: PathBuf,
    inode: u64,
    size: u64,
    changed: (i64, i64),
}

fn mark(path: &Path) -> Option<Mark> {
    // Follows a link, so a linked `hq` counts as changed when what it points at does.
    let m = std::fs::metadata(path).ok()?;
    Some(Mark {
        path: path.to_path_buf(),
        inode: m.ino(),
        size: m.size(),
        changed: (m.mtime(), m.mtime_nsec()),
    })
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// An `hq` that says `version` and counts how often it was started.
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
