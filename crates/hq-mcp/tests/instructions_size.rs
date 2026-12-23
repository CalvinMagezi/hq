//! What every MCP client is told on connect stays short. The old block listed all the tools
//! (about 24 KB) and a client cut it after a few categories, so the task protocol, the vault and
//! the harness tools never reached the agent.

use std::sync::Arc;

use hq_mcp::registry::create_default_registry;
use hq_tool_api::traits::{self, Trait};

#[test]
fn the_instructions_of_the_real_registry_fit_under_two_kilobytes() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path();
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let vault_client = Arc::new(hq_vault::VaultClient::new(vault.to_path_buf()).unwrap());
    let registry = create_default_registry(
        vault_client,
        db,
        vault.join("skills"),
        vault.join("Agents"),
        None,
    );
    let text = hq_mcp::gateway::server_instructions(&registry);
    assert!(
        text.len() < 2048,
        "the instructions are {} bytes:\n{text}",
        text.len()
    );
    assert!(text.contains("task_next") && text.contains("Categories: "));
    for name in [
        "hq_read",
        "hq_write",
        "vault_search",
        "vault_read",
        "vault_note",
        "web_search",
        "web_fetch",
        "harness_session_status",
        "harness_session_spawn",
    ] {
        assert!(text.contains(&format!("`{name}`")), "missing {name}");
    }
    let read_examples = text.split("Use `hq_write`").next().unwrap_or_default();
    for name in ["vault_search", "vault_read", "harness_session_status"] {
        assert!(
            traits::has(name, Trait::ReadOnly),
            "{name} is not read-only"
        );
    }
    for name in [
        "web_search",
        "web_fetch",
        "vault_note",
        "harness_session_spawn",
    ] {
        assert!(
            !read_examples.contains(&format!("`{name}`")),
            "{name} offered to hq_read"
        );
    }
}
