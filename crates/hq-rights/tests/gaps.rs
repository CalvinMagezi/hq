//! Everything the scan could not look at is counted, and `complete()` says so.

mod common;

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use common::*;
use hq_rights::{Error, Roots, ScanReport, scan};

fn vault_only(vault: &Path) -> Roots {
    Roots {
        vault: vault.to_path_buf(),
        database: None,
        hq_home: None,
        log_dirs: vec![],
    }
}

/// A scan that must not hang: a pipe or socket opened by mistake would block.
fn scan_within_a_timeout(roots: Roots) -> ScanReport {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(scan(&roots, NAME).unwrap());
    });
    rx.recv_timeout(Duration::from_secs(20))
        .expect("the scan did not finish")
}

#[test]
fn a_missing_vault_is_not_an_empty_clean_result() {
    let dir = tempfile::tempdir().unwrap();
    let r = scan(&vault_only(&dir.path().join("typo")), NAME).unwrap();
    assert_eq!(r.total_hits(), 0);
    assert_eq!(r.skipped.roots_missing, 1);
    assert!(!r.complete());
}

#[test]
fn a_missing_home_and_log_folder_are_counted_too() {
    let f = fixture();
    let mut roots = f.roots.clone();
    roots.hq_home = Some(f.dir.path().join("no-home"));
    roots.log_dirs.push(f.dir.path().join("no-logs"));
    let r = scan(&roots, NAME).unwrap();
    assert_eq!(r.skipped.roots_missing, 2);
    assert!(!r.complete());
}

#[test]
fn a_root_that_is_a_link_is_followed_because_the_caller_named_it() {
    let f = fixture();
    #[cfg(unix)]
    {
        let link = f.dir.path().join("vault-link");
        std::os::unix::fs::symlink(&f.roots.vault, &link).unwrap();
        let mut roots = f.roots.clone();
        roots.vault = link;
        let r = scan(&roots, NAME).unwrap();
        assert!(r.complete());
        assert_eq!(r.total_hits(), scan(&f.roots, NAME).unwrap().total_hits());
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    /// Puts the mode back when dropped so the temporary folder can be removed.
    struct Restore(std::path::PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }

    fn can_still_read(dir: &Path) -> bool {
        fs::read_dir(dir).is_ok()
    }

    #[test]
    fn a_folder_that_cannot_be_listed_is_counted() {
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("Notebooks/locked");
        write(&locked.join("n.md"), NAME.as_bytes());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let _restore = Restore(locked.clone());
        if can_still_read(&locked) {
            return; // running as a user the mode does not bind
        }
        let r = scan(&vault_only(dir.path()), NAME).unwrap();
        assert_eq!(r.skipped.dirs_unreadable, 1);
        assert_eq!(r.total_hits(), 0);
        assert!(!r.complete());
    }

    #[test]
    fn entries_that_cannot_be_examined_are_counted_and_their_names_checked() {
        let dir = tempfile::tempdir().unwrap();
        let half = dir.path().join("Notebooks/half");
        write(&half.join(format!("{NAME}.md")), b"x");
        // Listable but not searchable: the names show, the types cannot be read.
        fs::set_permissions(&half, fs::Permissions::from_mode(0o444)).unwrap();
        let _restore = Restore(half.clone());
        if fs::symlink_metadata(half.join(format!("{NAME}.md"))).is_ok() {
            return;
        }
        let r = scan(&vault_only(dir.path()), NAME).unwrap();
        assert_eq!(r.skipped.entries_unreadable, 1);
        assert_eq!(r.total_hits(), 1, "the name of the entry is still checked");
        assert!(!r.complete());
    }

    #[test]
    fn a_file_that_cannot_be_opened_is_counted() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("secret.txt");
        write(&file, NAME.as_bytes());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        let _restore = Restore(file.clone());
        if fs::File::open(&file).is_ok() {
            return;
        }
        let r = scan(&vault_only(dir.path()), NAME).unwrap();
        assert_eq!(r.place(hq_rights::Place::VaultOther).files_unreadable, 1);
        assert!(!r.complete());
    }

    #[test]
    fn a_pipe_and_a_socket_are_counted_and_never_opened() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.is_ok_and(|s| s.success()));
        let _socket = std::os::unix::net::UnixListener::bind(dir.path().join("sock")).unwrap();
        let r = scan_within_a_timeout(vault_only(dir.path()));
        assert_eq!(r.skipped.not_regular, 2);
        assert!(!r.complete());
    }

    #[test]
    fn a_symlinked_database_is_counted_not_called_missing() {
        let f = fixture();
        let real = f.roots.database.clone().unwrap();
        let link = f.dir.path().join("linked.db");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut roots = f.roots.clone();
        roots.database = Some(link);
        let r = scan(&roots, NAME).unwrap();
        assert!(r.database.not_regular_file && !r.database.present);
        assert!(!r.database.not_found && !r.complete());
    }

    #[test]
    fn a_read_only_tree_is_scanned_and_stays_as_it_was() {
        let f = fixture();
        let notes = f.roots.vault.join("Notebooks");
        let mut dirs = vec![notes.clone()];
        let mut stack = vec![notes];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap().flatten() {
                if e.path().is_dir() {
                    dirs.push(e.path());
                    stack.push(e.path());
                }
            }
        }
        for d in &dirs {
            fs::set_permissions(d, fs::Permissions::from_mode(0o555)).unwrap();
        }
        let restore: Vec<_> = dirs.iter().cloned().map(Restore).collect();
        let (hashes, times) = (hash_tree(&f.roots.vault), mtimes(&f.roots.vault));
        let r = scan(&f.roots, NAME).unwrap();
        assert!(r.complete() && r.total_hits() > 0);
        assert_eq!(hashes, hash_tree(&f.roots.vault));
        assert_eq!(times, mtimes(&f.roots.vault));
        drop(restore);
    }
}

