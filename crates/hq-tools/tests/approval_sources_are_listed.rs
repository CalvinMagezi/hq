//! Every producer that acts on the owner's signed yes is on the one list of permission requests
//! (`hq_db::approval_requests::SOURCES`), and files its cards through it. The list decides which
//! cards "Stop everything" declines and voids, which must be answered in time and which must be
//! signed, so a producer left off it would keep a permission alive after the owner took
//! everything back. This test reads source: a new gate that is not listed fails here.

use std::path::{Path, PathBuf};

/// What reads or spends a signed approval.
const GATES: &[&str] = &[
    "value_items::approval_gate(",
    "value_items::is_signed_approval(",
    "value_items::consume_approval(",
];
const CRATES: &[&str] = &[
    "hq-agent",
    "hq-cli",
    "hq-daemon",
    "hq-mcp",
    "hq-relay",
    "hq-tools",
    "hq-tools-coding",
    "hq-tools-office",
    "hq-tools-web",
    "hq-web",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" && !name.ends_with("_tests") {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            out.push(path);
        }
    }
}

/// The files that act on an approval, with their production text.
fn gated_files() -> Vec<(PathBuf, String)> {
    let mut paths = Vec::new();
    for name in CRATES {
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(name)
            .join("src");
        rust_files(&src, &mut paths);
    }
    paths
        .into_iter()
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            // An inline test module sits at the end of its file.
            let end = text.find("\nmod tests {").unwrap_or(text.len());
            let text = text[..end].to_string();
            GATES.iter().any(|g| text.contains(g)).then_some((p, text))
        })
        .collect()
}

#[test]
fn every_producer_that_reads_a_signed_yes_is_a_listed_source() {
    let files = gated_files();
    assert!(files.len() >= 9, "the scan found only {}", files.len());
    for (path, text) in files {
        let listed = text.contains("owner_approvals::SOURCE")
            || hq_db::approval_requests::SOURCES
                .iter()
                .any(|s| text.contains(&format!("\"{s}\"")));
        assert!(
            listed,
            "{} acts on the owner's approval, but its source is not in \
             hq_db::approval_requests::SOURCES",
            path.display()
        );
    }
}

#[test]
fn no_producer_files_a_permission_card_past_the_check_for_a_live_one() {
    for (path, text) in gated_files() {
        assert!(
            !text.contains("value_items::insert("),
            "{} files a card with a raw insert; use hq_db::approval_requests::file, so the same \
             request asked twice at once makes one card",
            path.display()
        );
    }
}
