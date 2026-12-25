//! Opening the Lockbox after a stop, letting somebody use an item, and switching an item on are the
//! owner's alone. No tool a model can call, no MCP path and no agent code names what does it, and
//! only the files listed here put a value on a request. A later change that wants more has to edit
//! this list first and say why in review.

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

fn is_test(path: &Path) -> bool {
    let p = path.to_string_lossy();
    p.contains("/tests/") || p.ends_with("tests.rs")
}

/// Files outside `hq-lockbox` that name the Lockbox, with their text.
fn users() -> Vec<(String, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for krate in std::fs::read_dir(&crates).unwrap().flatten() {
        let src = krate.path().join("src");
        if src.is_dir() && krate.file_name() != "hq-lockbox" {
            rust_files(&src, &mut files);
        }
    }
    files
        .into_iter()
        .filter(|p| !is_test(p))
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            let name = p.strip_prefix(&crates).unwrap().display().to_string();
            (name, text)
        })
        .filter(|(_, t)| t.contains("hq_lockbox"))
        .collect()
}

#[test]
fn only_the_owners_doors_open_allow_or_switch_on() {
    const DOORS: &[&str] = &[
        "hq-web/src/lockbox_api.rs",
        "hq-cli/src/commands/lockbox.rs",
    ];
    let found: Vec<_> = users()
        .into_iter()
        .filter(|(p, t)| {
            !DOORS.contains(&p.as_str())
                && [".unfreeze(", ".allow(", ".set_on("]
                    .iter()
                    .any(|w| t.contains(w))
        })
        .map(|(p, _)| p)
        .collect();
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn values_are_opened_only_where_they_are_put_on_a_request() {
    const SENDERS: &[&str] = &[
        "hq-tools/src/google/mod.rs",
        "hq-tools/src/google/sign_in.rs",
        "hq-tools/src/lockbox.rs",
        "hq-tools-web/src/remote_mcp.rs",
    ];
    let mut found: Vec<_> = users()
        .into_iter()
        .filter(|(_, t)| t.contains("Access::"))
        .map(|(p, _)| p)
        .collect();
    found.sort();
    let mut expected = SENDERS.to_vec();
    expected.sort();
    assert_eq!(found, expected);
}

/// Signing in puts something in the Lockbox and turns it on, so only the owner's screen begins it.
#[test]
fn only_the_owners_screen_signs_in_to_google() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    let mut found: Vec<_> = files
        .iter()
        .filter(|p| !is_test(p))
        .filter(|p| std::fs::read_to_string(p).is_ok_and(|t| t.contains("google::sign_in::{")))
        .map(|p| p.strip_prefix(&crates).unwrap().display().to_string())
        .collect();
    found.sort();
    assert_eq!(found, ["hq-web/src/google_connect_api.rs"]);
}

#[test]
fn no_tool_or_agent_names_the_owners_screen() {
    for (path, text) in users() {
        let owner_side = path.starts_with("hq-web/") || path.starts_with("hq-cli/");
        assert!(
            owner_side || !(text.contains("api/lockbox") || text.contains("lockbox_api")),
            "{path}"
        );
    }
}
