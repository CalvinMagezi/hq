//! An advisory lock on a file, waited for a short time only. Every HQ process on a machine shares
//! the same vault and the same config, so a read, change and write that must not lose another
//! process's edit is held with one of these. The operating system frees it if the holder dies.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

/// How long to wait for another process before carrying on without the lock. A write takes
/// milliseconds, so this is only ever reached by a wedged neighbour, and that must not freeze HQ.
pub const LOCK_WAIT: Duration = Duration::from_secs(5);

/// Takes the exclusive lock on the file at `path`, creating it, and holds it until the returned
/// file is dropped. `None` (logged) when the file cannot be opened or locked, or another process
/// still holds it after `wait`.
pub fn lock_exclusive(path: &Path, wait: Duration) -> Option<File> {
    let opened = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(e) => {
            tracing::debug!(error = %e, "lock file {} unavailable", path.display());
            return None;
        }
    };
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(TryLockError::WouldBlock) if started.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(TryLockError::WouldBlock) => {
                tracing::warn!(
                    "another process has held {} for {wait:?}; carrying on without it",
                    path.display()
                );
                return None;
            }
            Err(TryLockError::Error(e)) => {
                tracing::debug!(error = %e, "could not lock {}", path.display());
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_lock_is_waited_for_and_then_passed_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.lock");
        let held = lock_exclusive(&path, LOCK_WAIT).unwrap();
        let started = Instant::now();
        assert!(lock_exclusive(&path, Duration::from_millis(30)).is_none());
        assert!(started.elapsed() >= Duration::from_millis(30));
        drop(held);
        // Waited for, since a program another test starts holds the file open until it runs.
        assert!(lock_exclusive(&path, LOCK_WAIT).is_some());
        assert!(lock_exclusive(&dir.path().join("no/such/a.lock"), LOCK_WAIT).is_none());
    }
}
