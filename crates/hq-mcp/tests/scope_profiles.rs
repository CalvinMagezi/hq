//! The three connector profiles against the real tools: `read` (the Spark list), `notes` and
//! `full`. Each profile may do what it says, and a tool outside it answers like a missing one.

use std::sync::Arc;

use hq_core::config::HqConfig;
use hq_db::Database;
use hq_mcp::gateway::{agent_allowlist, dispatch, notes_allowlist, spark_readonly_allowlist};
use hq_mcp::registry::create_default_registry;
use hq_tool_api::registry::ToolRegistry;
use hq_vault::VaultClient;
use rmcp::model::CallToolResult;
use serde_json::{Value, json};

struct Setup {
    _vault: tempfile::TempDir,
    registry: ToolRegistry,
    db: Database,
}

fn setup() -> Setup {
    let vault = tempfile::TempDir::new().unwrap();
    let path = vault.path().to_path_buf();
    let config = HqConfig::default();
    let registry = create_default_registry(
        Arc::new(VaultClient::new(path.clone()).unwrap()),
        Arc::new(Database::open_memory().unwrap()),
        path.join("skills"),
        path.join("agents"),
        Some(&config),
    );
    Setup {
        _vault: vault,
        registry,
        db: Database::open_memory().unwrap(),
    }
}

async fn call(
    s: &Setup,
    allowed: Option<&[&str]>,
    tool: &str,
    args: Value,
) -> Result<CallToolResult, String> {
    let map = json!({"tool": tool, "args": args});
    dispatch(&s.registry, "hq_call", map.as_object(), &s.db, allowed)
        .await
        .map_err(|e| e.message.to_string())
}

fn text(result: &CallToolResult) -> String {
    serde_json::to_string(result).unwrap()
}

fn ran(result: &Result<CallToolResult, String>) -> bool {
    matches!(result, Ok(r) if r.is_error != Some(true))
}

