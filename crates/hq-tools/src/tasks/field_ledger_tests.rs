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
    let reply = w
        .call("task_update", json!({"id": id, "description": long}))
        .await
        .unwrap();
    // The reply does not send it back, and reading the task still does.
    assert!(reply.get("description").is_none(), "{reply}");
    let told = reply["description_left_out"].as_str().unwrap();
    assert!(told.starts_with("5000 characters"), "{told}");
    let read = w.call("task_get", json!({"id": id})).await.unwrap();
    assert_eq!(read["description"].as_str().map(str::len), Some(5_000));
    let history = w.call("task_history", json!({"id": id})).await.unwrap();
    let after = history["changes"][0]["after"].as_str().unwrap();
    assert!(
        after.chars().count() < 400,
        "kept {} chars",
        after.chars().count()
    );
}

async fn make_task(w: &World, title: &str) -> String {
    let made = w
        .call("task_create", json!({"title": title, "created_by": "hq"}))
        .await
        .unwrap();
    made["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn shelving_an_open_task_shows_the_shelf_and_the_park_and_unshelving_takes_them_back() {
    let w = World::new();
    let id = make_task(&w, "Set aside").await;

    w.call(
        "task_shelve",
        json!({"ids": [id], ACTOR_ARG: "pr_codex", TRACE_ARG: TRACE}),
    )
    .await
    .unwrap();
    let history = w.call("task_history", json!({"id": id})).await.unwrap();
    let changes = history["changes"].as_array().unwrap();
    let shelved = changes.iter().find(|c| c["field"] == "shelved").unwrap();
    assert_eq!(
        (&shelved["before"], &shelved["after"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(shelved["by"], "pr_codex");
    let hold = changes.iter().find(|c| c["field"] == "hold").unwrap();
    assert_eq!(hold["after"], "parked", "an open task is parked too");

    // The owner's own surface has no proved actor: the row says owner, and a repeat adds nothing.
    w.call("task_unshelve", json!({"ids": [id]})).await.unwrap();
    w.call("task_unshelve", json!({"ids": [id]})).await.unwrap();
    let history = w.call("task_history", json!({"id": id})).await.unwrap();
    let back: Vec<_> = history["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["by"] == "owner")
        .collect();
    assert_eq!(back.len(), 2, "shelved and hold, once: {history}");
    assert!(
        back.iter()
            .any(|c| c["field"] == "hold" && c["after"].is_null())
    );
}

#[tokio::test]
async fn a_bulk_plan_marks_every_task_it_moved_under_the_plans_id() {
    let w = World::new();
    let (a, b) = (make_task(&w, "One").await, make_task(&w, "Two").await);
    let who = json!({ACTOR_ARG: "pr_codex", TRACE_ARG: TRACE});
    let mut preview =
        json!({"step": "preview", "action": "park", "ids": [a, b], "reason": "quiet"});
    preview
        .as_object_mut()
        .unwrap()
        .extend(who.as_object().unwrap().clone());
    let p = w.call("task_bulk", preview).await.unwrap();
    let mut apply = json!({"step": "apply", "action": "park",
        "plan_id": p["plan_id"], "plan_hash": p["plan_hash"]});
    apply
        .as_object_mut()
        .unwrap()
        .extend(who.as_object().unwrap().clone());
    w.call("task_bulk", apply).await.unwrap();

    let rows =
        w.db.with_conn(|c| {
            let q = hq_db::ledger::Query {
                batch_id: p["plan_id"].as_str().map(str::to_string),
                kind: Some(hq_db::ledger::Kind::FieldChanged),
                ..Default::default()
            };
            Ok(hq_db::ledger::query(c, &q, chrono::Utc::now())?.rows)
        })
        .unwrap();
    let holds = rows
        .iter()
        .filter(|r| r.detail.as_ref().is_some_and(|d| d["field"] == "hold"))
        .count();
    assert_eq!(holds, 2, "one hold row for each task: {rows:?}");
    assert!(rows.iter().all(|r| r.actor == "pr_codex"));

    // Undoing it is in the same batch, the other way round.
    let mut undo = json!({"step": "undo", "plan_id": p["plan_id"]});
    undo.as_object_mut()
        .unwrap()
        .extend(who.as_object().unwrap().clone());
    w.call("task_bulk", undo).await.unwrap();
    let history = w.call("task_history", json!({"id": a})).await.unwrap();
    let holds: Vec<_> = history["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["field"] == "hold")
        .collect();
    assert_eq!(holds.len(), 2, "parked, then lifted: {history}");
}

#[tokio::test]
async fn update_many_gives_each_task_row_the_calls_batch_id() {
    let w = World::new();
    let (a, b) = (make_task(&w, "One").await, make_task(&w, "Two").await);
    w.call(
        "task_update_many",
        json!({
            "updates": [{"id": a, "title": "One!"}, {"id": b, "title": "Two!"}],
            "batch_id": "b_test",
            ACTOR_ARG: "pr_codex",
            TRACE_ARG: TRACE,
        }),
    )
    .await
    .unwrap();
    let rows =
        w.db.with_conn(|c| {
            let q = hq_db::ledger::Query {
                batch_id: Some("b_test".into()),
                kind: Some(hq_db::ledger::Kind::FieldChanged),
                ..Default::default()
            };
            Ok(hq_db::ledger::query(c, &q, chrono::Utc::now())?.rows)
        })
        .unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
}
