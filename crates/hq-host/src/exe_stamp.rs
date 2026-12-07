//! Which build a running host is: the identity of its executable file, so a host can tell that a
//! new build has since been put in its place.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Identity of the executable file the host was started from. If the file on
/// disk differs later (a new build was installed), the running host is stale.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ExeStamp {
    path: PathBuf,
    dev: u64,
    ino: u64,
    mtime: i64,
    size: u64,
}

impl ExeStamp {
    fn of(path: &Path) -> Option<(u64, u64, i64, u64)> {
        let m = std::fs::metadata(path).ok()?;
        Some((m.dev(), m.ino(), m.mtime(), m.size()))
    }

    pub(crate) fn current() -> Option<Self> {
        Self::at(std::env::current_exe().ok()?)
    }

    pub(crate) fn at(path: PathBuf) -> Option<Self> {
        let (dev, ino, mtime, size) = Self::of(&path)?;
        Some(Self {
            path,
            dev,
            ino,
            mtime,
            size,
        })
    }

    pub(crate) fn is_stale(&self) -> bool {
        Self::of(&self.path) != Some((self.dev, self.ino, self.mtime, self.size))
    }
}
