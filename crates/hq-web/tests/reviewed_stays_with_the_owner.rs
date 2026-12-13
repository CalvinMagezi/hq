//! The owner's "I checked this, it is safe" action (`POST /api/chat/threads/{id}/reviewed`,
//! `crates/hq-web/src/chat_reviewed_api.rs`) is the only thing that writes the reviewed marker on a
//! reply. No tool a model can call, no MCP path and no agent code names the writer or the marker's
//! key. Same idea as `approval_rules_stay_with_the_owner.rs`: a later change that wants a tool to
//! clear taint has to delete this guard first and say why in review.

use std::path::{Path, PathBuf};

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

fn files_of(name: &str) -> Vec<(PathBuf, String)> {
    let mut paths = Vec::new();
    rust_files(&crate_src(name), &mut paths);
    paths
        .into_iter()
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            (p, text)
        })
        .collect()
}

/// What makes, or addresses, a reviewed mark.
const WRITER_NAMES: &[&str] = &[
    "mark_reviewed",
    "taint_reviewed",
    "chat_reviewed_api",
    "/reviewed",
];

/// The doors a model or a connector can call, and the agent code that runs its turns. None of them
/// may name the writer, the marker's key or the route. (`hq-agent` reads the key through
/// `REPLY_REVIEWED_KEY` in `fold/mod.rs`, the one place, checked below.)
#[test]
fn no_tool_mcp_path_or_agent_code_writes_or_calls_the_reviewed_mark() {
    let mut found = Vec::new();
    for krate in [
        "hq-tools",
        "hq-tools-web",
        "hq-tools-coding",
        "hq-tools-office",
        "hq-tool-api",
        "hq-mcp",
        "hq-agent",
        "hq-relay",
        "hq-daemon",
    ] {
        for (path, text) in files_of(krate) {
            for line in text.lines() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                if WRITER_NAMES.iter().any(|n| line.contains(n)) {
                    found.push(format!("{}: {}", path.display(), line.trim()));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "something reaches the reviewed mark: {found:?}"
    );
}

#[test]
fn inside_hq_web_only_the_route_file_and_the_router_name_the_writer() {
    for (path, text) in files_of("hq-web") {
        let file = path.file_name().unwrap().to_string_lossy().to_string();
        if file == "chat_reviewed_api.rs" || file == "router.rs" || file == "lib.rs" {
            continue;
        }
        for line in text.lines() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            assert!(
                !line.contains("mark_reviewed") && !line.contains("chat_reviewed_api"),
                "{} names the reviewed writer: {}",
                path.display(),
                line.trim()
            );
        }
    }
}

#[test]
fn the_only_reader_in_the_agent_is_the_fold_view() {
    let reads: Vec<_> = files_of("hq-agent")
        .into_iter()
        .filter(|(_, t)| t.contains("REPLY_REVIEWED_KEY"))
        .map(|(p, _)| p)
        .collect();
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert!(reads[0].ends_with("fold/mod.rs"), "{reads:?}");
}
