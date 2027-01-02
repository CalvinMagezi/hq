//! Adoption data (what the person uses HQ for, how often it had to be corrected, whether they
//! come back) stays on the device. The code that reads or reports it must have no way out: no
//! HTTP client, no model, no relay, no web push, no sockets, no child processes. This test reads
//! those files and fails if one of them reaches for any of it, so a later change that wants to
//! send this data somewhere has to delete the guard first and say why in review.
//! Policy: `docs/security/ADOPTION_DATA.md`.

const FILES: &[(&str, &str)] = &[
    (
        "hq-db/src/adoption.rs",
        include_str!("../../hq-db/src/adoption.rs"),
    ),
    (
        "hq-db/src/nudge_ledger.rs",
        include_str!("../../hq-db/src/nudge_ledger.rs"),
    ),
    (
        "hq-db/src/nudge_backoff.rs",
        include_str!("../../hq-db/src/nudge_backoff.rs"),
    ),
    (
        "hq-db/src/standing_rules.rs",
        include_str!("../../hq-db/src/standing_rules.rs"),
    ),
    (
        "hq-memory/src/rules.rs",
        include_str!("../../hq-memory/src/rules.rs"),
    ),
    (
        "hq-tools/src/capabilities/mod.rs",
        include_str!("../src/capabilities/mod.rs"),
    ),
    (
        "hq-tools/src/capabilities/adoption.rs",
        include_str!("../src/capabilities/adoption.rs"),
    ),
    (
        "hq-tools/src/capabilities/offers.rs",
        include_str!("../src/capabilities/offers.rs"),
    ),
    (
        "hq-tools/src/capabilities/now.rs",
        include_str!("../src/capabilities/now.rs"),
    ),
    (
        "hq-db/src/now_suggestions.rs",
        include_str!("../../hq-db/src/now_suggestions.rs"),
    ),
    (
        "hq-web/src/now_api.rs",
        include_str!("../../hq-web/src/now_api.rs"),
    ),
    (
        "hq-tools/src/capabilities/next_step.rs",
        include_str!("../src/capabilities/next_step.rs"),
    ),
    (
        "hq-cli/src/commands/adoption.rs",
        include_str!("../../hq-cli/src/commands/adoption.rs"),
    ),
    (
        "hq-cli/.../adoption_digest.rs",
        include_str!("../../hq-cli/src/commands/start/daemon/tasks_periodic/adoption_digest.rs"),
    ),
    (
        "hq-tools/src/collection_tip.rs",
        include_str!("../src/collection_tip.rs"),
    ),
    (
        "hq-web/src/adoption_api.rs",
        include_str!("../../hq-web/src/adoption_api.rs"),
    ),
    (
        "hq-web/src/tool_predictor/mod.rs",
        include_str!("../../hq-web/src/tool_predictor/mod.rs"),
    ),
    (
        "hq-web/src/tool_predictor/score.rs",
        include_str!("../../hq-web/src/tool_predictor/score.rs"),
    ),
    (
        "hq-web/src/tool_predictor/turns.rs",
        include_str!("../../hq-web/src/tool_predictor/turns.rs"),
    ),
    (
        "hq-memory/src/local_embed/cached.rs",
        include_str!("../../hq-memory/src/local_embed/cached.rs"),
    ),
    (
        "hq-db/src/offers.rs",
        include_str!("../../hq-db/src/offers.rs"),
    ),
    (
        "hq-web/src/offers_api.rs",
        include_str!("../../hq-web/src/offers_api.rs"),
    ),
    (
        "hq-cli/.../scheduled_offers.rs",
        include_str!("../../hq-cli/src/commands/start/daemon/tasks_periodic/scheduled_offers.rs"),
    ),
    (
        "hq-tools/src/scorecard/mod.rs",
        include_str!("../src/scorecard/mod.rs"),
    ),
    (
        "hq-tools/src/scorecard/sources.rs",
        include_str!("../src/scorecard/sources.rs"),
    ),
    (
        "hq-cli/src/commands/scorecard.rs",
        include_str!("../../hq-cli/src/commands/scorecard.rs"),
    ),
    (
        "hq-cli/.../scorecard.rs",
        include_str!("../../hq-cli/src/commands/start/daemon/tasks_periodic/scorecard.rs"),
    ),
    (
        "hq-db/src/approval_decisions.rs",
        include_str!("../../hq-db/src/approval_decisions.rs"),
    ),
    (
        "hq-cli/src/commands/approvals.rs",
        include_str!("../../hq-cli/src/commands/approvals.rs"),
    ),
    (
        "hq-tools/src/capabilities/operation.rs",
        include_str!("../src/capabilities/operation.rs"),
    ),
    (
        "hq-tools/src/capabilities/review.rs",
        include_str!("../src/capabilities/review.rs"),
    ),
    (
        "hq-tools/src/capabilities/usage.rs",
        include_str!("../src/capabilities/usage.rs"),
    ),
    (
        "hq-web/src/capabilities_api.rs",
        include_str!("../../hq-web/src/capabilities_api.rs"),
    ),
    (
        "hq-db/src/tool_usage.rs",
        include_str!("../../hq-db/src/tool_usage.rs"),
    ),
    (
        "hq-db/src/tool_usage_audit.rs",
        include_str!("../../hq-db/src/tool_usage_audit.rs"),
    ),
    (
        "hq-cli/src/commands/audit.rs",
        include_str!("../../hq-cli/src/commands/audit.rs"),
    ),
];

/// Ways out of the device, as they would appear in Rust source.
const WAYS_OUT: &[&str] = &[
    "reqwest",
    "hyper::",
    "hq_llm",
    "hq_relay",
    "hq_memory",
    "web_push",
    "notify_owner",
    "std::net",
    "tokio::net",
    "Command::new",
    "remote_mcp",
];

#[test]
fn adoption_code_has_no_way_off_the_device() {
    let mut found = Vec::new();
    for (name, src) in FILES {
        // The report may import only this cached, non-recording embedding entry point.
        let src = if *name == "hq-web/src/tool_predictor/mod.rs" {
            src.replace("use hq_memory::local_embed::embed_cached_only;", "")
        } else {
            (*src).to_owned()
        };
        for way in WAYS_OUT {
            if src.contains(way) {
                found.push(format!("{name}: {way}"));
            }
        }
    }
    assert!(found.is_empty(), "adoption code reaches out: {found:?}");
}

#[test]
fn no_tool_or_mcp_reads_or_writes_approval_decisions() {
    // The one exception, made by the owner's 2026-12-20 walk-away brief (workstream WA0): the
    // read-only `approvals_census` tool answers MCP clients with counts, wait seconds and
    // stripped command heads from this log, so the load can be measured before and after a
    // change. It is not in the phone chat's tool list. Listed by file name, never by folder.
    const CENSUS_TOOL: &str = "approvals_census.rs";

    fn walk(dir: &std::path::Path, hits: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, hits);
            } else if path.file_name().and_then(|n| n.to_str()) == Some(CENSUS_TOOL) {
                continue;
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
                && let Ok(src) = std::fs::read_to_string(&path)
                && src.contains("approval_decisions")
            {
                hits.push(path.display().to_string());
            }
        }
    }

    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut hits = Vec::new();
    walk(&manifest.join("src"), &mut hits);
    walk(&manifest.join("../hq-mcp/src"), &mut hits);
    assert!(
        hits.is_empty(),
        "no tool or MCP handler may read or write approval_decisions: {hits:?}"
    );
}
