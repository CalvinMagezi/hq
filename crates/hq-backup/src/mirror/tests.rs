use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use tempfile::TempDir;

use super::*;
use crate::DB_RELATIVE;

struct Hub {
    _dir: TempDir,
    vault: PathBuf,
    db: Connection,
    source: Source,
}

impl Hub {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let vault = dir.path().join("vault");
        fs::create_dir_all(vault.join("_data")).unwrap();
        fs::create_dir_all(vault.join("Notebooks")).unwrap();
        let path = vault.join(DB_RELATIVE);
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
             CREATE TABLE t(id INTEGER PRIMARY KEY, body TEXT);",
        )
        .unwrap();
        let source = Source::new(&vault, &path);
        Self {
            _dir: dir,
            vault,
            db,
            source,
        }
    }

    fn row(&self, body: &str) {
        self.db
            .execute("INSERT INTO t(body) VALUES (?1)", [body])
            .unwrap();
    }

    fn note(&self, path: &str, body: &[u8]) {
        let path = self.vault.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
}

struct Synced {
    rounds: usize,
    bytes: usize,
    last: Outcome,
}

/// Asks until the standby stops being told there is more.
fn sync(hub: &mut Hub, standby: &mut Standby) -> Synced {
    let (mut rounds, mut bytes, mut manifest) = (0, 0, false);
    loop {
        let answer = hub
            .source
            .answer(&standby.request("standby", manifest), 1_000);
        bytes += answer.bytes.len();
        rounds += 1;
        assert!(rounds < 50, "the copy never settled");
        match standby.accept(&answer.bytes, 1_000).unwrap() {
            Outcome::More => manifest = false,
            Outcome::NeedManifest => manifest = true,
            last => {
                return Synced {
                    rounds,
                    bytes,
                    last,
                };
            }
        }
    }
}

