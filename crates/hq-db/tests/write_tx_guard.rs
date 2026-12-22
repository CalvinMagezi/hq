//! Guard: a transaction that reads and then writes must take the write lock first.
//!
//! In WAL mode `conn.unchecked_transaction()` is `BEGIN` (deferred). If it reads, and another
//! connection commits before it writes, SQLite refuses the upgrade at once with "database is
//! locked" and `busy_timeout` cannot help (`hq_db::write_tx` explains why). With several helpers
//! writing at the same time this is ordinary, and it already broke the related-tasks index and
//! helper starts under a job card. Use `write_tx::immediate` or `write_tx::atomically`.
//!
//! A deferred transaction is fine when its first statement is a write, or when it only reads and is
//! never committed. Each use below was read and is one of those. A new use fails this test: switch
//! it to `write_tx`, or add it here with the reason it cannot hit the problem. A use that goes away
//! must come off the list too, so the list only shrinks.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// File (relative to the workspace root) to the number of deferred transactions in its non-test
/// code, and why each is safe.
const REVIEWED: &[(&str, usize, &str)] = &[
    (
        "crates/hq-db/src/bridge.rs",
        2,
        "both start with an INSERT or UPDATE",
    ),
    (
        "crates/hq-db/src/mcp_connector.rs",
        1,
        "starts with the UPDATE that claims the token",
    ),
    (
        "crates/hq-db/src/mcp_connector/signed.rs",
        1,
        "starts with the UPDATE that advances the grant's counter",
    ),
    (
        "crates/hq-db/src/offers.rs",
        4,
        "each starts with an UPDATE ... RETURNING or a DELETE",
    ),
    (
        "crates/hq-db/src/secret_scrub.rs",
        1,
        "starts with an UPDATE",
    ),
    (
        "crates/hq-db/src/subagent_runs.rs",
        3,
        "each starts with an UPDATE",
    ),
    (
        "crates/hq-db/src/task_graph.rs",
        1,
        "read-only snapshot, never committed",
    ),
    (
        "crates/hq-db/src/usage_ledger.rs",
        1,
        "starts with INSERT ... SELECT",
    ),
    (
        "crates/hq-db/src/vault_health.rs",
        1,
        "starts with INSERT OR IGNORE",
    ),
    (
        "crates/hq-memory/src/graph_index.rs",
        1,
        "starts with DELETE",
    ),
    (
        "crates/hq-tools/src/harness_usage_collect.rs",
        1,
        "each step is a single upsert statement",
    ),
    (
        "crates/hq-web/src/tool_predictor/turns.rs",
        1,
        "read-only snapshot, never committed",
    ),
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "target" && name != "tests" && name != "node_modules" {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("tests.rs") && !name.contains("_tests") {
            out.push(path);
        }
    }
}

/// The part of a source file before its test module.
fn production_part(source: &str) -> &str {
    source
        .find("#[cfg(test)]")
        .map_or(source, |at| &source[..at])
}

#[test]
fn a_deferred_transaction_is_reviewed_before_it_is_used() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    for file in files {
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        let count = production_part(&source)
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .filter(|l| l.contains(".unchecked_transaction()"))
            .count();
        if count > 0 {
            let rel = file
                .strip_prefix(&root)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");
            let rel = rel
                .trim_start_matches("../")
                .trim_start_matches("./")
                .to_string();
            found.insert(rel, count);
        }
    }
    let reviewed: BTreeMap<String, usize> = REVIEWED
        .iter()
        .map(|(f, n, _)| ((*f).to_string(), *n))
        .collect();
    let mut problems = Vec::new();
    for (file, n) in &found {
        match reviewed.get(file) {
            None => problems.push(format!(
                "{file}: {n} new `unchecked_transaction()`; use `hq_db::write_tx::immediate` or `atomically` if it reads before it writes, otherwise add it to REVIEWED with the reason"
            )),
            Some(r) if r != n => problems.push(format!(
                "{file}: {n} deferred transaction(s), REVIEWED says {r}; review the change and update the list"
            )),
            Some(_) => {}
        }
    }
    for file in reviewed.keys().filter(|f| !found.contains_key(*f)) {
        problems.push(format!(
            "{file}: no deferred transaction left, remove it from REVIEWED"
        ));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
