//! How much disk a folder holds, measured with a time budget so a huge one cannot tie the host up.
//!
//! Counts the blocks the files really occupy (what a delete gives back), not their apparent size,
//! and counts a hard-linked file once. Never follows a link. A walk that runs out of time or
//! entries says so: the number is then "at least this much".

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Entries one walk reads before it stops.
const MAX_ENTRIES: u64 = 3_000_000;
/// Hard-linked files remembered, so counting them once cannot use unbounded memory.
const MAX_LINKED: usize = 200_000;
/// How often the clock is read.
const CLOCK_EVERY: u64 = 256;

/// Bytes on disk under `paths` and whether the number is complete.
pub(super) fn size(paths: &[PathBuf], budget: Duration) -> (u64, bool) {
    let deadline = Instant::now() + budget;
    let mut total = 0u64;
    let mut seen_entries = 0u64;
    let mut linked: HashSet<(u64, u64)> = HashSet::new();
    let mut exact = true;
    let mut stack: Vec<PathBuf> = paths.to_vec();
    while let Some(path) = stack.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        seen_entries += 1;
        if seen_entries.is_multiple_of(CLOCK_EVERY) && Instant::now() >= deadline {
            return (total, false);
        }
        if seen_entries >= MAX_ENTRIES {
            return (total, false);
        }
        let counted = meta.nlink() <= 1
            || linked.len() >= MAX_LINKED
            || linked.insert((meta.dev(), meta.ino()));
        if counted {
            total = total.saturating_add(meta.blocks().saturating_mul(512));
        }
        if meta.is_dir() {
            match std::fs::read_dir(&path) {
                Ok(rd) => stack.extend(rd.flatten().map(|e| e.path())),
                // A folder that cannot be read is a part this walk did not see.
                Err(_) => exact = false,
            }
        }
    }
    (total, exact)
}

/// Whether `path` is a real folder (not a link to one).
pub(super) fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_files_once_and_follows_no_link() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::write(a.join("one"), vec![1u8; 100_000]).unwrap();
        std::fs::write(a.join("sub/two"), vec![2u8; 100_000]).unwrap();
        // A link to the folder itself and a hard link to a file add nothing.
        std::os::unix::fs::symlink(&a, a.join("loop")).unwrap();
        std::fs::hard_link(a.join("one"), a.join("sub/one-again")).unwrap();
        let (bytes, exact) = size(std::slice::from_ref(&a), Duration::from_secs(5));
        assert!(exact);
        assert!((200_000..400_000).contains(&bytes), "{bytes}");
    }

    #[test]
    fn a_missing_path_is_empty_and_a_spent_budget_says_so() {
        let (bytes, exact) = size(
            &[PathBuf::from("/definitely/not/here")],
            Duration::from_secs(1),
        );
        assert_eq!((bytes, exact), (0, true));
        let t = tempfile::tempdir().unwrap();
        for i in 0..1000 {
            std::fs::write(t.path().join(format!("f{i}")), b"x").unwrap();
        }
        let (_, exact) = size(&[t.path().to_path_buf()], Duration::ZERO);
        assert!(!exact, "no time at all cannot be a complete count");
    }

    #[test]
    fn is_real_dir_refuses_a_link() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("d");
        std::fs::create_dir(&d).unwrap();
        let l = t.path().join("l");
        std::os::unix::fs::symlink(&d, &l).unwrap();
        assert!(is_real_dir(&d));
        assert!(!is_real_dir(&l));
        assert!(!is_real_dir(&t.path().join("nope")));
    }
}
