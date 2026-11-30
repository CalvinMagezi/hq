//! `hq backup phrase` and a restore from the words, through the real binary: a program reads the
//! words from standard output, so nothing else may appear there, and the exit code tells wrong
//! words from every other failure.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

const WRONG_SECRET_EXIT: i32 = 3;

/// Runs `hq` with only a temporary home, vault and config, and the loudest logging.
fn hq(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hq"))
        .env_clear()
        .env("HOME", home)
        .env("HQ_CONFIG_PATH", home.join("config.yaml"))
        .env("HQ_VAULT_PATH", home.join("vault"))
        .env("RUST_LOG", "trace")
        .current_dir(home)
        .args(args)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn private_file(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn the_words_are_the_only_output_and_open_the_backup_they_sealed() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let at = |name: &str| home.join(name).to_string_lossy().into_owned();
    std::fs::create_dir_all(home.join("vault/Notebooks")).unwrap();
    std::fs::write(home.join("vault/Notebooks/a.md"), "hello\n").unwrap();

    std::fs::create_dir_all(home.join("vault/_data")).unwrap();
    drop(hq_db::Database::open(&home.join("vault/_data/vault.db")).unwrap());

    // A config that makes startup warn, so a log line has something to land on.
    std::fs::write(
        home.join("config.yaml"),
        "skills:\n  builtin:\n    off: [not-a-shipped-skill]\n",
    )
    .unwrap();

    let made = hq(home, &["backup", "phrase", "--key-out", &at("b.key")]);
    assert!(made.status.success(), "{}", text(&made.stderr));
    // The warning really was logged, so a clean stdout below means it went elsewhere.
    assert!(text(&made.stderr).contains("not-a-shipped-skill"));
    let out = text(&made.stdout);
    assert_eq!(out.lines().count(), 1, "stdout: {out}");
    assert_eq!(out.split_whitespace().count(), hq_backup::PHRASE_WORDS);

    let created = hq(
        home,
        &[
            "backup",
            "create",
            "--out",
            &at("a.hqbak"),
            "--key-file",
            &at("b.key"),
        ],
    );
    assert!(created.status.success(), "{}", text(&created.stderr));

    private_file(&home.join("words"), &out);
    let restore = |into: &str, words: &str| {
        hq(
            home,
            &[
                "restore",
                &at("a.hqbak"),
                "--into",
                &at(into),
                "--phrase-file",
                &at(words),
                "--no-reindex",
            ],
        )
    };
    let good = restore("good", "words");
    assert!(good.status.success(), "{}", text(&good.stderr));
    let note = std::fs::read_to_string(home.join("good/Notebooks/a.md")).unwrap();
    assert_eq!(note, "hello\n");

    let other = hq(home, &["backup", "phrase", "--key-out", &at("c.key")]);
    private_file(&home.join("wrong"), &text(&other.stdout));
    let wrong = restore("bad", "wrong");
    assert_eq!(
        wrong.status.code(),
        Some(WRONG_SECRET_EXIT),
        "{}",
        text(&wrong.stderr)
    );
    assert!(!home.join("bad").exists());

    private_file(&home.join("short"), "acid\n");
    assert_eq!(restore("bad", "short").status.code(), Some(1));
}
