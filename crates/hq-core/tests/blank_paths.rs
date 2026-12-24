//! A blank path in the environment never means the folder HQ was started in. One test, because it changes the
//! environment of its whole process.

use hq_core::config::HqConfig;

#[test]
fn a_blank_path_is_no_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    let vault = dir.path().join("vault");
    // SAFETY: the only test in this process, and nothing has started a thread.
    unsafe {
        std::env::set_var("HQ_VAULT_PATH", "");
        std::env::set_var("HQ_CONFIG_PATH", "");
    }

    std::fs::write(&path, format!("vault_path: {}\n", vault.display())).unwrap();
    let config = HqConfig::load_from_path(&path).unwrap();
    assert_eq!(config.vault_path, vault, "the file's own path stands");

    std::fs::write(&path, "vault_path: \"\"\n").unwrap();
    let config = HqConfig::load_from_path(&path).unwrap();
    assert_eq!(config.vault_path, HqConfig::default().vault_path);
    assert!(config.vault_path.is_absolute());

    let file = HqConfig::config_file_path();
    assert_eq!(file, HqConfig::hq_dir().join("config.yaml"));
    assert!(HqConfig::config_read_path().is_absolute());
}
