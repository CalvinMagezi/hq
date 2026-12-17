//! The database's side of the disk reserve (`hq_core::disk_reserve`): give the reserve up before
//! a write can fail for want of space, and the moment one does.
//!
//! Two triggers, neither of which ever makes the file (the daemon does that):
//!
//! - **Before a write**, at most once a second per `Database`, a look at free space when a
//!   reserve exists. Under two reserves, it is deleted. This catches a disk that is filling.
//! - **After a write that failed with "database or disk is full"**: the reserve is deleted at
//!   once, so the writes after it succeed. The one write that met the wall has already failed and
//!   its caller sees the error; a `with_conn` closure runs once and cannot be run again here.
//!
//! No process is told about a release. The daemon's `disk-reserve` task sees the file gone and the
//! disk low on its next look and raises the one notice.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use hq_core::disk_reserve::{RealDisk, SpaceProbe, release, release_if_low, reserve_path};

/// How often the free-space look is made, per `Database`.
const LOOK_EVERY_MS: u64 = 1000;

pub(crate) struct DiskGuard {
    reserve: PathBuf,
    started: Instant,
    /// Milliseconds since `started` of the last look, plus one (0 means never).
    last_look: AtomicU64,
}

impl DiskGuard {
    pub(crate) fn new(db_path: &Path) -> Self {
        Self {
            reserve: reserve_path(db_path),
            started: Instant::now(),
            last_look: AtomicU64::new(0),
        }
    }

    /// Called before a write. Cheap: one clock read and a compare, and a look at the disk once a
    /// second.
    pub(crate) fn before_write(&self) {
        self.before_write_with(&RealDisk);
    }

    fn before_write_with(&self, probe: &dyn SpaceProbe) {
        let now = self.started.elapsed().as_millis() as u64 + 1;
        let last = self.last_look.load(Ordering::Relaxed);
        if last != 0 && now.saturating_sub(last) < LOOK_EVERY_MS {
            return;
        }
        // One caller per interval looks; the rest carry on.
        if self
            .last_look
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        if release_if_low(&self.reserve, probe) {
            tracing::warn!(
                "disk is nearly full: freed the database reserve so writes keep landing"
            );
        }
    }

    /// Called with the error a write came back with.
    pub(crate) fn after_error(&self, err: &anyhow::Error) {
        if is_disk_full(err) && release(&self.reserve) {
            tracing::warn!("a write met a full disk: freed the database reserve");
        }
    }
}

/// Whether `err` is SQLite saying the disk (or the database's size limit) is full.
pub(crate) fn is_disk_full(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        match cause.downcast_ref::<rusqlite::Error>() {
            Some(rusqlite::Error::SqliteFailure(e, _)) => e.code == rusqlite::ErrorCode::DiskFull,
            // A caller that turned the error into text keeps the words SQLite used.
            _ => cause.to_string().contains("database or disk is full"),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::disk::DiskSpace;
    use hq_core::disk_reserve::{create, held_bytes};

    const MIB: u64 = 1024 * 1024;

    fn disk(free: u64) -> Option<DiskSpace> {
        Some(DiskSpace {
            total_bytes: 100 * 1024 * MIB,
            free_bytes: free,
            used_pct: 50,
        })
    }

    #[test]
    fn a_low_reading_frees_the_reserve_and_a_healthy_one_leaves_it() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("vault.db");
        let guard = DiskGuard::new(&db);
        create(&reserve_path(&db), 4 * MIB).unwrap();

        guard.before_write_with(&|_: &Path| disk(500 * MIB));
        assert_eq!(held_bytes(&reserve_path(&db)), 4 * MIB);

        // A second look inside the same second is skipped, even when the disk filled.
        guard.before_write_with(&|_: &Path| disk(MIB));
        assert_eq!(held_bytes(&reserve_path(&db)), 4 * MIB);

        // Once the interval has passed, it looks again.
        guard.last_look.store(0, Ordering::Relaxed);
        guard.before_write_with(&|_: &Path| disk(MIB));
        assert_eq!(held_bytes(&reserve_path(&db)), 0);
    }

    #[test]
    fn a_missing_reserve_is_not_an_error_and_is_never_made_here() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("vault.db");
        let guard = DiskGuard::new(&db);
        guard.before_write_with(&|_: &Path| disk(MIB));
        guard.after_error(&anyhow::anyhow!("database or disk is full"));
        assert!(!reserve_path(&db).exists());
    }

    #[test]
    fn sqlite_full_in_any_wrapping_is_recognised() {
        let full = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
            Some("database or disk is full".into()),
        );
        assert!(is_disk_full(&anyhow::Error::new(full)));
        let busy = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            None,
        );
        assert!(!is_disk_full(&anyhow::Error::new(busy)));
        assert!(is_disk_full(&anyhow::anyhow!(
            "saving the message: database or disk is full"
        )));
        assert!(!is_disk_full(&anyhow::anyhow!("no such table")));
    }
}