fn rows(vault: &Path) -> Vec<String> {
    // Opened on a copy of the copy, so that reading leaves no log beside it.
    let dir = TempDir::new().unwrap();
    let at = dir.path().join("vault.db");
    fs::copy(vault.join(DB_RELATIVE), &at).unwrap();
    let db = Connection::open(at).unwrap();
    let check: String = db
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    let mut statement = db.prepare("SELECT body FROM t ORDER BY id").unwrap();
    statement
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_first_sync_copies_notes_folders_and_the_database_with_what_is_still_in_its_log() {
    let mut hub = Hub::new();
    hub.row("first");
    hub.note("Notebooks/a.md", b"hello");
    hub.note("Notebooks/empty.md", b"");
    fs::create_dir_all(hub.vault.join("_mailboxes/relay")).unwrap();
    hub.note("_logs/hq.log", b"not copied");
    let dir = TempDir::new().unwrap();
    let mut standby = Standby::open(dir.path()).unwrap();

    assert_eq!(sync(&mut hub, &mut standby).last, Outcome::Updated);

    let copy = standby.vault();
    assert_eq!(fs::read(copy.join("Notebooks/a.md")).unwrap(), b"hello");
    assert_eq!(fs::read(copy.join("Notebooks/empty.md")).unwrap(), b"");
    assert!(copy.join("_mailboxes/relay").is_dir());
    assert!(!copy.join("_logs").exists());
    assert_eq!(rows(&copy), ["first"]);
    assert_eq!(as_of_ms(dir.path()), Some(1_000));
}

#[test]
fn an_idle_hub_says_so_and_a_change_sends_only_the_change() {
    let mut hub = Hub::new();
    // Text that does not compress away, so the sizes below mean something.
    let noise: String = (0..20_000u32)
        .map(|i| blake3::hash(&i.to_le_bytes()).to_hex().to_string())
        .collect();
    hub.row(&noise);
    hub.note("Notebooks/big.md", noise.as_bytes());
    let dir = TempDir::new().unwrap();
    let mut standby = Standby::open(dir.path()).unwrap();
    let first = sync(&mut hub, &mut standby);
    assert!(first.bytes > 1_000_000, "{}", first.bytes);

    let idle = sync(&mut hub, &mut standby);
    assert_eq!(idle.last, Outcome::UpToDate);
    assert!(idle.bytes < 100, "{}", idle.bytes);

    hub.row("small");
    let next = sync(&mut hub, &mut standby);
    assert_eq!(next.last, Outcome::Updated);
    assert!(next.bytes < 60_000, "{}", next.bytes);
    assert_eq!(rows(&standby.vault())[1], "small");
}

#[test]
fn files_that_shrink_grow_move_and_go_are_followed() {
    let mut hub = Hub::new();
    let long = vec![7u8; CHUNK * 3 + 100];
    hub.note("Notebooks/shrinks.md", &long);
    hub.note("Notebooks/grows.md", &long[..CHUNK + 1]);
    hub.note("Notebooks/goes.md", b"bye");
    hub.note("Notebooks/was-a-folder/inside.md", b"x");
    hub.note("Notebooks/was-a-file", b"x");
    let dir = TempDir::new().unwrap();
    let mut standby = Standby::open(dir.path()).unwrap();
    sync(&mut hub, &mut standby);

    hub.note("Notebooks/shrinks.md", &long[..CHUNK * 2]);
    hub.note("Notebooks/grows.md", &long);
    fs::remove_file(hub.vault.join("Notebooks/goes.md")).unwrap();
    fs::remove_dir_all(hub.vault.join("Notebooks/was-a-folder")).unwrap();
    hub.note("Notebooks/was-a-folder", b"now a file");
    fs::remove_file(hub.vault.join("Notebooks/was-a-file")).unwrap();
    hub.note("Notebooks/was-a-file/inside.md", b"now a folder");
    sync(&mut hub, &mut standby);

    let copy = standby.vault().join("Notebooks");
    assert_eq!(
        fs::read(copy.join("shrinks.md")).unwrap(),
        &long[..CHUNK * 2]
    );
    assert_eq!(fs::read(copy.join("grows.md")).unwrap(), long);
    assert!(!copy.join("goes.md").exists());
    assert_eq!(fs::read(copy.join("was-a-folder")).unwrap(), b"now a file");
    assert_eq!(
        fs::read(copy.join("was-a-file/inside.md")).unwrap(),
        b"now a folder"
    );
}

#[test]
fn a_change_too_big_for_one_round_leaves_the_old_copy_until_all_of_it_has_come() {
    let mut hub = Hub::new();
    hub.row("old");
    hub.note("Notebooks/a.md", b"old");
    let dir = TempDir::new().unwrap();
    let mut standby = Standby::open(dir.path()).unwrap();
    sync(&mut hub, &mut standby);

    hub.row("new");
    hub.note("Notebooks/a.md", b"new");
    hub.note("Notebooks/big.bin", &vec![1u8; ROUND_BYTES * 2]);
    let first = hub.source.answer(&standby.request("standby", false), 2_000);
    assert_eq!(standby.accept(&first.bytes, 2_000).unwrap(), Outcome::More);
    assert_eq!(
        fs::read(standby.vault().join("Notebooks/a.md")).unwrap(),
        b"old"
    );
    assert_eq!(rows(&standby.vault()), ["old"]);
    assert_eq!(as_of_ms(dir.path()), Some(1_000));

    // The standby restarts, and the hub changes again before the rest is asked for.
    drop(standby);
    let mut standby = Standby::open(dir.path()).unwrap();
    hub.row("newer");
    let rest = sync(&mut hub, &mut standby);
    assert!(rest.rounds >= 2);
    assert_eq!(rows(&standby.vault()), ["old", "new", "newer"]);
    assert_eq!(
        fs::read(standby.vault().join("Notebooks/big.bin")).unwrap(),
        vec![1u8; ROUND_BYTES * 2]
    );
}

#[test]
fn a_hub_knows_the_rounds_arrive_even_when_its_database_never_rests() {
    let mut hub = Hub::new();
    hub.row("one");
    let dir = TempDir::new().unwrap();
    let mut standby = Standby::open(dir.path()).unwrap();

    let first = hub.source.answer(&standby.request("standby", false), 5);
    assert_eq!(first.current_ms, None);
    standby.accept(&first.bytes, 6).unwrap();
    hub.row("two");
    let next = hub.source.answer(&standby.request("standby", false), 65);
    assert_eq!(next.current_ms, Some(5));
    assert_eq!(next.device, "standby");
}

#[test]
fn a_hub_that_restarted_asks_for_the_manifest_and_carries_on() {
    let mut hub = Hub::new();
    hub.row("one");
    let dir = TempDir::new().unwrap();
    let mut standby = Standby::open(dir.path()).unwrap();
    sync(&mut hub, &mut standby);

    hub.source = Source::new(&hub.vault, &hub.vault.join(DB_RELATIVE));
    hub.row("two");
    let after = sync(&mut hub, &mut standby);
    assert_eq!(after.rounds, 2);
    assert_eq!(rows(&standby.vault()), ["one", "two"]);
}

#[test]
fn a_reply_that_reaches_outside_the_copy_or_was_altered_is_refused() {
    let dir = TempDir::new().unwrap();
    let mut standby = Standby::open(&dir.path().join("copy")).unwrap();
    let base = Manifest::default().id();
    for path in ["../out", "/etc/out", "a/../../out", "a//b", ""] {
        let delta = Delta {
            base: base.clone(),
            complete: true,
            changes: vec![Change {
                path: path.into(),
                size: 0,
                chunks: Vec::new(),
            }],
            ..Delta::default()
        };
        let reply = encode(
            &Reply::Round {
                delta,
                carried: None,
            },
            &[],
        );
        assert!(standby.accept(&reply, 0).is_err(), "{path:?}");
    }
    assert!(!dir.path().join("out").exists());

    let delta = Delta {
        base,
        complete: true,
        changes: vec![Change {
            path: "a".into(),
            size: 3,
            chunks: vec![(0, HexHash(chunk_hash(b"abc")))],
        }],
        ..Delta::default()
    };
    let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut zip, b"abd").unwrap();
    let reply = encode(
        &Reply::Round {
            delta,
            carried: None,
        },
        &zip.finish().unwrap(),
    );
    assert!(standby.accept(&reply, 0).is_err());
    assert!(!standby.vault().join("a").exists());
}

