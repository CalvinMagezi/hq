//! A note on a task another run holds is not written blind, and the holder hears of it.

use std::sync::Arc;

use hq_db::Database;
use hq_db::tasks as t;
use hq_vault::VaultClient;
use serde_json::{Value, json};

use hq_tool_api::registry::HqTool;

use crate::vault::VaultWriteNoteTool;

const NOTE: &str = "Notebooks/Plans/fence.md";

struct Fixture {
    _vault: tempfile::TempDir,
    db: Arc<Database>,
    tool: VaultWriteNoteTool,
    lease: String,
}

/// An outside agent holds a task that the note is linked to.
fn fixture(held: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
    let db = Arc::new(Database::open_memory().unwrap());
    let lease = db
        .with_conn(|c| {
            t::create_initiative(c, "in-a", "personal", None, "Work", "work", "WRK")?;
            let task = t::NewTask {
                title: "Paint the fence",
                created_by: "test",
                ..Default::default()
            };
            t::create_task(c, "tk-a", "in-a", &task)?;
            t::add_task_link(c, "tk-a", t::LINK_VAULT_NOTE, NOTE, "", None, "test")?;
            if !held {
                return Ok(String::new());
            }
            let who = t::LeaseIdentity {
                actor: "pr_builder",
                ..Default::default()
            };
            Ok(t::claim(c, "tk-a", &who, 900, false)?.token)
        })
        .unwrap();
    let tool = VaultWriteNoteTool::new_with_cache(vault, db.clone());
    Fixture {
        _vault: dir,
        db,
        tool,
        lease,
    }
}

fn from_another_run(extra: Value) -> Value {
    let mut args = json!({"path": NOTE, "title": "Fence", "content": "Two coats."});
    args[crate::harness_session::CONNECTOR_ARG] = json!("Test app");
    for (key, value) in extra.as_object().unwrap() {
        args[key.as_str()] = value.clone();
    }
    args
}

fn thread(db: &Database) -> Vec<String> {
    db.with_conn(|c| {
        Ok(t::list_comments(c, "tk-a")?
            .into_iter()
            .map(|m| m.body)
            .collect())
    })
    .unwrap()
}

#[tokio::test]
async fn a_held_tasks_note_needs_the_version_it_replaces_and_the_holder_is_told_once() {
    let fx = fixture(true);

    let refused = fx.tool.execute(from_another_run(json!({}))).await;
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("WRK-001") && why.contains("if_hash"), "{why}");

    let written = fx
        .tool
        .execute(from_another_run(json!({"if_hash": "none"})))
        .await
        .unwrap();
    let hash = written["content_hash"].as_str().unwrap().to_string();
    fx.tool
        .execute(from_another_run(json!({"if_hash": hash})))
        .await
        .unwrap();

    let told: Vec<_> = thread(&fx.db)
        .into_iter()
        .filter(|b| b.starts_with("A note linked to this task was changed by"))
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(!told[0].contains("Notebooks"), "no path on the thread");
}

#[tokio::test]
async fn the_claims_token_is_enough_and_a_shared_connection_is_not() {
    let fx = fixture(true);
    let written = fx
        .tool
        .execute(from_another_run(json!({"lease": fx.lease})))
        .await
        .unwrap();
    assert!(written["claim_first"].is_null(), "{written}");
    assert!(
        !thread(&fx.db).iter().any(|b| b.contains("was changed by")),
        "the holder is not told of their own write"
    );
}

#[tokio::test]
async fn an_unheld_tasks_note_says_so_and_the_owner_is_never_asked() {
    let fx = fixture(false);
    let written = fx.tool.execute(from_another_run(json!({}))).await.unwrap();
    assert!(
        written["claim_first"].as_str().unwrap().contains("WRK-001"),
        "{written}"
    );

    let held = fixture(true);
    let by_owner = json!({"path": NOTE, "title": "Fence", "content": "Three coats."});
    let written = held.tool.execute(by_owner).await.unwrap();
    assert!(written["claim_first"].is_null(), "{written}");
}
