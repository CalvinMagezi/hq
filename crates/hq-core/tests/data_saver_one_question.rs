//! The data saver must outlive the editions. Every behaviour that saves a phone's data asks
//! `HqConfig::saves_data` (or `sends_slim_prompt`), never `mobile.data_saver` itself, so retiring
//! `profile: mobile` changes one function and no saving is lost on the way. This test fails when
//! code outside `config/profile.rs` reads the switch directly.

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn only_saves_data_reads_the_data_saver_switch() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    assert!(files.len() > 100, "found only {} Rust files", files.len());
    let home = Path::new("hq-core").join("src/config/profile.rs");
    let offenders: Vec<String> = files
        .iter()
        .filter(|f| !f.ends_with(&home) && !f.ends_with("data_saver_one_question.rs"))
        .filter(|f| {
            std::fs::read_to_string(f).is_ok_and(|text| text.contains(".mobile.data_saver"))
        })
        .map(|f| f.display().to_string())
        .collect();
    assert!(
        offenders.is_empty(),
        "ask HqConfig::saves_data() instead of reading mobile.data_saver: {offenders:?}"
    );
}
