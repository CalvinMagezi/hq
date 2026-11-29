//! A backup phrase is a key, so an archive made with its key file opens with the words. These live
//! in the crate because the phrase functions are not public until the cost is settled.

use std::fs;
use std::path::Path;

use crate::{
    Argon2Cost, BackupError, BackupOptions, RestoreOptions, Secret, create, generate_phrase,
    restore,
};

const COST: Argon2Cost = Argon2Cost {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
};

fn vault(dir: &Path) -> std::path::PathBuf {
    let vault = dir.join("vault");
    fs::create_dir_all(vault.join("Notebooks")).unwrap();
    fs::write(vault.join("Notebooks/plan.md"), "# Plan\n\nBody.\n").unwrap();
    fs::create_dir_all(vault.join("_data")).unwrap();
    drop(hq_db::Database::open(&vault.join("_data/vault.db")).unwrap());
    vault
}

fn make(dir: &Path, vault: &Path, secret: &Secret) -> std::path::PathBuf {
    let out = dir.join("a.hqbak");
    create(&BackupOptions {
        vault,
        db: &vault.join("_data/vault.db"),
        config_file: None,
        out: &out,
        secret,
        hq_version: "test",
        cost: COST,
        verify: true,
    })
    .unwrap();
    out
}

fn restore_into(archive: &Path, into: &Path, secret: &Secret) -> Result<(), BackupError> {
    restore(&RestoreOptions {
        archive,
        into,
        secret,
        config_out: None,
        reindex: false,
        max_bytes: None,
    })
    .map(|_| ())
}

#[test]
fn the_words_open_what_their_key_file_sealed() {
    let dir = tempfile::tempdir().unwrap();
    let vault = vault(dir.path());
    let phrase = generate_phrase().unwrap();
    let key_path = dir.path().join("backup.key");
    Secret::write_phrase_key_file(&phrase, &key_path).unwrap();
    let archive = make(dir.path(), &vault, &Secret::key_file(&key_path).unwrap());

    let target = dir.path().join("restored");
    // Spelled differently on purpose: capitals, hyphens and extra spaces.
    let typed = format!("  {}  ", phrase.to_uppercase().replace(' ', " - "));
    restore_into(&archive, &target, &Secret::from_phrase(&typed).unwrap()).unwrap();
    assert_eq!(
        fs::read_to_string(target.join("Notebooks/plan.md")).unwrap(),
        "# Plan\n\nBody.\n"
    );
    assert!(target.join("_data/vault.db").is_file());
}

#[test]
fn a_wrong_phrase_is_decrypt_and_never_opens() {
    let dir = tempfile::tempdir().unwrap();
    let vault = vault(dir.path());
    let right = generate_phrase().unwrap();
    let wrong = generate_phrase().unwrap();
    let key_path = dir.path().join("backup.key");
    Secret::write_phrase_key_file(&right, &key_path).unwrap();
    let archive = make(dir.path(), &vault, &Secret::key_file(&key_path).unwrap());

    let target = dir.path().join("restored");
    let err = restore_into(&archive, &target, &Secret::from_phrase(&wrong).unwrap()).unwrap_err();
    assert!(matches!(err, BackupError::Decrypt), "{err:?}");
    assert!(!target.exists());
}

#[test]
fn the_key_file_holds_the_key_and_not_the_words() {
    let dir = tempfile::tempdir().unwrap();
    let phrase = generate_phrase().unwrap();
    let path = dir.path().join("backup.key");
    Secret::write_phrase_key_file(&phrase, &path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.trim().len(), 64);
    assert!(text.trim().chars().all(|c| c.is_ascii_hexdigit()));
    assert!(!text.contains(&*phrase));
    // It refuses to replace a file, and a bad phrase writes nothing.
    assert!(Secret::write_phrase_key_file(&phrase, &path).is_err());
    let other = dir.path().join("other.key");
    assert!(Secret::write_phrase_key_file("not a real phrase", &other).is_err());
    assert!(!other.exists());
}
