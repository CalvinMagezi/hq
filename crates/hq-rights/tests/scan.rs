mod common;

use common::*;
use hq_rights::{Place, scan};

#[test]
fn the_fixture_is_found_place_by_place() {
    let f = fixture();
    let r = scan(&f.roots, NAME).unwrap();
    for place in [
        Place::BooksLedger,
        Place::BooksTemp,
        Place::BooksExchange,
        Place::Notes,
        Place::Threads,
        Place::SystemNotes,
        Place::Trash,
        Place::Spill,
        Place::BrandKits,
        Place::ServiceLogs,
        Place::HomeLogs,
        Place::HomeRun,
    ] {
        assert!(r.place(place).text_matches >= 1, "{place:?}");
    }
    // Two spellings in one line: the name as typed and in capitals.
    assert_eq!(r.place(Place::BooksLedger).text_matches, 2);
    assert_eq!(r.place(Place::Notes).names_with_name, 1);
    // The slug spelling of the name finds the concept page named zyxqv-plumtree.
    assert_eq!(r.place(Place::Graph).names_with_name, 1);
    assert_eq!(r.place(Place::Media).binary_files_with_name, 1);
    assert_eq!(r.place(Place::Media).text_files_with_name, 0);
    assert!(r.database.present && r.database.values_with_name >= 1);
    // The raw bytes of vault.db show the name too, as a binary file.
    assert_eq!(r.place(Place::Database).binary_files_with_name, 1);
    assert_eq!(r.place(Place::HomeOther).hits(), 0);
}

#[test]
fn the_graph_file_named_in_lower_case_is_found_by_name() {
    let f = fixture();
    let r = scan(&f.roots, "zyxqv-plumtree").unwrap();
    assert_eq!(r.place(Place::Graph).names_with_name, 1);
}

#[test]
fn scan_changes_nothing() {
    let f = fixture();
    let before = hash_tree(f.dir.path());
    let files_before: Vec<_> = before.keys().cloned().collect();
    let r = scan(&f.roots, NAME).unwrap();
    assert!(r.total_hits() > 0);
    assert!(r.complete(), "{r:?}");
    let after = hash_tree(f.dir.path());
    assert_eq!(before, after);
    // Side files: the fixture closed its database cleanly, so only the main file may exist, and
    // the scan must not leave a -wal or -shm behind.
    let side = |v: &Vec<std::path::PathBuf>| {
        v.iter()
            .filter(|p| {
                let n = p.file_name().unwrap().to_string_lossy();
                n.ends_with("-wal") || n.ends_with("-shm")
            })
            .count()
    };
    let files_after: Vec<_> = after.keys().cloned().collect();
    assert_eq!(side(&files_before), side(&files_after));
}

#[test]
fn a_live_database_is_read_and_its_data_and_wal_stay_byte_identical() {
    let f = fixture();
    let db = f.roots.database.clone().unwrap();
    // A writer that stays open keeps the -wal and -shm alive, like a running HQ.
    let live = rusqlite::Connection::open(&db).unwrap();
    live.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    live.execute(
        "INSERT INTO chat_threads (thread_id, title, created_at, updated_at) VALUES ('t2', ?1, '2026-01-01', '2026-01-01')",
        [NAME],
    )
    .unwrap();
    let wal = std::path::PathBuf::from(format!("{}-wal", db.display()));
    assert!(wal.exists());
    let (main_before, wal_before) = (std::fs::read(&db).unwrap(), std::fs::read(&wal).unwrap());
    let r = scan(&f.roots, NAME).unwrap();
    // The row only the WAL holds is seen: the connection is not immutable.
    assert!(r.database.values_with_name >= 2);
    assert_eq!(std::fs::read(&db).unwrap(), main_before);
    assert_eq!(std::fs::read(&wal).unwrap(), wal_before);
    drop(live);
}

#[test]
fn a_link_out_of_the_roots_is_not_followed() {
    let f = fixture();
    let outside = f.dir.path().join("outside");
    write(&outside.join("secret.txt"), NAME.as_bytes());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, f.roots.vault.join("Notebooks/link")).unwrap();
        std::os::unix::fs::symlink(
            outside.join("secret.txt"),
            f.roots.vault.join("Notebooks/file-link"),
        )
        .unwrap();
        let r = scan(&f.roots, NAME).unwrap();
        assert_eq!(r.place(Place::Notes).links_not_followed, 2);
        let clean = scan(&f.roots, "no such name").unwrap();
        assert_eq!(clean.total_hits(), 0);
        // The same count with and without the links: nothing came through them.
        let without = {
            std::fs::remove_file(f.roots.vault.join("Notebooks/link")).unwrap();
            std::fs::remove_file(f.roots.vault.join("Notebooks/file-link")).unwrap();
            scan(&f.roots, NAME).unwrap()
        };
        assert_eq!(r.total_hits(), without.total_hits());
    }
}

#[test]
fn a_backup_is_skipped_and_counted() {
    let f = fixture();
    write(
        &f.roots
            .vault
            .join("_data/backups/hq-backup-20260101T000000Z.hqbak"),
        &[b"HQBACKUP".as_slice(), NAME.as_bytes()].concat(),
    );
    let r = scan(&f.roots, NAME).unwrap();
    assert_eq!(r.backup_files_skipped, 1);
    assert_eq!(r.place(Place::VaultOther).hits(), 0);
}

#[test]
fn a_file_only_named_like_a_backup_is_read() {
    let f = fixture();
    write(
        &f.roots
            .vault
            .join("_data/backups/hq-backup-20260101T000000Z.hqbak"),
        NAME.as_bytes(),
    );
    let r = scan(&f.roots, NAME).unwrap();
    assert_eq!(r.backup_files_skipped, 0);
    assert_eq!(r.place(Place::VaultOther).text_matches, 1);
}

