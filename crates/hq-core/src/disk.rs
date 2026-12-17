//! Free space on the disk that holds a path.
//!
//! The question HQ cares about is "how full is the disk the vault lives on", which is not the
//! same as "how full is `/`". On a phone host `/` is the read-only system image (always full),
//! and on a Mac the user's data sits on its own volume. Asking the system about the vault's own
//! path with `statvfs` answers the right question on every unix without parsing `df`, whose
//! columns differ between GNU, BSD and Android.

use std::path::Path;

/// Space on one file system, as an ordinary (non-root) user sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskSpace {
    /// Bytes the file system holds in all.
    pub total_bytes: u64,
    /// Bytes an ordinary user can still write.
    pub free_bytes: u64,
    /// Percent used, rounded up, counted the way `df` does: used / (used + free for the user).
    pub used_pct: u8,
}

impl DiskSpace {
    /// Free space in GiB, for messages.
    pub fn free_gib(&self) -> f64 {
        self.free_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
    }

    /// The same disk with `extra` more bytes counted as free: space HQ holds for itself and gives
    /// back on demand (the safety reserve, `disk_reserve`), which an alarm about a full disk
    /// should not count as used. Percent is worked back from the two numbers this keeps, so it
    /// is as close to `df` as they allow.
    pub fn counting_as_free(self, extra: u64) -> DiskSpace {
        if extra == 0 {
            return self;
        }
        let free = self.free_bytes.saturating_add(extra);
        let used = if self.used_pct >= 100 {
            self.total_bytes.saturating_sub(self.free_bytes)
        } else {
            // used / (used + free) = pct / 100, so used = free * pct / (100 - pct).
            let pct = u128::from(self.used_pct);
            (u128::from(self.free_bytes) * pct / (100 - pct)).min(u128::from(u64::MAX)) as u64
        };
        let denominator = u128::from(used) + u128::from(free);
        let used_pct = if denominator == 0 {
            100
        } else {
            (u128::from(used) * 100).div_ceil(denominator).min(100) as u8
        };
        DiskSpace {
            total_bytes: self.total_bytes,
            free_bytes: free,
            used_pct,
        }
    }
}

/// The numbers `statvfs` reports, in blocks, turned into a [`DiskSpace`]. Pure, so the maths can
/// be tested without a particular disk. `None` for a file system that reports no size (some
/// virtual ones), where a percent would mean nothing.
pub fn from_blocks(frsize: u64, blocks: u64, bfree: u64, bavail: u64) -> Option<DiskSpace> {
    if blocks == 0 || frsize == 0 {
        return None;
    }
    // `bfree` counts blocks only root may use; `bavail` is what everyone else gets. `df` shows
    // used as blocks - bfree and the percent against used + bavail, so this matches it.
    let used = blocks.saturating_sub(bfree);
    let denominator = used.saturating_add(bavail);
    let used_pct = if denominator == 0 {
        100
    } else {
        // Ceiling, like df, so a disk that is 99.2% full never reads as 99%.
        used.saturating_mul(100).div_ceil(denominator).min(100) as u8
    };
    Some(DiskSpace {
        total_bytes: blocks.saturating_mul(frsize),
        free_bytes: bavail.saturating_mul(frsize),
        used_pct,
    })
}

/// Space on the file system holding `path`, or the nearest parent that exists (a vault folder
/// that was not created yet still answers). `None` when it cannot be told.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
pub fn disk_space(path: &Path) -> Option<DiskSpace> {
    use std::os::unix::ffi::OsStrExt;
    let existing = path.ancestors().find(|p| p.exists())?;
    let c_path = std::ffi::CString::new(existing.as_os_str().as_bytes()).ok()?;
    // SAFETY: an all-zero statvfs is a valid value to hand to the call that fills it.
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is NUL-terminated and outlives the call; `stats` is writable and sized.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    // Some systems leave the fragment size at 0 and report in `f_bsize` blocks.
    let frsize = if stats.f_frsize != 0 {
        stats.f_frsize as u64
    } else {
        stats.f_bsize as u64
    };
    from_blocks(
        frsize,
        stats.f_blocks as u64,
        stats.f_bfree as u64,
        stats.f_bavail as u64,
    )
}

#[cfg(not(unix))]
pub fn disk_space(_path: &Path) -> Option<DiskSpace> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_is_used_over_used_plus_what_a_user_can_still_write() {
        // 1000 blocks, 100 free, but 50 of those are reserved for root: 900 used of 900 + 50 = 950
        // is 94.7%, shown as 95.
        let d = from_blocks(4096, 1000, 100, 50).unwrap();
        assert_eq!(d.used_pct, 95);
        assert_eq!(d.free_bytes, 50 * 4096);
        assert_eq!(d.total_bytes, 1000 * 4096);
    }

    #[test]
    fn a_full_read_only_image_reads_as_full() {
        // The Android system image: every block used, a few free to nobody.
        let d = from_blocks(4096, 2_413_516, 4_070, 4_070).unwrap();
        assert_eq!(d.used_pct, 100);
        assert!(d.free_bytes < 20 * 1024 * 1024);
    }

    #[test]
    fn a_nearly_empty_data_partition_is_not_full() {
        let d = from_blocks(4096, 10_000_000, 9_000_000, 9_000_000).unwrap();
        assert_eq!(d.used_pct, 10);
        assert!(d.free_gib() > 30.0);
    }

    #[test]
    fn space_held_for_giving_back_is_not_counted_as_used() {
        let mib = 1024 * 1024;
        // 90% used with 1000 MiB free, then 32 MiB of it turns out to be the reserve.
        let d = DiskSpace {
            total_bytes: 20_000 * mib,
            free_bytes: 1000 * mib,
            used_pct: 90,
        };
        let counted = d.counting_as_free(32 * mib);
        assert_eq!(counted.free_bytes, 1032 * mib);
        assert!(counted.used_pct <= d.used_pct);
        assert_eq!(d.counting_as_free(0), d);
        // A full disk stays full when the reserve is all there is.
        let full = DiskSpace {
            total_bytes: 20_000 * mib,
            free_bytes: 0,
            used_pct: 100,
        };
        assert_eq!(full.counting_as_free(0).used_pct, 100);
        assert!(full.counting_as_free(32 * mib).used_pct >= 99);
    }

    #[test]
    fn a_disk_with_no_size_has_no_answer() {
        assert_eq!(from_blocks(4096, 0, 0, 0), None);
        assert_eq!(from_blocks(0, 100, 50, 50), None);
    }

    #[test]
    fn nothing_free_to_the_user_is_one_hundred_percent() {
        assert_eq!(from_blocks(4096, 100, 0, 0).unwrap().used_pct, 100);
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_does_not_exist_yet_uses_its_nearest_parent() {
        let dir = std::env::temp_dir()
            .join("hq-disk-test-not-created-yet")
            .join("a");
        let d = disk_space(&dir).expect("the temp folder's disk can be read");
        assert!(d.total_bytes > 0);
    }
}
