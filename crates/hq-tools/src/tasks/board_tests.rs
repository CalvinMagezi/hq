//! `work_board` and `task_pickup`: one agent stops mid-task, another sees it and carries on from
//! the checkpoint, and a live holder is never taken from.

use super::*;
use hq_db::tasks as t;
use serde_json::{Value, json};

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

    /// Makes a silent gap: the agent's lease is past the lease time, and its checkpoint is old.
    fn age(&self, task: &str, secs: i64) {
        let (lease, cp) = (
            format!("-{secs} seconds"),
            format!("-{} seconds", secs + 600),
        );
        self.db
            .with_conn(|c| {
                c.execute(
                    "UPDATE task_work_sessions SET last_heartbeat_at = datetime('now', ?1) WHERE task_id = ?2",
                    rusqlite::params![lease, task],
                )?;
                c.execute(
                    "UPDATE task_checkpoints SET created_at = datetime('now', ?1) WHERE task_id = ?2",
                    rusqlite::params![cp, task],
                )?;
                Ok(())
            })
            .unwrap();
    }
}

/// Codex starts a task, links the plan note and leaves a checkpoint, then goes silent.
async fn codex_stops_midway(w: &World) -> String {
    let made = w
        .call(
            "task_create",
            json!({ "title": "Port the parser", "created_by": "owner" }),
        )
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    w.call(
        "task_link_add",
        json!({ "task_id": id, "kind": "vault_note", "ref": "./Notebooks/parser-plan.md", "actor": "owner" }),
    )
    .await
    .unwrap();
    let claim = w
        .call(
            "task_claim",
            json!({ "task_id": id, "actor": "codex", "harness": "codex", "host": "laptop", "branch": "port-parser" }),
        )
        .await
        .unwrap();
    let lease = claim["lease"].as_str().unwrap().to_string();
    w.call(
        "task_heartbeat",
        json!({
            "lease": lease,
            "checkpoint": {
                "summary": "Tokenizer done, parser half written",
                "next_step": "Write the tests for nested lists",
                "files": ["src/parser.rs"]
            }
        }),
    )
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn a_second_agent_picks_up_where_the_first_stopped_with_no_search() {
    let w = World::new();
    let id = codex_stops_midway(&w).await;

    // While codex is live, the board shows it holding the task, with its checkpoint.
    let board = w.call("work_board", json!({})).await.unwrap();
    assert_eq!(board["holding"].as_array().unwrap().len(), 1);
    let row = &board["holding"][0];
    assert_eq!(row["held_by"]["actor"], "codex");
    assert_eq!(
        row["checkpoint"]["next_step"],
        "Write the tests for nested lists"
    );
    assert!(board["waiting"].as_array().unwrap().is_empty());

    // Codex goes silent past the lease time: the task moves from holding to waiting.
    w.age(&id, 3600);
    let board = w.call("work_board", json!({})).await.unwrap();
    assert!(board["holding"].as_array().unwrap().is_empty());
    assert_eq!(board["waiting"].as_array().unwrap().len(), 1);
    assert_eq!(board["waiting"][0]["holders"][0]["actor"], "codex");
    assert_eq!(board["waiting"][0]["holders"][0]["end_reason"], "expired");

    // Gemini picks it up and gets the whole packet in one call.
    let got = w
        .call(
            "task_pickup",
            json!({ "task_id": id, "actor": "gemini", "harness": "gemini-cli" }),
        )
        .await
        .unwrap();
    assert_eq!(got["picked_up"], true);
    assert!(got["lease"].as_str().unwrap().starts_with("hql_"));
    assert_eq!(got["resume"]["from"], "codex");
    assert_eq!(
        got["resume"]["next_step"],
        "Write the tests for nested lists"
    );
    assert_eq!(got["resume"]["files"][0], "src/parser.rs");
    assert_eq!(got["links"][0]["kind"], "vault_note");
    assert_eq!(got["links"][0]["ref"], "Notebooks/parser-plan.md");
    // The packet describes the work as codex left it, not gemini's own claim.
    let log = got["log"].as_array().unwrap();
    assert!(
        log.iter()
            .all(|e| !e["text"].as_str().unwrap().contains("gemini")),
        "{log:?}"
    );

    // The board now shows both holders over time.
    let board = w.call("work_board", json!({})).await.unwrap();
    let row = &board["holding"][0];
    assert_eq!(row["held_by"]["actor"], "gemini");
    let names: Vec<&str> = row["holders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["actor"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["gemini", "codex"]);
}

#[tokio::test]
async fn a_live_holder_is_never_taken_from_but_the_packet_is_still_returned() {
    let w = World::new();
    let id = codex_stops_midway(&w).await;

    let got = w
        .call("task_pickup", json!({ "task_id": id, "actor": "gemini" }))
        .await
        .unwrap();
    assert_eq!(got["picked_up"], false);
    assert_eq!(got["held_by"]["actor"], "codex");
    assert!(got.get("lease").is_none());
    assert_eq!(
        got["resume"]["next_step"],
        "Write the tests for nested lists"
    );
    assert!(got["refused"].as_str().unwrap().contains("codex"));

    // Codex still holds it.
    let live =
        w.db.with_conn(|c| t::live_lease(c, &id, 900))
            .unwrap()
            .unwrap();
    assert_eq!(live.actor, "codex");
}

#[tokio::test]
async fn claim_false_only_reads_and_changes_nothing() {
    let w = World::new();
    let id = codex_stops_midway(&w).await;
    w.age(&id, 3600);

    let got = w
        .call("task_pickup", json!({ "task_id": id, "claim": false }))
        .await
        .unwrap();
    assert_eq!(got["picked_up"], false);
    assert!(got.get("held_by").is_none());
    assert_eq!(got["resume"]["from"], "codex");
    let live = w.db.with_conn(|c| t::live_lease(c, &id, 900)).unwrap();
    assert!(live.is_none());
}

#[tokio::test]
async fn what_changed_after_the_checkpoint_is_listed_to_check_first() {
    let w = World::new();
    let id = codex_stops_midway(&w).await;
    w.age(&id, 3600);
    w.call(
        "task_comment_add",
        json!({ "task_id": id, "author": "owner", "body": "Use the new grammar file instead" }),
    )
    .await
    .unwrap();

    let got = w
        .call("task_pickup", json!({ "task_id": id, "claim": false }))
        .await
        .unwrap();
    let check = got["check_first"].as_array().unwrap();
    assert!(
        check
            .iter()
            .any(|c| c.as_str().unwrap().contains("comment(s) by others")),
        "{check:?}"
    );
    let log = got["log"].as_array().unwrap();
    assert!(
        log.iter()
            .any(|e| e["text"] == "Use the new grammar file instead")
    );
}

#[tokio::test]
async fn a_task_with_no_checkpoint_says_so() {
    let w = World::new();
    let made = w
        .call(
            "task_create",
            json!({ "title": "Fresh", "created_by": "owner" }),
        )
        .await
        .unwrap();
    let got = w
        .call(
            "task_pickup",
            json!({ "task_id": made["id"], "claim": false }),
        )
        .await
        .unwrap();
    assert!(got.get("resume").is_none());
    assert!(
        got["check_first"][0]
            .as_str()
            .unwrap()
            .contains("No checkpoint")
    );
}

#[tokio::test]
async fn task_pickup_defaults_the_actor_from_the_identified_session() {
    let w = World::new();
    let id = codex_stops_midway(&w).await;
    w.age(&id, 3600);
    let got = w
        .call(
            "task_pickup",
            json!({
                "task_id": id,
                crate::provenance::NATIVE_SESSION_ARG: "pickup-session-1",
            }),
        )
        .await
        .unwrap();
    assert_eq!(got["picked_up"], true);
    let live =
        w.db.with_conn(|c| t::live_lease(c, &id, 900))
            .unwrap()
            .unwrap();
    assert_eq!(live.actor, "session:pickup-session-1");
}

#[tokio::test]
async fn an_outside_agent_sees_who_holds_a_task_but_not_the_machine() {
    let w = World::new();
    let id = codex_stops_midway(&w).await;

    let owner = w.call("work_board", json!({})).await.unwrap();
    assert_eq!(owner["holding"][0]["held_by"]["host"], "laptop");

    let outside = w
        .call("work_board", json!({ "_hq_actor": "pr_gemini" }))
        .await
        .unwrap();
    let held = &outside["holding"][0]["held_by"];
    assert_eq!(held["actor"], "codex");
    assert!(held.get("host").is_none() && held.get("branch").is_none());

    let packet = w
        .call(
            "task_pickup",
            json!({ "task_id": id, "actor": "gemini", "_hq_actor": "pr_gemini" }),
        )
        .await
        .unwrap();
    assert_eq!(packet["picked_up"], false);
    assert!(packet["held_by"].get("host").is_none());
}

#[tokio::test]
async fn pickup_under_a_proved_name_keeps_the_proved_actor_and_refuses_a_parked_task() {
    let w = World::new();
    let id = codex_stops_midway(&w).await;
    w.age(&id, 3600);
    let got = w
        .call(
            "task_pickup",
            json!({ "task_id": id, "actor": "gemini", "_hq_actor": "pr_gemini" }),
        )
        .await
        .unwrap();
    assert_eq!(got["picked_up"], true);
    let live =
        w.db.with_conn(|c| t::live_lease(c, &id, 900))
            .unwrap()
            .unwrap();
    assert_eq!(live.actor, "pr_gemini");

    // A parked task is not work anyone may pick up.
    let parked = w
        .call(
            "task_create",
            json!({ "title": "Parked", "created_by": "owner" }),
        )
        .await
        .unwrap();
    let pid = parked["id"].as_str().unwrap().to_string();
    w.db.with_conn(|c| {
        t::park_tasks(c, std::slice::from_ref(&pid), "rule:test", Some("test")).map(|_| ())
    })
    .unwrap();
    let err = w
        .call("task_pickup", json!({ "task_id": pid, "actor": "gemini" }))
        .await
        .unwrap_err();
    assert!(err.to_string().to_lowercase().contains("parked"), "{err}");
}

#[tokio::test]
async fn the_board_narrows_to_one_agent_and_skips_parked_work() {
    let w = World::new();
    let id = codex_stops_midway(&w).await;
    w.age(&id, 3600);

    let other = w
        .call("work_board", json!({ "actor": "gemini" }))
        .await
        .unwrap();
    assert!(other["waiting"].as_array().unwrap().is_empty());
    let codex = w
        .call("work_board", json!({ "actor": "codex" }))
        .await
        .unwrap();
    assert_eq!(codex["waiting"].as_array().unwrap().len(), 1);

    w.db.with_conn(|c| {
        t::park_tasks(c, std::slice::from_ref(&id), "rule:test", Some("test")).map(|_| ())
    })
    .unwrap();
    let parked = w.call("work_board", json!({})).await.unwrap();
    assert!(parked["waiting"].as_array().unwrap().is_empty());
}

/// What the gateway sets on a call made with an agent's own key.
fn as_key(name: &str, mut args: Value) -> Value {
    args[hq_db::actors::ACTOR_ARG] = json!(format!("pr_{name}"));
    args
}

#[tokio::test]
async fn an_agent_key_reads_its_own_inbox_and_a_retried_comment_lands_once() {
    let w = World::new();
    let made = w
        .call(
            "task_create",
            json!({ "title": "Port the parser", "assignees": ["gemini"], "created_by": "owner" }),
        )
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    let said = json!({ "task_id": id, "body": "@gemini the fixtures are in place" });
    let first = w
        .call("task_comment_add", as_key("codex", said.clone()))
        .await
        .unwrap();
    let again = w
        .call("task_comment_add", as_key("codex", said))
        .await
        .unwrap();
    assert_eq!(first["id"], again["id"]);

    // A key cannot read another agent's inbox by typing its name.
    let got = w
        .call("task_inbox", as_key("gemini", json!({ "actor": "codex" })))
        .await
        .unwrap();
    let items = got["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{got}");
    assert_eq!(items[0]["by"], "pr_codex");
    assert_eq!(items[0]["because"], json!(["assigned", "mentioned"]));
    let mine = w
        .call("task_inbox", as_key("codex", json!({})))
        .await
        .unwrap();
    assert!(mine["items"].as_array().unwrap().is_empty(), "{mine}");
}
