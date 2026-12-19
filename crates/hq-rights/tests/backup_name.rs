//! The backup-name rule in `src/backup_name.rs` is a copy of the one in `hq-backup`, which is a
//! dev-dependency here only so this test can hold the copy to it.

use hq_rights::is_backup_name_for_tests as mine;

#[test]
fn the_copy_agrees_with_hq_backup() {
    let mut names: Vec<String> = vec![
        "hq-backup-20260102T030405Z.hqbak.partial",
        "hq-backup-20260102T030405Z.hqbak.sig",
        "hq-backup-2026010T030405Z.hqbak",
        "hq-backup-20260102T0304056.hqbak",
        "hq-backup-abcdefghTijklmnZ.hqbak",
        "hq-backup-20260102t030405z.hqbak",
        "hq-backup-+0260102T030405Z.hqbak",
        "hq-backup-2026010２T030405Z.hqbak",
        "backup-20260102T030405Z.hqbak",
        "HQ-BACKUP-20260102T030405Z.hqbak",
        "hq-backup-20260102T030405Z.hqbak\n",
        "hq-backup-.hqbak",
        "notes.md",
        "",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    for y in [
        "0000", "0001", "1900", "2000", "2024", "2026", "2100", "9999",
    ] {
        for mo in 0..=13 {
            for d in [0, 1, 28, 29, 30, 31, 32] {
                for (h, mi, s) in [
                    (0, 0, 0),
                    (23, 59, 59),
                    (23, 59, 60),
                    (23, 59, 61),
                    (24, 0, 0),
                    (0, 60, 0),
                ] {
                    names.push(format!(
                        "hq-backup-{y}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z.hqbak"
                    ));
                }
            }
        }
    }
    let mut accepted = 0;
    for n in &names {
        assert_eq!(mine(n), hq_backup::is_backup_name(n), "{n:?}");
        accepted += usize::from(mine(n));
    }
    assert!(accepted > 100, "only {accepted} names were accepted");
}

#[test]
fn the_magic_is_what_a_real_backup_starts_with() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    std::fs::create_dir_all(vault.join("_data")).unwrap();
    std::fs::write(vault.join("note.md"), "x").unwrap();
    let db = vault.join("_data/vault.db");
    drop(hq_db::Database::open_unshared(&db).unwrap());
    let out = dir.path().join("out.hqbak");
    let secret = hq_backup::Secret::passphrase("correct horse battery staple").unwrap();
    hq_backup::create(&hq_backup::BackupOptions {
        vault: &vault,
        db: &db,
        config_file: None,
        out: &out,
        secret: &secret,
        hq_version: "test",
        cost: hq_backup::Argon2Cost {
            memory_kib: 64,
            passes: 1,
            lanes: 1,
        },
        verify: false,
    })
    .unwrap();
    let head = std::fs::read(&out).unwrap();
    assert_eq!(&head[..8], &hq_rights::BACKUP_MAGIC_FOR_TESTS);
}
