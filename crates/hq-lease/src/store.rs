//! Small files that must survive a restart and never be seen half written: the voter's promise and
//! the highest term a host has seen.

use crate::voter::{VoterState, VoterStore};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Writes `bytes` to `path` through a temporary file in the same folder, then renames it over, so a
/// reader (or a power cut) sees the old file or the new one and never a part of either.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

/// A voter's promise as a JSON file.
pub struct FileStore {
    path: PathBuf,
}

impl FileStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl VoterStore for FileStore {
    fn load(&self) -> std::io::Result<VoterState> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| {
                // A promise that cannot be read is not "no promise": starting empty could grant a
                // term this voter already gave away. The owner removes the file on purpose.
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{} is not a lease record ({e})", self.path.display()),
                )
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(VoterState::default()),
            Err(e) => Err(e),
        }
    }

    fn save(&self, state: &VoterState) -> std::io::Result<()> {
        let bytes = serde_json::to_vec(state).map_err(std::io::Error::other)?;
        write_atomic(&self.path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_promise_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("lease.json"));
        assert_eq!(store.load().unwrap(), VoterState::default());
        let state = VoterState {
            term: 4,
            holder: Some("mac".into()),
            granted_at_ms: 1,
            expires_at_ms: 2,
        };
        store.save(&state).unwrap();
        assert_eq!(
            FileStore::new(dir.path().join("lease.json"))
                .load()
                .unwrap(),
            state
        );
    }

    #[test]
    fn a_damaged_promise_is_an_error_not_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lease.json");
        std::fs::write(&path, "{ not json").unwrap();
        let err = FileStore::new(&path).load().unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lease.json");
        FileStore::new(&path).save(&VoterState::default()).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
            0
        );
    }
}
