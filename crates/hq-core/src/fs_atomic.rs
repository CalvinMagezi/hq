//! One crash-safe file replace: the bytes land in a temp file beside the target, the temp file is
//! flushed to disk (`sync_all`), renamed over the target, and the directory entry is flushed too.
//! After a power cut the target is the whole old file or the whole new one, and a write that
//! reported success is still there. A rename alone does not give that: without the two syncs a
//! file system may persist the rename before the data (an empty note) or lose the rename.
//!
//! This is the helper for vault notes and other plain files. Anything that can hold a credential
//! goes through `fs_private::write_private_atomic` (mode 0600, read-back check), which does the
//! same two syncs.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// What makes bytes durable. The real one calls `sync_all`; a test passes its own to see that
/// both the file and its directory are asked to reach the disk, in the right order.
pub(crate) trait Durable {
    fn sync_file(&self, file: &File) -> io::Result<()>;
    fn sync_dir(&self, dir: &Path) -> io::Result<()>;
}

struct Disk;

impl Durable for Disk {
    fn sync_file(&self, file: &File) -> io::Result<()> {
        file.sync_all()
    }

    #[cfg(unix)]
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        File::open(dir)?.sync_all()
    }

    // Windows cannot open a directory as a file; the rename is journalled there already.
    #[cfg(not(unix))]
    fn sync_dir(&self, _dir: &Path) -> io::Result<()> {
        Ok(())
    }
}

/// Replaces `path` with `contents` so a reader, or a crash, sees the old file or the new one and
/// never a partial write.
///
/// The temp file sits in the target's directory, so the rename stays on one file system, and its
/// name is opaque and short (a long note name cannot push it over the name limit) and unique per
/// call, so concurrent writers never share it. It is removed if anything fails. The new file is
/// mode 0600; an existing file keeps its own mode, so an edit does not tighten a 0644 note. A
/// symlink at `path` is replaced by the file, not followed.
///
/// A failure to flush the directory after the rename is logged, not returned: the new content is
/// already in place, so reporting the write as failed would be wrong, and a few file systems
/// (some network and FUSE mounts) refuse a directory flush.
pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    write_atomic_with(path, contents, &Disk)
}

pub(crate) fn write_atomic_with(
    path: &Path,
    contents: &[u8],
    durable: &dyn Durable,
) -> io::Result<()> {
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        Some(_) => Path::new("."),
        None => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path has no parent directory",
            ));
        }
    };
    if path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path has no file name",
        ));
    }
    let tmp = temp_path(dir);
    let result = write_then_rename(path, &tmp, contents, durable);
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return result;
    }
    if let Err(e) = durable.sync_dir(dir) {
        tracing::warn!(
            "wrote {} but could not flush its directory: {e}",
            path.display()
        );
    }
    Ok(())
}

fn write_then_rename(
    path: &Path,
    tmp: &Path,
    contents: &[u8],
    durable: &dyn Durable,
) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(tmp)?;
    file.write_all(contents)?;
    if let Ok(meta) = std::fs::metadata(path) {
        file.set_permissions(meta.permissions())?;
    }
    durable.sync_file(&file)?;
    drop(file);
    std::fs::rename(tmp, path)
}

fn temp_path(dir: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    dir.join(format!(
        ".hqtmp-{:x}-{:x}-{:x}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        nanos
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Records every sync, and what was on disk at that moment, so order can be asserted.
    #[derive(Default)]
    struct Recorder {
        calls: RefCell<Vec<String>>,
        fail_dir: bool,
        fail_file: bool,
    }

    impl Durable for Recorder {
        fn sync_file(&self, file: &File) -> io::Result<()> {
            // The file must already hold its bytes when it is asked to reach the disk.
            let len = file.metadata()?.len();
            self.calls.borrow_mut().push(format!("file:{len}"));
            if self.fail_file {
                return Err(io::Error::other("no space"));
            }
            Ok(())
        }

        fn sync_dir(&self, dir: &Path) -> io::Result<()> {
            // The rename must already have happened when the directory is flushed.
            let names = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            self.calls
                .borrow_mut()
                .push(format!("dir:{}", names.join(",")));
            if self.fail_dir {
                return Err(io::Error::from(io::ErrorKind::InvalidInput));
            }
            Ok(())
        }
    }

    #[test]
    fn syncs_the_file_then_the_directory_after_the_rename() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let rec = Recorder::default();
        write_atomic_with(&path, b"hello", &rec).unwrap();
        assert_eq!(
            *rec.calls.borrow(),
            vec!["file:5".to_string(), "dir:note.md".to_string()],
            "the file is flushed with its bytes in it, then the directory with only the target left"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"hello");
    }

    #[test]
    fn the_real_syncs_run_on_a_real_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_failed_file_sync_leaves_the_old_file_and_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        std::fs::write(&path, "old").unwrap();
        let rec = Recorder {
            fail_file: true,
            ..Default::default()
        };
        assert!(write_atomic_with(&path, b"new", &rec).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(
            rec.calls.borrow().len(),
            1,
            "no directory flush after a failure"
        );
    }

    #[test]
    fn a_refused_directory_flush_does_not_fail_a_write_that_landed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let rec = Recorder {
            fail_dir: true,
            ..Default::default()
        };
        write_atomic_with(&path, b"new", &rec).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }

    #[test]
    fn a_path_without_a_file_name_is_refused() {
        let rec = Recorder::default();
        assert!(write_atomic_with(Path::new("/"), b"x", &rec).is_err());
        assert!(rec.calls.borrow().is_empty());
    }

    #[test]
    fn a_very_long_name_still_gets_a_short_temp_name() {
        let dir = tempfile::tempdir().unwrap();
        let name = format!("{}.md", "n".repeat(240));
        let path = dir.path().join(&name);
        write_atomic(&path, b"x").unwrap();
        assert!(path.is_file());
    }

    #[cfg(unix)]
    #[test]
    fn a_new_file_is_private_and_an_existing_one_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fresh = dir.path().join("fresh.md");
        write_atomic(&fresh, b"x").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&fresh), 0o600);

        let shared = dir.path().join("shared.md");
        std::fs::write(&shared, "old").unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_atomic(&shared, b"new").unwrap();
        assert_eq!(mode(&shared), 0o644);
    }

    #[test]
    fn concurrent_writers_to_one_path_never_leave_a_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("n.md");
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let body = vec![b'a' + i as u8; 4096];
                    for _ in 0..20 {
                        write_atomic(&path, &body).unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let text = std::fs::read(&path).unwrap();
        assert_eq!(text.len(), 4096);
        assert!(text.iter().all(|b| *b == text[0]));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
