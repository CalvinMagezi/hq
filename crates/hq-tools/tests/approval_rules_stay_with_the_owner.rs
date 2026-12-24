//! Rules learned from the owner's approvals (`docs/security/APPROVAL_RULES.md`) are made, counted,
//! removed and listed only by the owner's own routes and commands. No tool a model can call, no
//! `_hq_*` argument and no connector reaches the writers. This test reads source and fails if a
//! tool crate names the store, or if the one place in the agent that does touches a writer.
//! Same idea as `adoption_stays_local.rs`: a later change that wants a tool to write a rule has to
//! delete this guard first and say why in review.

use std::path::{Path, PathBuf};

/// Everything a rule's store offers that makes, counts, widens, revives or removes one.
const WRITERS: &[&str] = &[
    "record_approval",
    "approval_rules::create",
    "remove_on_decline",
    "revoke(",
    "revoke_every",
    "decline_for_item_on",
    // The week-one review: keeping a rule for good, resetting one, and the pass that asks.
    "keep_rule",
    "reset_rule",
    "approval_rules::run_pass",
];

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

/// The crate's production files: a file that is wholly a test module (`*_tests.rs`, `tests.rs`)
/// is left out, and the rest are cut at their inline `#[cfg(test)]` module by the callers.
fn files_of(name: &str) -> Vec<(PathBuf, String)> {
    let mut paths = Vec::new();
    rust_files(&crate_src(name), &mut paths);
    paths
        .into_iter()
        .filter(|p| {
            let file = p.file_name().unwrap().to_string_lossy();
            !(file.ends_with("_tests.rs") || file == "tests.rs")
                && !p.components().any(|c| c.as_os_str() == "tests")
        })
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            (p, text)
        })
        .collect()
}

/// The file's code up to its test module, without comment lines. A `#[cfg(test)]` on one item
/// further up does not end it, or everything after that item would go unread.
fn production(text: &str) -> String {
    let code = text.split("#[cfg(test)]\nmod ").next().unwrap();
    code.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn no_tool_or_mcp_server_names_the_rules_store() {
    let mut found = Vec::new();
    // The tools (this crate, hq-tools-web, hq-tools-coding, hq-tools-office, hq-tool-api) and the
    // MCP gateway: the doors a model or a connector can call. `host_run/rule.rs` is the one file
    // here that knows rules: it holds the allow-list of shapes and the marker, and touches no store.
    for krate in [
        "hq-tools",
        "hq-tools-web",
        "hq-tools-coding",
        "hq-tools-office",
        "hq-tool-api",
        "hq-mcp",
    ] {
        for (path, text) in files_of(krate) {
            if text.contains("approval_rules") && !path.ends_with("host_run/rule.rs") {
                let line = text.lines().find(|l| l.contains("approval_rules")).unwrap();
                // The doc line that points readers at the guard is not a use.
                if !line.trim_start().starts_with("//") {
                    found.push(format!("{}: {}", path.display(), line.trim()));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "a tool reaches the rules store: {found:?}"
    );
}

#[test]
fn the_rule_shape_module_has_no_store_and_no_way_to_write_one() {
    let (_, text) = files_of("hq-tools")
        .into_iter()
        .find(|(p, _)| p.ends_with("host_run/rule.rs"))
        .expect("host_run/rule.rs");
    let production = production(&text);
    for banned in [
        "hq_db",
        "Database",
        "with_conn",
        "rusqlite",
        "approval_rules::",
    ] {
        assert!(
            !production.contains(banned),
            "host_run/rule.rs reaches the store through `{banned}`"
        );
    }
}

#[test]
fn the_agent_reads_rules_and_writes_only_candidates() {
    let mut users = Vec::new();
    for (path, text) in files_of("hq-agent") {
        let production = production(&text);
        // The governance module of the same name is not the store: the store is `hq_db`'s.
        if production.contains("hq_db::approval_rules") {
            users.push(path.clone());
            for writer in WRITERS {
                assert!(
                    !production.contains(writer),
                    "{} calls `{writer}`, which only the owner's answer may do",
                    path.display()
                );
            }
        }
    }
    let names: Vec<String> = users
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        ["approval_rules.rs"],
        "only governance/approval_rules.rs may use the store; found {users:?}"
    );
}

#[test]
fn the_writers_have_exactly_the_owners_callers() {
    // Every file outside the store that names a writer is one of the owner's own paths.
    let owner_paths = [
        "hq-web/src/approval_rules_api.rs",
        "hq-web/src/stop_everything.rs",
        "hq-cli/src/commands/rules.rs",
        "hq-db/src/value_items.rs",
        // The hourly week-one review: asks the owner, and resets a rule nobody answered in time.
        "hq-cli/src/commands/start/daemon/tasks_periodic/rule_review.rs",
    ];
    let mut strangers = Vec::new();
    for krate in ["hq-db", "hq-web", "hq-cli", "hq-daemon", "hq-relay"] {
        for (path, text) in files_of(krate) {
            let rel = path.to_string_lossy().replace('\\', "/");
            let production = production(&text);
            if rel.ends_with("hq-db/src/approval_rules.rs")
                || owner_paths.iter().any(|p| rel.ends_with(p))
            {
                continue;
            }
            if production.contains("approval_rules::")
                && WRITERS.iter().any(|w| production.contains(w))
            {
                strangers.push(rel);
            }
        }
    }
    assert!(
        strangers.is_empty(),
        "these files write rules and are not the owner's paths: {strangers:?}"
    );
}

/// `approval_rules_api::make_rule` is the store's `create` for the owner's answer, one step
/// removed. So its callers are held too: the wider answers on a card, which only the route the
/// owner answers through may grant.
#[test]
fn a_rule_is_made_only_by_the_route_the_owner_answers_through() {
    let callers = |call: &str| {
        let mut names: Vec<String> = files_of("hq-web")
            .into_iter()
            .filter(|(_, text)| production(text).contains(call))
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(
        callers("approval_rules_api::make_rule("),
        ["standing_allow.rs"]
    );
    assert_eq!(callers("standing_allow::grant("), ["notifications_api.rs"]);
}
