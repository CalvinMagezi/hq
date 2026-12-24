//! What an agent meets on an ordinary day with a full HQ: long lists, big system notes, looking
//! around the vault and asking for its own queue. Each reply has to stay readable, say what it
//! left out and never answer "nothing" to a question HQ did not understand.

use std::sync::Arc;

use hq_mcp::gateway::{self, Caller};
use hq_mcp::registry::create_default_registry;
use serde_json::{Value, json};

struct Hq {
    registry: hq_tool_api::registry::ToolRegistry,
    db: Arc<hq_db::Database>,
}

impl Hq {
    fn new(vault: &std::path::Path) -> Self {
        let db = Arc::new(hq_db::Database::open_memory().unwrap());
        let client = Arc::new(hq_vault::VaultClient::new(vault.to_path_buf()).unwrap());
        let registry = create_default_registry(
            client,
            db.clone(),
            vault.join("skills"),
            vault.join("Agents"),
            None,
        );
        Self { registry, db }
    }

    /// The reply's text and whether it is an error, as a client gets it.
    async fn ask(&self, door: &str, tool: &str, args: Value, caller: Caller<'_>) -> (String, bool) {
        let call = json!({ "tool": tool, "args": args });
        let result = gateway::dispatch_for(
            &self.registry,
            door,
            call.as_object(),
            &self.db,
            None,
            caller,
        )
        .await;
        match result {
            Ok(result) => {
                let value = serde_json::to_value(&result).unwrap();
                let text = value["content"][0]["text"].as_str().unwrap_or_default();
                (text.to_string(), value["isError"] == json!(true))
            }
            Err(e) => (e.message.to_string(), true),
        }
    }

    async fn read(&self, tool: &str, args: Value) -> Value {
        let (text, error) = self.ask("hq_read", tool, args, Caller::default()).await;
        assert!(!error, "{tool}: {text}");
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{tool} is not JSON ({e}): {text}"))
    }
}

#[tokio::test]
async fn a_long_task_list_pages_to_the_end_without_losing_a_task() {
    let dir = tempfile::tempdir().unwrap();
    let hq = Hq::new(dir.path());
    for i in 0..130 {
        let (text, error) = hq
            .ask(
                "hq_write",
                "task_create",
                json!({ "title": format!("Task number {i} with a title of an ordinary length"), "created_by": "planner" }),
                Caller::default(),
            )
            .await;
        assert!(!error, "{text}");
    }

    let mut seen = std::collections::HashSet::new();
    let mut offset = 0;
    for _ in 0..40 {
        let page = hq.read("task_list", json!({ "offset": offset })).await;
        for task in page["tasks"].as_array().unwrap() {
            assert!(seen.insert(task["display_id"].as_str().unwrap().to_string()));
        }
        if page["has_more"] != json!(true) {
            break;
        }
        offset = page["next_offset"]
            .as_u64()
            .unwrap_or_else(|| offset + page["count"].as_u64().unwrap());
    }
    assert_eq!(seen.len(), 130);
}

#[tokio::test]
async fn big_system_notes_all_arrive_in_part_with_where_to_read_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("_system")).unwrap();
    for name in ["SOUL", "MEMORY", "PREFERENCES", "HEARTBEAT"] {
        let body = format!(
            "# {name} starts\n{}\n{name} ends\n",
            "a line\n".repeat(3_000)
        );
        std::fs::write(dir.path().join(format!("_system/{name}.md")), body).unwrap();
    }
    let hq = Hq::new(dir.path());

    let context = hq.read("vault_context", json!({})).await;
    for (key, name) in [
        ("soul", "SOUL"),
        ("memory", "MEMORY"),
        ("preferences", "PREFERENCES"),
        ("heartbeat", "HEARTBEAT"),
    ] {
        let text = context[key].as_str().unwrap();
        assert!(text.contains(&format!("{name} starts")), "{key}");
        assert!(text.contains(&format!("{name} ends")), "{key}");
        assert_eq!(context["files"][key], json!(format!("_system/{name}.md")));
    }
    assert!(context["shortened"].as_str().unwrap().contains("memory"));
}

#[tokio::test]
async fn looking_around_the_vault_never_dead_ends() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("Notebooks/Projects")).unwrap();
    std::fs::create_dir_all(dir.path().join("_data")).unwrap();
    std::fs::write(dir.path().join("Notebooks/Projects/plan.md"), "# Plan\n").unwrap();
    let hq = Hq::new(dir.path());

    let root = hq.read("vault_list", json!({})).await;
    let folders: Vec<&str> = root["folders"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        folders.contains(&"Notebooks") && !folders.contains(&"_data"),
        "{folders:?}"
    );

    let projects = hq
        .read("vault_list", json!({ "path": "Notebooks/Projects/" }))
        .await;
    assert_eq!(projects["paths"], json!(["Notebooks/Projects/plan.md"]));

    let nowhere = hq
        .read("vault_list", json!({ "directory": "Nowhere" }))
        .await;
    assert!(
        nowhere["note"]
            .as_str()
            .unwrap()
            .contains("no folder at 'Nowhere'"),
        "{nowhere}"
    );
    let (text, error) = hq
        .ask(
            "hq_read",
            "vault_read",
            json!({ "path": "Notebooks/gone.md" }),
            Caller::default(),
        )
        .await;
    assert!(error && text.contains("vault_search"), "{text}");
}

#[tokio::test]
async fn me_is_the_callers_own_queue_and_looking_at_it_asks_nobody() {
    let dir = tempfile::tempdir().unwrap();
    let hq = Hq::new(dir.path());
    let (text, error) = hq
        .ask(
            "hq_write",
            "task_create",
            json!({ "title": "Port the importer", "assignees": ["codex"], "created_by": "planner" }),
            Caller::default(),
        )
        .await;
    assert!(!error, "{text}");

    let codex = Caller {
        principal: Some("pr_codex"),
        actor: Some("pr_codex"),
        ..Caller::default()
    };
    let (text, error) = hq
        .ask("hq_read", "task_list", json!({ "assignee": "me" }), codex)
        .await;
    assert!(!error, "{text}");
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["total"],
        json!(1),
        "{text}"
    );

    // Nobody HQ can name: it says so instead of finding no work.
    let (text, error) = hq
        .ask(
            "hq_read",
            "task_list",
            json!({ "assignee": "me" }),
            Caller::default(),
        )
        .await;
    assert!(error && text.contains("`me`"), "{text}");

    // Looking at who holds what is a read, so it goes through hq_read.
    for tool in ["work_board", "space_list", "initiative_list", "task_stale"] {
        hq.read(tool, json!({})).await;
    }
}

#[tokio::test]
async fn a_batch_hands_each_result_back_as_data() {
    let dir = tempfile::tempdir().unwrap();
    let hq = Hq::new(dir.path());
    let call = json!({ "tool": "run_steps", "args": { "steps": [
        { "tool": "task_list", "args": {} },
        { "tool": "space_list", "args": {} },
    ]}});
    let result = gateway::dispatch(&hq.registry, "hq_write", call.as_object(), &hq.db, None)
        .await
        .unwrap();
    let value = serde_json::to_value(&result).unwrap();
    let body: Value = serde_json::from_str(value["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["steps"][0]["result"]["total"], json!(0), "{body}");
}
