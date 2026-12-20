//! `HqConfig::load_cached` answers from memory until the file, the path or the environment moves.
//! Its own test binary: it points `HQ_CONFIG_PATH` at a file of its own, and nothing else here
//! may change the process environment while it runs.

use hq_core::config::HqConfig;
use std::time::{Duration, SystemTime};

/// Writes the file and stamps it `secs` seconds before `NOW`, the same instant on every call, so
/// two writes with the same `secs` carry the same stamp.
fn write_aged(path: &std::path::Path, text: &str, secs: u64) {
    static NOW: std::sync::OnceLock<SystemTime> = std::sync::OnceLock::new();
    let now = *NOW.get_or_init(SystemTime::now);
    std::fs::write(path, text).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(now - Duration::from_secs(secs)).unwrap();
}

#[test]
fn a_settled_file_is_parsed_once_and_a_changed_one_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    // SAFETY: this binary has the one test, so nothing else reads the environment meanwhile.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", &path) };

    write_aged(&path, "http_referer: https://one.example\n", 600);
    assert_eq!(
        HqConfig::load_cached().unwrap().http_referer.as_deref(),
        Some("https://one.example")
    );

    // Same size, same stamp: the file is not read again, so the old answer stands.
    write_aged(&path, "http_referer: https://two.example\n", 600);
    let again = HqConfig::load_cached().unwrap().http_referer;
    assert_eq!(
        again.as_deref(),
        Some("https://one.example"),
        "served from the copy"
    );

    // A newer stamp is a change.
    write_aged(&path, "http_referer: https://two.example\n", 300);
    assert_eq!(
        HqConfig::load_cached().unwrap().http_referer.as_deref(),
        Some("https://two.example")
    );

    // A file that no longer parses leaves the last good copy in force.
    write_aged(&path, "http_referer: [unclosed\n", 100);
    assert_eq!(
        HqConfig::load_cached().unwrap().http_referer.as_deref(),
        Some("https://two.example")
    );

    // A file written this second is never served from the copy.
    std::fs::write(&path, "http_referer: https://three.example\n").unwrap();
    assert_eq!(
        HqConfig::load_cached().unwrap().http_referer.as_deref(),
        Some("https://three.example")
    );
    std::fs::write(&path, "http_referer: https://four.example\n").unwrap();
    assert_eq!(
        HqConfig::load_cached().unwrap().http_referer.as_deref(),
        Some("https://four.example")
    );

    // The environment is part of the answer.
    write_aged(&path, "http_referer: https://four.example\n", 60);
    HqConfig::forget_cached();
    let before = HqConfig::load_cached().unwrap().openrouter_api_key;
    unsafe { std::env::set_var("HQ_OPENROUTER_API_KEY", "sk-test-cache") };
    let after = HqConfig::load_cached().unwrap().openrouter_api_key;
    unsafe { std::env::remove_var("HQ_OPENROUTER_API_KEY") };
    assert_ne!(before, after);
    assert_eq!(after.as_deref(), Some("sk-test-cache"));
}