/// What `hq_discover` lists for `allowed`, as tool names: the categories a bare call names,
/// then each category's tools.
async fn listed(s: &Setup, allowed: Option<&[&str]>) -> Vec<String> {
    let discover = |args: Option<serde_json::Map<String, Value>>| async move {
        let result = dispatch(&s.registry, "hq_discover", args.as_ref(), &s.db, allowed)
            .await
            .unwrap();
        let value = serde_json::to_value(&result).unwrap();
        serde_json::from_str::<Value>(value["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let index = discover(None).await;
    let mut names = Vec::new();
    for category in index["categories"].as_object().unwrap().keys() {
        let args = json!({ "category": category, "limit": 50 });
        let body = discover(args.as_object().cloned()).await;
        names.extend(
            body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_string()),
        );
    }
    names
}

/// A tool a scoped key must not see is answered as if HQ had no such tool.
fn assert_missing(denied: Result<CallToolResult, String>, tool: &str, who: &str) {
    let message = denied.expect_err(&format!("{who} must not run {tool}"));
    assert!(
        message.starts_with(&format!("unknown tool: {tool}.")),
        "{who} {tool}: {message}"
    );
}

#[tokio::test]
async fn the_read_profile_reads_and_nothing_else() {
    let s = setup();
    let read = Some(spark_readonly_allowlist());
    assert!(ran(&call(&s, read, "vault_list", json!({})).await));
    for tool in [
        "vault_note",
        "vault_write_note",
        "vault_delete",
        "task_create",
        "config_edit",
        "harness_session_spawn",
    ] {
        assert!(s.registry.get(tool).is_some(), "{tool} should exist");
        assert_missing(call(&s, read, tool, json!({})).await, tool, "read");
    }
    let names = listed(&s, read).await;
    assert!(names.contains(&"vault_search".to_string()), "{names:?}");
    for tool in ["vault_note", "task_create"] {
        assert!(!names.contains(&tool.to_string()), "read lists {tool}");
    }
}

/// The agent profile reads the owner's people, money and family folders and cannot write them;
/// a notes key (the older profile) keeps writing anywhere a note may go.
#[tokio::test]
async fn the_agent_profile_cannot_write_the_owners_people_money_and_family_folders() {
    let s = setup();
    let agent = Some(agent_allowlist());
    let write = |path: &str| json!({"path": path, "content": "found while working"});

    for path in [
        "People/ann.md",
        "Notebooks/Finances/2026.md",
        "family/trip.md",
    ] {
        let refused = call(&s, agent, "vault_write_note", write(path)).await;
        let message = refused
            .as_ref()
            .err()
            .cloned()
            .unwrap_or_else(|| text(refused.as_ref().unwrap()));
        assert!(
            refused.is_err() && message.contains("People, Finances and Family"),
            "{path}: {refused:?}"
        );
    }
    let ok = call(&s, agent, "vault_write_note", write("Inbox/found.md")).await;
    assert!(ran(&ok), "{ok:?}");
    // The short way to write a note names a folder, not a path, and is held to the same rule.
    let note = |folder: &str| json!({"folder": folder, "title": "x", "content": "found"});
    for folder in [
        "People",
        "finances/2026",
        "Notebooks/Family",
        "./People/",
        "Peo..ple",
    ] {
        let refused = call(&s, agent, "vault_note", note(folder)).await;
        let message = refused.err().unwrap_or_default();
        assert!(
            message.contains("People, Finances and Family"),
            "{folder}: {message}"
        );
    }
    let ok = call(&s, agent, "vault_note", note("Projects/People")).await;
    assert!(ran(&ok), "{ok:?}");
    // Reading is allowed: the folder is read-only, not hidden.
    let read = call(&s, agent, "vault_list", json!({"directory": "People"})).await;
    assert!(ran(&read), "{read:?}");
    // The notes key is unchanged.
    let notes = call(
        &s,
        Some(notes_allowlist()),
        "vault_write_note",
        write("People/ann.md"),
    )
    .await;
    assert!(ran(&notes), "{notes:?}");
}

/// `docs/CLAUDE_CONNECTOR.md` promises that a read grant can read tasks. A look-only agent that
/// cannot see who holds what would start work another agent already has.
#[tokio::test]
async fn the_read_profile_reads_tasks_but_cannot_change_or_take_one() {
    let s = setup();
    let read = Some(spark_readonly_allowlist());
    for tool in ["task_list", "task_overview", "task_link_list"] {
        let args = if tool == "task_link_list" {
            json!({"kind": "vault_note", "ref": "Notebooks/a.md"})
        } else {
            json!({})
        };
        let got = call(&s, read, tool, args).await;
        assert!(ran(&got), "read could not call {tool}: {got:?}");
    }
    for tool in [
        "task_create",
        "task_update",
        "task_claim",
        "task_next",
        "task_heartbeat",
        "task_release",
        "task_comment_add",
        "task_delete",
        "task_link_add",
    ] {
        assert_missing(call(&s, read, tool, json!({})).await, tool, "read");
    }
}

#[tokio::test]
async fn the_notes_profile_writes_notes_and_files_tasks_and_nothing_more() {
    let s = setup();
    let notes = Some(notes_allowlist());

    // It writes a note and reads it back.
    let wrote = call(
        &s,
        notes,
        "vault_note",
        json!({"title": "Profile check", "content": "written through the notes profile", "folder": "Inbox"}),
    )
    .await;
    assert!(ran(&wrote), "{wrote:?}");
    let found = call(&s, notes, "vault_search", json!({"query": "notes profile"})).await;
    assert!(ran(&found), "{found:?}");

    // It files a task attributed to the scope, with no routing.
    let filed = call(
        &s,
        notes,
        "task_create",
        json!({"title": "from the notes profile"}),
    )
    .await;
    assert!(ran(&filed), "{filed:?}");
    assert!(text(&filed.unwrap()).contains("mcp:tasks"));

    // It cannot write where HQ keeps its instructions and identity.
    for path in ["skills/evil/SKILL.md", "_system/SOUL.md", "_commands/x.md"] {
        let refused = call(
            &s,
            notes,
            "vault_write_note",
            json!({"path": path, "title": "x", "content": "x"}),
        )
        .await;
        assert!(refused.is_err(), "{path} must be refused for a notes key");
    }

    // Deleting, running code, settings, sessions, outbound messages: not on offer.
    for tool in [
        "vault_delete",
        "vault_move",
        "note_review",
        "config_edit",
        "file_edit_batch",
        "agent_delegate",
        "session_message_send",
        "harness_session_spawn",
        "hq_ask",
        "task_delete",
    ] {
        assert!(s.registry.get(tool).is_some(), "{tool} should exist");
        assert_missing(call(&s, notes, tool, json!({})).await, tool, "notes");
    }
    let names = listed(&s, notes).await;
    for tool in ["vault_note", "task_create"] {
        assert!(names.contains(&tool.to_string()), "notes lists {tool}");
    }
    for tool in ["vault_delete", "config_edit", "agent_delegate"] {
        assert!(!names.contains(&tool.to_string()), "notes lists {tool}");
    }
}

#[tokio::test]
async fn the_full_profile_reaches_what_the_narrower_ones_cannot() {
    let s = setup();
    for tool in [
        "vault_delete",
        "config_edit",
        "agent_delegate",
        "vault_note",
    ] {
        assert!(s.registry.get(tool).is_some(), "{tool} should exist");
    }
    // Not "unknown tool": the tool exists for the full key and answers its own argument check.
    let deleted = call(
        &s,
        None,
        "vault_delete",
        json!({"path": "Notebooks/none.md", "dry_run": true}),
    )
    .await;
    if let Err(message) = &deleted {
        assert!(!message.starts_with("unknown tool"), "{message}");
    }
    let names = listed(&s, None).await;
    for tool in ["vault_note", "task_create", "vault_delete"] {
        assert!(names.contains(&tool.to_string()), "full lists {tool}");
    }
}

#[tokio::test]
async fn a_read_key_gets_the_brief_and_nothing_a_private_note_says() {
    let vault = tempfile::TempDir::new().unwrap();
    let root = vault.path().to_path_buf();
    std::fs::create_dir_all(root.join("_data")).unwrap();
    std::fs::create_dir_all(root.join("Notebooks")).unwrap();
    let db = Arc::new(Database::open_memory().unwrap());
    for (rel, body) in [
        (
            "Notebooks/kiln.md",
            "# Kiln\n\nDecision (Sam, 2026-03-01): fire the kiln on Fridays\n",
        ),
        (
            "Notebooks/kiln-money.md",
            "---\naudience: private\n---\n# Kiln money\n\nDecision (Sam, 2026-03-02): the kiln loan is from Robin\n",
        ),
    ] {
        std::fs::write(root.join(rel), body).unwrap();
        db.with_conn(|c| hq_db::search::reconcile_path(c, &root, rel))
            .unwrap();
    }
    let index = hq_db::sections::SectionIndex::of_vault(&root);
    db.with_conn(|c| index.build(c, 100)).unwrap();
    let registry = create_default_registry(
        Arc::new(VaultClient::new(root.clone()).unwrap()),
        db.clone(),
        root.join("skills"),
        root.join("agents"),
        Some(&HqConfig::default()),
    );
    let s = Setup {
        _vault: vault,
        registry,
        db: Database::open_memory().unwrap(),
    };

    let read = Some(spark_readonly_allowlist());
    for (tool, args) in [
        ("brief", json!({"about": "kiln"})),
        ("vault_state", json!({"kind": "decisions"})),
    ] {
        let out = text(&call(&s, read, tool, args).await.unwrap());
        assert!(out.contains("fire the kiln on Fridays"), "{tool}: {out}");
        assert!(!out.contains("Robin"), "{tool}: {out}");
        assert!(!out.contains("kiln-money"), "{tool}: {out}");
    }
}