#[test]
fn a_match_across_the_read_boundary_is_found_and_a_missing_root_is_empty() {
    let f = fixture();
    let mut big = vec![b'a'; 64 * 1024 - 3];
    big.extend_from_slice(NAME.as_bytes());
    big.extend(vec![b'b'; 70_000]);
    write(&f.roots.vault.join("big.txt"), &big);
    let mut roots = f.roots.clone();
    roots.log_dirs.push(f.dir.path().join("does-not-exist"));
    let r = scan(&roots, NAME).unwrap();
    assert_eq!(r.place(Place::VaultOther).text_matches, 1);
}

#[test]
fn the_json_spelling_is_counted() {
    let f = fixture();
    write(
        &f.roots.vault.join("_threads/j.jsonl"),
        br#"{"m":"say \"Zyxqv \\ Plum\" now"}"#,
    );
    let r = scan(&f.roots, "Zyxqv \\ Plum").unwrap();
    assert_eq!(r.place(Place::Threads).text_matches, 1);
}

#[test]
fn a_wal_with_data_and_no_shm_is_skipped_not_replayed() {
    let f = fixture();
    let db = f.roots.database.clone().unwrap();
    let live = rusqlite::Connection::open(&db).unwrap();
    live.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    live.execute(
        "INSERT INTO chat_threads (thread_id, title, created_at, updated_at) VALUES ('t3', ?1, '2026-01-01', '2026-01-01')",
        [NAME],
    )
    .unwrap();
    let copy = f.dir.path().join("copy");
    std::fs::create_dir_all(copy.join("_data")).unwrap();
    std::fs::copy(&db, copy.join("_data/vault.db")).unwrap();
    std::fs::copy(
        format!("{}-wal", db.display()),
        copy.join("_data/vault.db-wal"),
    )
    .unwrap();
    drop(live);
    let roots = hq_rights::Roots {
        vault: copy.clone(),
        database: Some(copy.join("_data/vault.db")),
        hq_home: None,
        log_dirs: vec![],
    };
    let before = hash_tree(&copy);
    let r = scan(&roots, NAME).unwrap();
    assert!(r.database.skipped_unreplayed_wal);
    // The name is still found in the WAL's raw bytes.
    assert!(r.place(Place::Database).binary_matches >= 1);
    assert_eq!(before, hash_tree(&copy));
}

#[test]
fn reports_and_errors_carry_no_name() {
    let f = fixture();
    let r = scan(&f.roots, NAME).unwrap();
    let needle = hq_rights::Needle::new(NAME).unwrap();
    // A database file that is not a database gives an error: it must not quote the path or name.
    let bad = f.dir.path().join(format!("{NAME}.db"));
    write(
        &bad,
        b"not a database at all, but it mentions Zyxqv Plumtree",
    );
    let mut roots = f.roots.clone();
    roots.database = Some(bad);
    let err = scan(&roots, NAME).unwrap_err();
    let empty = scan(&f.roots, "  ").unwrap_err();
    let shown = [
        format!("{r:?}"),
        serde_json::to_string(&r).unwrap(),
        format!("{needle:?}"),
        format!("{err:?} {err}"),
        format!("{empty:?} {empty}"),
    ]
    .join("\n")
    .to_lowercase();
    for part in ["zyxqv", "plumtree", "tmp", "vault.db"] {
        assert!(!shown.contains(part), "{part}");
    }
}

#[test]
fn a_name_under_three_characters_is_refused() {
    let f = fixture();
    for short in ["a", "ab", " ab "] {
        assert!(scan(&f.roots, short).is_err(), "{short}");
    }
    assert!(scan(&f.roots, "abc").is_ok());
}

#[test]
fn utf16_url_and_slug_spellings_are_found() {
    let f = fixture();
    let units: Vec<u16> = NAME.encode_utf16().collect();
    let le: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    let be: Vec<u8> = units.iter().flat_map(|u| u.to_be_bytes()).collect();
    write(&f.roots.vault.join("Exports/le.txt"), &le);
    write(&f.roots.vault.join("Exports/be.txt"), &be);
    write(
        &f.roots.vault.join("_system/outputs/url.log"),
        b"GET /find?q=Zyxqv%20Plumtree and q=zyxqv+plumtree",
    );
    write(&f.roots.vault.join("Notebooks/zyxqv_plumtree.md"), b"x");
    let r = scan(&f.roots, NAME).unwrap();
    let ex = r.place(Place::Exports);
    assert_eq!(ex.binary_files_with_name, 2, "{ex:?}");
    assert_eq!(ex.text_files_with_name, 1, "{ex:?}");
    assert_eq!(r.place(Place::Notes).names_with_name, 2);
    assert_eq!(r.place(Place::Graph).names_with_name, 1);
}

#[test]
fn overlapping_roots_count_a_name_and_a_file_once() {
    let f = fixture();
    write(
        &f.roots.vault.join(format!("_system/{NAME}.md")),
        NAME.as_bytes(),
    );
    let base = scan(&f.roots, NAME).unwrap();
    let mut roots = f.roots.clone();
    // The home folder holds the vault and the log folder, and a log folder sits inside the vault.
    roots.hq_home = Some(f.dir.path().to_path_buf());
    roots.log_dirs = vec![f.roots.vault.join("_system"), f.dir.path().join("logs")];
    let r = scan(&roots, NAME).unwrap();
    assert_eq!(r.total_hits(), base.total_hits());
    assert!(r.complete());
}
