//! Making a key that lets another app read notes is the owner's alone. No tool a model can call,
//! no MCP path and no agent code names what does it.

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn only_the_web_server_makes_a_notes_key() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    let naming: Vec<String> = files
        .iter()
        .filter(|p| {
            let text = std::fs::read_to_string(p).unwrap();
            ["api/app-keys", "app_notes::create"]
                .iter()
                .any(|w| text.contains(w))
        })
        .map(|p| p.strip_prefix(&crates).unwrap().display().to_string())
        .filter(|p| !p.starts_with("hq-web/") && !p.starts_with("hq-db/"))
        .collect();
    assert!(naming.is_empty(), "{naming:?}");
}
