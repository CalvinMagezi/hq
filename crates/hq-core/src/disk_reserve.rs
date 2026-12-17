//! A safety reserve for the database: one small file kept beside `vault.db` that HQ deletes the
//! moment the disk runs low, so the writes that matter (the chat, notes, the inbox) still land
//! when everything else is failing.
//!
//! A full disk is the worst time for a write to fail, and the usual cause is something other than
//! HQ (a download, a runaway build). The file holds real, allocated space. Releasing it hands that
//! space back at once, and the daemon then tells the owner, in words, to free something. The
//! daemon puts the file back by itself when there is room again.
//!
//! Three rules keep it from doing harm:
//!
//! - **Never a cause of the alarm.** It is only made when free space is well above the line where
//!   it is given up (`RECREATE_FACTOR` against `RELEASE_FACTOR`, a gap of six reserves), so making
//!   it cannot drop the disk under the line, and a disk that hovers near the line does not make
//!   and delete it over and over.
//! - **Off on a small disk.** Below [`MIN_DISK_BYTES`] in all, 32 MB is too large a share to hold
//!   back, so there is no file there.
//! - **Not data.** The name starts with `vault.db`, which every place that walks the vault already
//!   treats as database machinery: backups skip it, sizes do not count it, and nothing reads it.
//!
//! This module is the mechanics and the decision. Who calls it is `hq-db` (release on a refused
//! write or a low reading, no file is ever made there) and the daemon's `disk-reserve` task
//! (make it, put it back, tell the owner).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::disk::DiskSpace;

/// Default size of the reserve, in MB.
pub const DEFAULT_SIZE_MB: u64 = 32;
/// Smallest and largest reserve the config may ask for, in MB.
pub const SIZE_MB_RANGE: (u64, u64) = (4, 512);
/// A disk smaller than this has no reserve (2 GiB).
pub const MIN_DISK_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The reserve is given up when free space falls under this many reserves.
pub const RELEASE_FACTOR: u64 = 2;
/// The reserve is made again once free space is back over this many reserves.
pub const RECREATE_FACTOR: u64 = 8;

const MIB: u64 = 1024 * 1024;
/// Written in pieces this big, so a 32 MB file never needs 32 MB of memory.
const CHUNK: usize = MIB as usize;

/// The path of the reserve for the database at `db_path` (`vault.db-reserve`).
pub fn reserve_path(db_path: &Path) -> PathBuf {
    let mut name = db_path.as_os_str().to_owned();
    name.push("-reserve");
    PathBuf::from(name)
}

fn part_path(reserve: &Path) -> PathBuf {
    let mut name = reserve.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

/// What the disk looks like to the reserve. The daemon passes the real file system; a test passes
/// a closure.
pub trait SpaceProbe {
    fn probe(&self, path: &Path) -> Option<DiskSpace>;
}

/// The file system itself.
pub struct RealDisk;

impl SpaceProbe for RealDisk {
    fn probe(&self, path: &Path) -> Option<DiskSpace> {
        crate::disk::disk_space(path)
    }
}

impl<F: Fn(&Path) -> Option<DiskSpace>> SpaceProbe for F {
    fn probe(&self, path: &Path) -> Option<DiskSpace> {
        self(path)
    }
}

/// Bytes the reserve at `path` holds right now, 0 when there is none.
pub fn held_bytes(path: &Path) -> u64 {
    match fs::metadata(path) {
        Ok(m) if m.is_file() => m.len(),
        _ => 0,
    }
}

/// Deletes the reserve (and a half-made one). True when there was a reserve to give up.
pub fn release(path: &Path) -> bool {
    let _ = fs::remove_file(part_path(path));
    match fs::remove_file(path) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => {
            tracing::warn!(path = %path.display(), "could not delete the disk reserve: {e}");
            false
        }
    }
}

