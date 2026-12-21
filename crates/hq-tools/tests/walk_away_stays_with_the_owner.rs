//! Walk-away mode (`docs/security/WALK_AWAY.md`) is the owner's own switch. The one owner-wide
//! charter under `hq_core::walk_away::SCOPE` is made only by the owner's route in `hq-web`
//! (`walk_away_api.rs`). No tool a model can call, no MCP gateway and no agent code creates a
//! charter under that scope. This test reads source and fails if one of them names the scope
//! next to a writer. A later change that wants a tool to start walk-away has to delete this
//! guard first and say why in review.

use std::path::{Path, PathBuf};

/// What makes or widens a charter row.
const WRITERS: &[&str] = &["charters::create", "charters::extend"];

fn crate_src(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(name)
        .join("src")
}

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

#[test]
fn only_the_owners_route_makes_the_walk_away_charter() {
    let mut offenders = Vec::new();
    for krate in [
        "hq-tools",
        "hq-agent",
        "hq-mcp",
        "hq-tool-catalogue",
        "hq-relay",
    ] {
        let mut paths = Vec::new();
        rust_files(&crate_src(krate), &mut paths);
        for p in paths.into_iter().filter(|p| !is_test_file(p)) {
            // The charter tool names the scope only to refuse it (the third test below).
            if p.ends_with("hq-tools/src/charter.rs") || p.ends_with("src/charter.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            let body = production(&text);
            let names_scope = body.contains("walk_away::SCOPE") || body.contains("\"walk-away\"");
            let writes = WRITERS.iter().any(|w| body.contains(w));
            if names_scope && writes {
                offenders.push(p.display().to_string());
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "these files name the walk-away scope beside a charter writer: {offenders:?}"
    );
}

#[test]
fn the_owners_route_is_the_one_writer() {
    let route = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hq-web/src/walk_away_api.rs");
    let text = std::fs::read_to_string(route).unwrap();
    assert!(production(&text).contains("charters::create(db, wa::SCOPE"));
}

#[test]
fn the_charter_tool_refuses_the_walk_away_scope() {
    let text = include_str!("../src/charter.rs");
    assert!(production(text).contains("walk_away::SCOPE"));
    assert!(production(text).contains("bail!"));
}
