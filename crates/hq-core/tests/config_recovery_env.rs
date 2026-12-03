//! Its own test binary because it sets a process-wide variable.

use hq_core::config::{HqConfig, recovery::recover_config};

#[test]
fn a_bad_variable_does_not_get_a_sound_file_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(&path, "default_model: current\n").unwrap();
    std::fs::write(
        path.with_extension("yaml.bak-model-switch"),
        "default_model: older\n",
    )
    .unwrap();
    // SAFETY: the only test in this binary, and no other thread reads the environment.
    unsafe { std::env::set_var("HQ_DREAM__ENABLED", "not-a-bool") };
    assert!(HqConfig::load_from_path(&path).is_err());
    assert!(recover_config(&path).unwrap().is_none());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "default_model: current\n"
    );
}
