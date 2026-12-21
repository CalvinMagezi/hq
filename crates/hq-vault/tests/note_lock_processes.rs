//! Two processes appending to one note must not lose each other's lines.
//!
//! The test starts itself twice as a child process (`worker`). Each child reads the note, waits a
//! moment, then writes it back with one more line, 100 times, taking `lock_note` around the three
//! steps. Without a lock that crosses processes the two children overwrite each other's lines.

use hq_vault::VaultClient;
use std::process::Command;

const ROUNDS: usize = 100;
const NOTE: &str = "Notebooks/Shared.md";

/// The child side. Does nothing unless the parent started it with the vault path in the
/// environment, so a plain `cargo test` run passes over it.
#[test]
fn worker() {
    let Ok(vault_path) = std::env::var("HQ_LOCK_TEST_VAULT") else {
        return;
    };
    let who = std::env::var("HQ_LOCK_TEST_WHO").unwrap_or_default();
    // Binds the vault, which is what makes the lock reach other processes.
    let vault = VaultClient::new(vault_path.into()).unwrap();
    let path = vault.vault_path().join(NOTE);
    for i in 0..ROUNDS {
        let _held = hq_vault::note_lock::lock_note(NOTE);
        let mut text = std::fs::read_to_string(&path).unwrap();
        // Long enough for the other process to read the same old text, if nothing stops it.
        std::thread::sleep(std::time::Duration::from_millis(1));
        text.push_str(&format!("{who} {i}\n"));
        std::fs::write(&path, text).unwrap();
    }
}

#[test]
fn two_processes_appending_to_one_note_lose_nothing() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
    std::fs::write(dir.path().join(NOTE), "").unwrap();

    let me = std::env::current_exe().unwrap();
    let children: Vec<_> = ["a", "b"]
        .into_iter()
        .map(|who| {
            Command::new(&me)
                .args(["--exact", "worker", "--test-threads=1"])
                .env("HQ_LOCK_TEST_VAULT", dir.path())
                .env("HQ_LOCK_TEST_WHO", who)
                .spawn()
                .unwrap()
        })
        .collect();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }

    let text = std::fs::read_to_string(dir.path().join(NOTE)).unwrap();
    assert_eq!(text.lines().count(), 2 * ROUNDS, "lines were lost:\n{text}");
    for who in ["a", "b"] {
        for i in 0..ROUNDS {
            assert!(text.contains(&format!("{who} {i}\n")), "{who} {i} missing");
        }
    }
}
