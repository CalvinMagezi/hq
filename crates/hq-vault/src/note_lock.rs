//! Per-note striped lock shared by every writer and reviewer of a vault note.
//!
//! Callers take [`lock_note`] across read, compare, keep, write, and provenance record so no
//! other writer or restore can slip in between those steps.
//!
//! The lock holds across processes as well as threads. The daemon, the `hq` command and a helper's
//! tool process all write the same vault, and two of them appending to one note would otherwise
//! each read the old text and the second write would erase the first. After the in-process stripe,
//! a guard takes an exclusive advisory lock on `_data/locks/note-<stripe>.lock` in the vault (see
//! [`bind_vault`]); the operating system frees it if the holder dies. If the lock file cannot be
//! opened or the lock is not free within [`FILE_LOCK_WAIT`], the guard carries on with the
//! in-process lock alone and says so in the log: a stuck neighbour must never freeze HQ.
//!
//! Lock order: always take the note lock before any database connection, never hold two note
//! locks at once, and never hold a [`NoteGuard`] across an `.await` (run async tool
//! read-modify-write steps inside `tokio::task::spawn_blocking` or a synchronous block).

use std::collections::hash_map::DefaultHasher;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How many locks the notes share. A path always maps to the same one, so two writers of one note
/// meet; unrelated notes may share a lock, which only makes them wait a moment.
const NOTE_LOCKS: usize = 32;

#[cfg(debug_assertions)]
std::thread_local! {
    static HELD_STRIPES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// How long a guard waits for another process to let go of a note before it carries on without the
/// file lock. A write takes milliseconds, so this is only ever reached by a wedged neighbour.
pub const FILE_LOCK_WAIT: Duration = Duration::from_secs(5);

/// The vault whose `_data/locks` folder holds the lock files, set by [`bind_vault`].
static VAULT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Name the vault this process writes, so [`lock_note`] can lock across processes. Called by
/// `VaultClient::new`; a process has one vault, and binding another replaces the first.
pub fn bind_vault(vault: &Path) {
    let mut bound = VAULT.lock().unwrap_or_else(|p| p.into_inner());
    if bound.as_deref() != Some(vault) {
        *bound = Some(vault.to_path_buf());
    }
}

/// Take the exclusive lock on this stripe's file in the bound vault, or `None` (logged) when that
/// cannot be done.
fn lock_file(slot: usize) -> Option<File> {
    let vault = VAULT.lock().unwrap_or_else(|p| p.into_inner()).clone()?;
    lock_file_in(&vault, slot, FILE_LOCK_WAIT)
}

fn lock_file_in(vault: &Path, slot: usize, wait: Duration) -> Option<File> {
    let dir = vault.join("_data").join("locks");
    let opened = std::fs::create_dir_all(&dir).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(format!("note-{slot}.lock")))
    });
    let file = match opened {
        Ok(file) => file,
        Err(e) => {
            tracing::debug!(error = %e, "note lock file unavailable; using the in-process lock only");
            return None;
        }
    };
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(std::fs::TryLockError::WouldBlock) => {
                if started.elapsed() >= wait {
                    tracing::warn!(
                        slot,
                        "another process has held a note lock for {wait:?}; writing without the file lock"
                    );
                    return None;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                tracing::debug!(error = %e, "note file lock failed; using the in-process lock only");
                return None;
            }
        }
    }
}

/// Guard returned by [`lock_note`]. Holds the stripe mutex, and the file lock when there is one,
/// until dropped.
pub struct NoteGuard {
    // Dropping the file closes it, which releases the operating system lock. Declared before the
    // mutex guard so another thread of this process cannot take the stripe and find the file busy.
    _file: Option<File>,
    _guard: MutexGuard<'static, ()>,
    #[cfg(debug_assertions)]
    slot: usize,
}

impl Drop for NoteGuard {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        HELD_STRIPES.with(|held| {
            held.set(held.get() & !(1u32 << self.slot));
        });
    }
}

