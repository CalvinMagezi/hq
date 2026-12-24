//! The saved signature (`docs/PDF_FORMS.md`) is written only by the owner's own routes. No tool a
//! model can call saves or removes it, so what HQ stamps on a form is always what the owner drew.
//! This test reads source and fails if a crate that holds tools names a writer. A later change
//! that wants a tool to write the signature has to delete this guard and say why in review.

use std::path::{Path, PathBuf};

const WRITERS: &[&str] = &[
    "save_drawn_signature",
    "remove_drawn_signature",
    "/api/signature",
];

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
fn no_tool_crate_can_save_or_remove_the_signature() {
    let mut files = Vec::new();
    for name in ["hq-tools", "hq-tools-coding", "hq-mcp", "hq-agent"] {
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(name)
            .join("src");
        rust_files(&src, &mut files);
    }
    assert!(files.len() > 100, "the crates were not read");
    for path in files {
        let file = path.file_name().unwrap().to_string_lossy();
        if file == "tests.rs" || file.ends_with("_tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let production = text.split("#[cfg(test)]").next().unwrap_or_default();
        for writer in WRITERS {
            assert!(
                !production.contains(writer),
                "{} names {writer}",
                path.display()
            );
        }
    }
}