#[test]
fn a_tree_deeper_than_the_walk_is_counted_as_cut() {
    let dir = tempfile::tempdir().unwrap();
    let mut deep = dir.path().to_path_buf();
    for _ in 0..70 {
        deep.push("d");
    }
    write(&deep.join("n.md"), NAME.as_bytes());
    let r = scan(&vault_only(dir.path()), NAME).unwrap();
    assert_eq!(r.skipped.depth_cut, 1);
    assert_eq!(r.total_hits(), 0);
    assert!(!r.complete());
}

#[test]
fn a_database_that_is_not_there_or_not_a_file_is_counted() {
    let f = fixture();
    let mut roots = f.roots.clone();
    roots.database = Some(f.dir.path().join("gone.db"));
    let r = scan(&roots, NAME).unwrap();
    assert!(r.database.not_found && !r.complete());
    roots.database = Some(f.roots.vault.join("Notebooks"));
    let r = scan(&roots, NAME).unwrap();
    assert!(r.database.not_regular_file && !r.complete());
    roots.database = None;
    assert!(scan(&roots, NAME).unwrap().complete());
}

#[test]
fn a_hot_journal_is_not_replayed_or_ignored() {
    let f = fixture();
    let db = f.roots.database.clone().unwrap();
    let journal = format!("{}-journal", db.display());
    write(Path::new(&journal), b"a rollback journal");
    let before = hash_tree(f.dir.path());
    let r = scan(&f.roots, NAME).unwrap();
    assert!(r.database.skipped_hot_journal && !r.complete());
    assert_eq!(r.database.tables_scanned, 0);
    assert_eq!(before, hash_tree(f.dir.path()));
}