#[test]
fn a_take_over_gets_the_whole_copy_and_nothing_before_there_is_one() {
    let mut hub = Hub::new();
    hub.row("first");
    hub.note("Notebooks/a.md", b"a note");
    let dir = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let into = out.path().join("vault");
    copy_of(dir.path(), "hub-one").unwrap();
    assert!(export(dir.path(), &into).is_err(), "nothing has arrived");
    assert!(!into.exists());

    let mut standby = Standby::open(dir.path()).unwrap();
    sync(&mut hub, &mut standby);
    assert_eq!(export(dir.path(), &into).unwrap(), 1_000);
    assert_eq!(rows(&into), ["first"]);
    assert_eq!(fs::read(into.join("Notebooks/a.md")).unwrap(), b"a note");
    assert!(
        export(dir.path(), &into).is_err(),
        "nothing is written over"
    );
}

#[test]
fn a_copy_of_another_hub_does_not_count_until_this_one_has_sent_it() {
    let mut hub = Hub::new();
    hub.row("theirs");
    let dir = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    copy_of(dir.path(), "hub-one").unwrap();
    let mut standby = Standby::open(dir.path()).unwrap();
    sync(&mut hub, &mut standby);
    drop(standby);
    copy_of(dir.path(), "hub-one").unwrap();
    assert!(
        as_of_ms(dir.path()).is_some(),
        "the same hub changes nothing"
    );

    copy_of(dir.path(), "hub-two").unwrap();
    assert_eq!(hub_of(dir.path()).as_deref(), Some("hub-two"));
    assert!(export(dir.path(), &out.path().join("vault")).is_err());
}

#[test]
fn a_copy_that_was_changed_on_this_disk_is_not_taken_over() {
    let mut hub = Hub::new();
    hub.note("Notebooks/a.md", b"a note");
    let dir = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let into = out.path().join("vault");
    let mut standby = Standby::open(dir.path()).unwrap();
    sync(&mut hub, &mut standby);
    fs::write(standby.vault().join("Notebooks/a.md"), b"A note").unwrap();
    assert!(export(dir.path(), &into).is_err());
    assert!(!into.exists(), "nothing half made is left");
}

#[test]
fn the_text_beside_the_files_is_kept_follows_changes_and_goes_with_the_hub() {
    let mut hub = Hub::new();
    let dir = TempDir::new().unwrap();
    let copy = dir.path().join("copy");
    copy_of(&copy, "hub-one").unwrap();
    let mut standby = Standby::open(&copy).unwrap();
    hub.note("Notebooks/a.md", b"a");
    hub.source.carry(Some("first".into()));
    sync(&mut hub, &mut standby);
    assert_eq!(carried(&copy).as_deref(), Some("first"));

    // Only the text changed: nothing differs in the files, and it still arrives.
    hub.source.carry(Some("second".into()));
    assert_eq!(sync(&mut hub, &mut standby).last, Outcome::UpToDate);
    assert_eq!(carried(&copy).as_deref(), Some("second"));

    // A hub that sends none leaves what is held.
    hub.source.carry(None);
    sync(&mut hub, &mut standby);
    assert_eq!(carried(&copy).as_deref(), Some("second"));

    copy_of(&copy, "hub-two").unwrap();
    assert_eq!(carried(&copy), None);
}
