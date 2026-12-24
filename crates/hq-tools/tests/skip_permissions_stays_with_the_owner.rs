//! Skip permissions (`docs/security/SKIP_PERMISSIONS.md`) is the owner's own switch. Only their
//! route in `hq-web` (`skip_permissions_api.rs`) turns it on. No tool a model can call, no MCP
//! gateway, no relay and no agent code does. This test reads source and fails if one of them names
//! the writer. A later change that wants anything else to turn it on has to delete this guard
//! first and say why in review.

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

/// Production text of a file: cut at an inline test module.
fn production(text: &str) -> &str {
    text.split("#[cfg(test)]").next().unwrap_or(text)
}

fn is_test_file(p: &Path) -> bool {
    let file = p.file_name().unwrap().to_string_lossy();
    file.ends_with("_tests.rs")
        || file == "tests.rs"
        || p.components().any(|c| c.as_os_str() == "tests")
}

/// A call of the writer, or a write to its table.
fn turns_it_on(text: &str) -> bool {
    [
        "skip_permissions::turn_on",
        "switch::turn_on",
        "INTO skip_permissions ",
    ]
    .iter()
    .any(|w| text.contains(w))
}

#[test]
fn only_the_owners_route_turns_it_on() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut writers = Vec::new();
    for krate in std::fs::read_dir(&crates).unwrap().flatten() {
        let src = krate.path().join("src");
        if !src.is_dir() {
            continue;
        }
        let mut paths = Vec::new();
        rust_files(&src, &mut paths);
        for p in paths.into_iter().filter(|p| !is_test_file(p)) {
            let text = std::fs::read_to_string(&p).unwrap();
            if turns_it_on(production(&text)) {
                writers.push(p.strip_prefix(&crates).unwrap().display().to_string());
            }
        }
    }
    writers.sort();
    assert_eq!(
        writers,
        [
            "hq-db/src/skip_permissions.rs",
            "hq-web/src/skip_permissions_api.rs"
        ]
    );
}

#[test]
fn no_tool_reaches_the_route() {
    let catalogue = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for krate in [
        "hq-tools",
        "hq-tools-web",
        "hq-tools-coding",
        "hq-mcp",
        "hq-relay",
    ] {
        let mut paths = Vec::new();
        rust_files(&catalogue.join(krate).join("src"), &mut paths);
        for p in paths.into_iter().filter(|p| !is_test_file(p)) {
            let text = std::fs::read_to_string(&p).unwrap();
            assert!(
                !production(&text).contains("/api/skip-permissions"),
                "{} names the owner's route",
                p.display()
            );
        }
    }
}