/// Gives the reserve up when free space on its disk is under [`RELEASE_FACTOR`] reserves (of the
/// size it has now). Quiet and cheap when there is no reserve. True when it was released.
pub fn release_if_low(path: &Path, probe: &dyn SpaceProbe) -> bool {
    let held = held_bytes(path);
    if held == 0 {
        return false;
    }
    let Some(space) = probe.probe(path) else {
        return false;
    };
    if space.free_bytes < held.saturating_mul(RELEASE_FACTOR) {
        return release(path);
    }
    false
}

/// What one look at the disk led to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// No reserve here: switched off, a disk too small for one, or a disk that cannot be read.
    Off,
    /// The reserve is held and the disk is fine. Nothing to do.
    Steady,
    /// The reserve was just made (or put back): the disk has room.
    Created,
    /// The reserve was just given up. `free_bytes` is the space free after that.
    Released { free_bytes: u64 },
    /// There is no reserve and not enough room to make one. `free_bytes` is what is free.
    Low { free_bytes: u64 },
    /// There was room, but the file could not be made.
    CreateFailed,
}

/// The reserve of one database.
#[derive(Debug, Clone)]
pub struct Reserve {
    path: PathBuf,
    size: u64,
}

impl Reserve {
    /// A reserve of `size_mb` MB (clamped to [`SIZE_MB_RANGE`]) at `path`.
    pub fn new(path: PathBuf, size_mb: u64) -> Self {
        let mb = size_mb.clamp(SIZE_MB_RANGE.0, SIZE_MB_RANGE.1);
        Self {
            path,
            size: mb * MIB,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn size_bytes(&self) -> u64 {
        self.size
    }

    /// Free space under which the reserve is given up.
    pub fn release_below(&self) -> u64 {
        self.size * RELEASE_FACTOR
    }

    /// Free space over which the reserve is made again.
    pub fn recreate_above(&self) -> u64 {
        self.size * RECREATE_FACTOR
    }

    /// Looks at the disk once and does what it calls for: make the reserve when there is plenty
    /// of room, give it up when there is little, and take it away when `enabled` is false or
    /// the disk is too small.
    pub fn tick(&self, probe: &dyn SpaceProbe, enabled: bool) -> Step {
        let held = held_bytes(&self.path);
        let Some(space) = probe.probe(&self.path) else {
            return Step::Off;
        };
        if !enabled || space.total_bytes < MIN_DISK_BYTES {
            release(&self.path);
            return Step::Off;
        }
        let free = space.free_bytes;
        if held > 0 && held != self.size && free >= self.recreate_above() {
            // The configured size changed: replace it now, while there is plenty of room.
            return self.make();
        }
        if held > 0 {
            if free < held.saturating_mul(RELEASE_FACTOR) {
                release(&self.path);
                return Step::Released {
                    free_bytes: free.saturating_add(held),
                };
            }
            return Step::Steady;
        }
        if free >= self.recreate_above() {
            return self.make();
        }
        Step::Low { free_bytes: free }
    }

    fn make(&self) -> Step {
        match create(&self.path, self.size) {
            Ok(()) => Step::Created,
            Err(e) => {
                tracing::warn!(path = %self.path.display(), "could not make the disk reserve: {e}");
                Step::CreateFailed
            }
        }
    }
}

/// Writes `size` bytes of real data to `path`, through a `.part` file that is flushed and then
/// renamed, so a reader never sees a short reserve. The bytes are not zeros: a file system that
/// compresses or deduplicates would otherwise keep the space free, and the reserve would hold
/// nothing. On a refused write (the disk filled meanwhile) the part is deleted and the error returned.
pub fn create(path: &Path, size: u64) -> io::Result<()> {
    let part = part_path(path);
    let _ = fs::remove_file(&part);
    let written = write_noise(&part, size);
    if let Err(e) = written {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    fs::rename(&part, path).inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

fn write_noise(part: &Path, size: u64) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(part)?;
    // xorshift64*: not random in any way that matters, only not compressible and not the same
    // twice. The seed is the clock and the process, so no two reserves are alike.
    let mut state = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15)
        ^ (u64::from(std::process::id()) << 32)
        | 1;
    let mut buf = vec![0u8; CHUNK];
    let mut left = size;
    while left > 0 {
        for word in buf.chunks_exact_mut(8) {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            word.copy_from_slice(&state.wrapping_mul(0x2545_F491_4F6C_DD1D).to_le_bytes());
        }
        let n = left.min(CHUNK as u64) as usize;
        file.write_all(&buf[..n])?;
        left -= n as u64;
    }
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const GIB: u64 = 1024 * MIB;

    fn disk(free: u64, total: u64) -> Option<DiskSpace> {
        Some(DiskSpace {
            total_bytes: total,
            free_bytes: free,
            used_pct: 50,
        })
    }

    fn reserve_in(dir: &Path) -> Reserve {
        // 4 MB, the smallest the config allows, so the tests write little.
        Reserve::new(reserve_path(&dir.join("vault.db")), 4)
    }

    #[test]
    fn the_reserve_sits_beside_the_database_under_a_name_the_vault_treats_as_database_files() {
        let p = reserve_path(Path::new("/v/_data/vault.db"));
        assert_eq!(p, Path::new("/v/_data/vault.db-reserve"));
        assert!(
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("vault.db")
        );
    }

    #[test]
    fn with_room_it_is_made_at_its_size_and_then_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let r = reserve_in(dir.path());
        let probe = |_: &Path| disk(50 * GIB, 100 * GIB);
        assert_eq!(r.tick(&probe, true), Step::Created);
        assert_eq!(held_bytes(r.path()), 4 * MIB);
        assert_eq!(r.tick(&probe, true), Step::Steady);
        assert!(!part_path(r.path()).exists(), "no half-made file is left");
    }

    #[test]
    fn it_holds_real_bytes_not_zeros() {
        let dir = tempfile::tempdir().unwrap();
        let r = reserve_in(dir.path());
        r.tick(&|_: &Path| disk(50 * GIB, 100 * GIB), true);
        let bytes = fs::read(r.path()).unwrap();
        let zeros = bytes.iter().filter(|b| **b == 0).count();
        // About 1 in 256 of random bytes is zero; a hole-punched or zero-filled file is all.
        assert!(
            zeros < bytes.len() / 50,
            "{zeros} of {} are zero",
            bytes.len()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(r.path()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn when_free_space_falls_under_the_line_it_is_given_up_once() {
        let dir = tempfile::tempdir().unwrap();
        let r = reserve_in(dir.path());
        let free = Cell::new(50 * GIB);
        let probe = |_: &Path| disk(free.get(), 100 * GIB);
        assert_eq!(r.tick(&probe, true), Step::Created);

        // Release below two reserves (8 MB here).
        free.set(7 * MIB);
        assert_eq!(
            r.tick(&probe, true),
            Step::Released {
                free_bytes: 7 * MIB + 4 * MIB
            }
        );
        assert_eq!(held_bytes(r.path()), 0);
        // Still low next time: reported as low, nothing deleted again, nothing made.
        assert_eq!(
            r.tick(&probe, true),
            Step::Low {
                free_bytes: 7 * MIB
            }
        );
        assert_eq!(held_bytes(r.path()), 0);
    }

    #[test]
    fn it_does_not_come_back_until_there_is_clearly_room_and_then_it_does() {
        let dir = tempfile::tempdir().unwrap();
        let r = reserve_in(dir.path());
        let free = Cell::new(7 * MIB);
        let probe = |_: &Path| disk(free.get(), 100 * GIB);
        assert!(matches!(r.tick(&probe, true), Step::Low { .. }));

        // Over the release line but under the make line (8 reserves = 32 MB): still no reserve,
        // still reported as low, nothing written.
        free.set(20 * MIB);
        assert_eq!(
            r.tick(&probe, true),
            Step::Low {
                free_bytes: 20 * MIB
            }
        );
        assert_eq!(held_bytes(r.path()), 0);

        free.set(40 * MIB);
        assert_eq!(r.tick(&probe, true), Step::Created);
        // Making it takes its size off the free space; that must still be over the release line,
        // or it would be deleted on the next look and the loop would never end.
        assert!(40 * MIB - r.size_bytes() > r.release_below());
        assert_eq!(held_bytes(r.path()), 4 * MIB);
    }

    #[test]
    fn making_the_reserve_can_never_put_the_disk_under_its_own_release_line() {
        for mb in [SIZE_MB_RANGE.0, DEFAULT_SIZE_MB, SIZE_MB_RANGE.1] {
            let r = Reserve::new(PathBuf::from("/x"), mb);
            assert!(r.recreate_above() - r.size_bytes() > r.release_below());
        }
    }

    #[test]
    fn a_small_disk_has_none_and_a_leftover_one_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let r = reserve_in(dir.path());
        let small = |_: &Path| disk(900 * MIB, GIB);
        assert_eq!(r.tick(&small, true), Step::Off);
        assert_eq!(held_bytes(r.path()), 0);

        create(r.path(), MIB).unwrap();
        assert_eq!(r.tick(&small, true), Step::Off);
        assert_eq!(held_bytes(r.path()), 0, "a disk that became small drops it");
    }

    #[test]
    fn switched_off_removes_it_and_an_unreadable_disk_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let r = reserve_in(dir.path());
        let probe = |_: &Path| disk(50 * GIB, 100 * GIB);
        r.tick(&probe, true);
        assert_eq!(r.tick(&probe, false), Step::Off);
        assert_eq!(held_bytes(r.path()), 0);

        r.tick(&probe, true);
        assert_eq!(r.tick(&|_: &Path| None, true), Step::Off);
        assert_eq!(held_bytes(r.path()), 4 * MIB, "no reading, no change");
    }

    #[test]
    fn a_changed_size_replaces_the_file_when_there_is_room() {
        let dir = tempfile::tempdir().unwrap();
        let path = reserve_path(&dir.path().join("vault.db"));
        let probe = |_: &Path| disk(50 * GIB, 100 * GIB);
        assert_eq!(
            Reserve::new(path.clone(), 4).tick(&probe, true),
            Step::Created
        );
        assert_eq!(
            Reserve::new(path.clone(), 5).tick(&probe, true),
            Step::Created
        );
        assert_eq!(held_bytes(&path), 5 * MIB);
    }

    #[test]
    fn the_size_is_clamped_to_what_makes_sense() {
        assert_eq!(Reserve::new(PathBuf::from("/x"), 0).size_bytes(), 4 * MIB);
        assert_eq!(
            Reserve::new(PathBuf::from("/x"), 100_000).size_bytes(),
            512 * MIB
        );
    }

    #[test]
    fn release_if_low_reads_the_size_the_file_has_and_does_nothing_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = reserve_path(&dir.path().join("vault.db"));
        let low = |_: &Path| disk(MIB, 100 * GIB);
        assert!(
            !release_if_low(&path, &low),
            "no reserve, nothing to give up"
        );

        create(&path, 4 * MIB).unwrap();
        // 9 MB free is over two reserves (8 MB): keep it.
        assert!(!release_if_low(&path, &|_: &Path| disk(9 * MIB, 100 * GIB)));
        assert!(path.exists());
        assert!(release_if_low(&path, &low));
        assert!(!path.exists());
    }

    #[test]
    fn a_half_made_file_is_cleared_by_release_and_by_the_next_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let path = reserve_path(&dir.path().join("vault.db"));
        fs::write(part_path(&path), b"half").unwrap();
        create(&path, MIB).unwrap();
        assert_eq!(held_bytes(&path), MIB);
        assert!(!part_path(&path).exists());

        fs::write(part_path(&path), b"half").unwrap();
        assert!(release(&path));
        assert!(!part_path(&path).exists());
        assert!(!release(&path), "nothing left to give up");
    }

    #[test]
    fn a_failed_make_leaves_no_file_and_reports_it() {
        let dir = tempfile::tempdir().unwrap();
        // A reserve whose folder does not exist cannot be written.
        let r = Reserve::new(dir.path().join("missing").join("vault.db-reserve"), 4);
        let probe = |_: &Path| disk(50 * GIB, 100 * GIB);
        assert_eq!(r.tick(&probe, true), Step::CreateFailed);
        assert!(!r.path().exists());
    }
}
