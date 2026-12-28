//! A reply carrying the reviewed marker is read as clean by the next turn (`hq_agent::fold`,
//! `hq_tools::find`). The "I checked this, it is safe" button that wrote it is gone, so nothing may
//! write it now: a later change that wants to clear taint has to delete this guard first and say why
//! in review.

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "target") {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The marker's key is spelled out once, where `REPLY_REVIEWED_KEY` is defined. Code that reads a
/// mark goes through that name, so any other line with the key in it is a writer.
#[test]
fn only_the_key_definition_spells_the_reviewed_mark() {
    let mut paths = Vec::new();
    rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(".."),
        &mut paths,
    );
    let this = Path::new(file!()).file_name();
    let found: Vec<String> = paths
        .iter()
        .filter(|p| p.file_name() != this)
        .flat_map(|p| {
            std::fs::read_to_string(p)
                .unwrap()
                .lines()
                .filter(|l| !l.trim_start().starts_with("//") && l.contains("taint_reviewed"))
                .map(|l| format!("{}: {}", p.display(), l.trim()))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("pub const REPLY_REVIEWED_KEY"),
        "{found:?}"
    );
}