#[test]
fn a_database_a_crash_left_with_its_wal_and_shm_is_read_and_stays_as_it_was() {
    let f = fixture();
    let db = f.roots.database.clone().unwrap();
    let live = rusqlite::Connection::open(&db).unwrap();
    live.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    live.execute(
        "INSERT INTO chat_threads (thread_id, title, created_at, updated_at) VALUES ('t9', ?1, '2026-01-01', '2026-01-01')",
        [NAME],
    )
    .unwrap();
    let copy = f.dir.path().join("crashed");
    std::fs::create_dir_all(copy.join("_data")).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        std::fs::copy(
            format!("{}{suffix}", db.display()),
            copy.join(format!("_data/vault.db{suffix}")),
        )
        .unwrap();
    }
    drop(live);
    let roots = Roots {
        vault: copy.clone(),
        database: Some(copy.join("_data/vault.db")),
        hq_home: None,
        log_dirs: vec![],
    };
    let files = |d: &Path| hash_tree(d).into_keys().collect::<Vec<_>>();
    let main = std::fs::read(copy.join("_data/vault.db")).unwrap();
    let wal = std::fs::read(copy.join("_data/vault.db-wal")).unwrap();
    let listing = files(&copy);
    let r = scan(&roots, NAME).unwrap();
    assert!(r.database.values_with_name >= 2, "{:?}", r.database);
    assert_eq!(std::fs::read(copy.join("_data/vault.db")).unwrap(), main);
    assert_eq!(std::fs::read(copy.join("_data/vault.db-wal")).unwrap(), wal);
    assert_eq!(files(&copy), listing);
}

#[test]
fn a_live_scan_leaves_files_and_times_alone_apart_from_the_shm() {
    let f = fixture();
    let db = f.roots.database.clone().unwrap();
    let live = rusqlite::Connection::open(&db).unwrap();
    live.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    live.execute(
        "INSERT INTO chat_threads (thread_id, title, created_at, updated_at) VALUES ('t5', ?1, '2026-01-01', '2026-01-01')",
        [NAME],
    )
    .unwrap();
    let shm = std::path::PathBuf::from(format!("{}-shm", db.display()));
    fn skip_shm<V>(
        m: std::collections::BTreeMap<std::path::PathBuf, V>,
        shm: &Path,
    ) -> std::collections::BTreeMap<std::path::PathBuf, V> {
        m.into_iter().filter(|(p, _)| p != shm).collect()
    }
    let (hashes, times) = (
        skip_shm(hash_tree(f.dir.path()), &shm),
        skip_shm(mtimes(f.dir.path()), &shm),
    );
    let r = scan(&f.roots, NAME).unwrap();
    assert!(!r.database.side_files_changed, "{:?}", r.database);
    assert_eq!(hashes, skip_shm(hash_tree(f.dir.path()), &shm));
    assert_eq!(times, skip_shm(mtimes(f.dir.path()), &shm));
    assert!(shm.exists());
    drop(live);
}

#[test]
fn nothing_printable_carries_a_name_or_a_path() {
    let f = fixture();
    let secret_dir = f.dir.path().join(format!("{NAME} Ltd"));
    let roots = Roots {
        vault: secret_dir.clone(),
        database: Some(secret_dir.join("vault.db")),
        hq_home: Some(secret_dir.join("home")),
        log_dirs: vec![secret_dir.join("logs")],
    };
    let errors = [
        Error::EmptyName,
        Error::NameTooShort,
        Error::NameTooLong,
        Error::Database(26),
    ];
    let shown = format!("{roots:?}\n{}", {
        errors
            .iter()
            .map(|e| format!("{e:?} {e}"))
            .collect::<Vec<_>>()
            .join("\n")
    })
    .to_lowercase();
    let tmp = f.dir.path().to_string_lossy().to_lowercase();
    for part in ["zyxqv", "plumtree", "ltd", tmp.as_str()] {
        assert!(!shown.contains(part), "{part}");
    }
    // The report of a scan of those roots names nothing either.
    let r = scan(&roots, NAME).unwrap();
    let shown = format!("{r:?}").to_lowercase();
    assert!(!shown.contains("zyxqv") && !shown.contains(tmp.as_str()));
}
