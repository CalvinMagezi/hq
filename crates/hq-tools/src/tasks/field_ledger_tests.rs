//! A `task_update` leaves one ledger row per field it moved, readable from `task_history` and
//! `trace`, under the actor the gateway proved and in the run's trace.

use super::*;
use hq_db::actors::{ACTOR_ARG, CLIENT_ARG, TRACE_ARG};
use serde_json::{Value, json};

const TRACE: &str = "0af7651916cd43dd8448eb211c80319c";

struct World {
    db: Arc<Database>,
    tools: Vec<Box<dyn HqTool>>,
}

impl World {
    fn new() -> Self {
        let vault_path = PathBuf::from("/tmp/test-vault");
        let vault = Arc::new(VaultClient::new(vault_path.clone()).unwrap());
        let db = Arc::new(Database::open_memory().unwrap());
        let tools = create_task_tools(vault_path, vault, db.clone());
        Self { db, tools }
    }

    async fn call(&self, name: &str, args: Value) -> anyhow::Result<Value> {
        self.tools
            .iter()
            .find(|t| t.name() == name)
            .unwrap()
            .execute(args)
            .await
    }
}

#[tokio::test]
async fn a_title_and_an_assignee_change_show_up_with_before_after_and_actor() {
    let w = World::new();
    let made = w
        .call(
            "task_create",
            json!({"title": "Fix the gate", "created_by": "hq"}),
        )
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap().to_string();

    w.call(
        "task_update",
        json!({
            "id": id,
            "title": "Fix the front gate",
            "add_assignees": ["pr_codex"],
            ACTOR_ARG: "pr_gemini",
            CLIENT_ARG: "gemini-cli/0.9",
            TRACE_ARG: TRACE,
        }),
    )
    .await
    .unwrap();

    let history = w.call("task_history", json!({"id": id})).await.unwrap();
    let changes = history["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2, "{history}");
    let title = changes.iter().find(|c| c["field"] == "title").unwrap();
    assert_eq!(title["before"], "Fix the gate");
    assert_eq!(title["after"], "Fix the front gate");
    assert_eq!(title["by"], "pr_gemini");
    assert_eq!(title["client"], "gemini-cli/0.9");
    let who = changes.iter().find(|c| c["field"] == "assignees").unwrap();
    assert_eq!(who["before"], json!([]));
    assert_eq!(who["after"], json!(["pr_codex"]));

    // The same rows are in the run's trace.
    let rows =
        w.db.with_conn(|c| {
            let q = hq_db::ledger::Query {
                trace_id: Some(TRACE.into()),
                kind: Some(hq_db::ledger::Kind::FieldChanged),
                ..Default::default()
            };
            Ok(hq_db::ledger::query(c, &q, chrono::Utc::now())?.rows)
        })
        .unwrap();
    assert_eq!(rows.len(), 2);
}

#[tokio::test]
async fn an_update_that_moves_nothing_and_a_failed_one_leave_no_rows() {
    let w = World::new();
    let made = w
        .call("task_create", json!({"title": "Same", "created_by": "hq"}))
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    w.call("task_update", json!({"id": id, "title": "Same"}))
        .await
        .unwrap();
    assert!(
        w.call("task_update", json!({"id": id, "status": "nonsense"}))
            .await
            .is_err()
    );
    let history = w.call("task_history", json!({"id": id})).await.unwrap();
    assert!(
        history["changes"].as_array().unwrap().is_empty(),
        "{history}"
    );
}

#[tokio::test]
async fn a_long_description_is_kept_clipped_not_whole() {
    let w = World::new();
    let made = w
        .call("task_create", json!({"title": "Long", "created_by": "hq"}))
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    let long = "x".repeat(5_000);
    w.call("task_update", json!({"id": id, "description": long}))
        .await
        .unwrap();
    let history = w.call("task_history", json!({"id": id})).await.unwrap();
    let after = history["changes"][0]["after"].as_str().unwrap();
    assert!(
        after.chars().count() < 400,
        "kept {} chars",
        after.chars().count()
    );
}