/// Held while a note is read, compared, kept, written, and recorded, so nothing slips in between
/// those steps.
pub fn lock_note(rel: &str) -> NoteGuard {
    static LOCKS: [Mutex<()>; NOTE_LOCKS] = [const { Mutex::new(()) }; NOTE_LOCKS];
    let slot = stripe_of(rel);
    #[cfg(debug_assertions)]
    HELD_STRIPES.with(|held| {
        let mask = 1u32 << slot;
        debug_assert!(
            held.get() & mask == 0,
            "re-entrant note_lock on stripe {slot} for '{rel}'"
        );
        held.set(held.get() | mask);
    });
    let guard = LOCKS[slot]
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    NoteGuard {
        _file: lock_file(slot),
        _guard: guard,
        #[cfg(debug_assertions)]
        slot,
    }
}

fn stripe_of(rel: &str) -> usize {
    let mut hasher = DefaultHasher::new();
    // `a//b` and `./a/b` name the same file, so they must pick the same lock.
    for part in rel.split('/').filter(|p| !p.is_empty() && *p != ".") {
        part.hash(&mut hasher);
    }
    (hasher.finish() % NOTE_LOCKS as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::time::Duration;

    #[test]
    fn spellings_of_one_path_share_a_lock() {
        let _held = lock_note("Notebooks/Inbox/a.md");
        let (tx, rx) = std::sync::mpsc::channel();
        let other = std::thread::spawn(move || {
            let _again = lock_note("./Notebooks//Inbox/a.md");
            tx.send(()).unwrap();
        });
        // The second spelling must wait for the first; if it got another lock it would not.
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        drop(_held);
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        other.join().unwrap();
    }

    #[test]
    fn two_notes_sharing_a_stripe_both_finish_without_deadlock() {
        let first = "Notebooks/Inbox/stripe-a.md";
        let target_stripe = stripe_of(first);
        let second = (0..10_000)
            .map(|i| format!("Notebooks/Inbox/stripe-{i}.md"))
            .find(|p| p != first && stripe_of(p) == target_stripe)
            .expect("32 stripes guarantee a collision within 10k paths");

        let barrier = Arc::new(Barrier::new(2));
        let b1 = barrier.clone();
        let b2 = barrier.clone();

        let t1 = std::thread::spawn(move || {
            b1.wait();
            for _ in 0..50 {
                let _g = lock_note(first);
                std::thread::yield_now();
            }
        });
        let t2 = std::thread::spawn(move || {
            b2.wait();
            for _ in 0..50 {
                let _g = lock_note(&second);
                std::thread::yield_now();
            }
        });

        t1.join().unwrap();
        t2.join().unwrap();
    }

    #[test]
    fn a_neighbour_holding_the_file_lock_for_good_does_not_freeze_the_writer() {
        let dir = tempfile::tempdir().unwrap();
        let held = lock_file_in(dir.path(), 3, Duration::from_secs(1)).expect("free at first");
        let started = Instant::now();
        // The lock is a different open file, as another process's would be.
        assert!(lock_file_in(dir.path(), 3, Duration::from_millis(60)).is_none());
        assert!(started.elapsed() < Duration::from_secs(2));
        // Other stripes are free, and letting go frees this one.
        assert!(lock_file_in(dir.path(), 4, Duration::from_millis(60)).is_some());
        drop(held);
        assert!(lock_file_in(dir.path(), 3, Duration::from_millis(60)).is_some());
    }

    #[test]
    fn an_unwritable_lock_folder_falls_back_to_the_in_process_lock() {
        let dir = tempfile::tempdir().unwrap();
        // `_data` is a file, so `_data/locks` cannot be made.
        std::fs::write(dir.path().join("_data"), "x").unwrap();
        assert!(lock_file_in(dir.path(), 0, Duration::from_millis(10)).is_none());
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "re-entrant note_lock")]
    fn reentering_same_stripe_panics_in_debug() {
        let _first = lock_note("Notebooks/Inbox/reentry.md");
        let _second = lock_note("Notebooks/Inbox/reentry.md");
    }
}
