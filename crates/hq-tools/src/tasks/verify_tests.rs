//! `task_verify`: the agent that did the work cannot verify it, a different agent can finish it or
//! send it back, and with peer review on an outside agent cannot complete its own task.

use super::*;
use hq_core::config::VerificationConfig;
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

    fn peer_review(&self, on: bool) {
        let cfg = VerificationConfig {
            peer_review_for_agents: on,
            ..Default::default()
        };
        self.db
            .with_conn(|c| t::sync_verification_policy(c, &cfg).map(|_| ()))
            .unwrap();
    }

    /// A task with an Acceptance list that codex worked and handed over for review.
    async fn handed_over(&self, tags: &[&str]) -> String {
        let made = self
            .call(
                "task_create",
                json!({
                    "title": "Add the export button",
                    "description": "Why.\n\nAcceptance:\n- the button shows\n- it exports a file",
                    "tags": tags,
                    "created_by": "owner"
                }),
            )
            .await
            .unwrap();
        let id = made["id"].as_str().unwrap().to_string();
        let claim = self
            .call(
                "task_claim",
                json!({ "task_id": id, "actor": "codex", "_hq_actor": "pr_codex", "harness": "codex", "session_ref": "cx-1" }),
            )
            .await
            .unwrap();
        self.call(
            "task_release",
            json!({ "lease": claim["lease"], "status": "ready_for_review", "summary": "done" }),
        )
        .await
        .unwrap();
        id
    }
}

fn two_passes() -> Value {
    json!([
        { "result": "pass", "evidence": "saw the button on the page" },
        { "result": "pass", "evidence": "downloaded out.csv with 3 rows" }
    ])
}

#[tokio::test]
async fn the_agent_that_did_the_work_cannot_verify_it() {
    let w = World::new();
    let id = w.handed_over(&[]).await;
    let err = w
        .call(
            "task_verify",
            json!({ "task_id": id, "verdict": "pass", "summary": "looks right", "checks": two_passes(), "_hq_actor": "pr_codex" }),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("cannot verify"), "{err}");
    let task = w.call("task_get", json!({ "id": id })).await.unwrap();
    assert_eq!(task["status"], "ready_for_review");
}

#[tokio::test]
async fn another_session_of_the_same_worker_is_still_the_worker() {
    let w = World::new();
    let id = w.handed_over(&[]).await;
    let err = w
        .call(
            "task_verify",
            json!({ "task_id": id, "verdict": "pass", "summary": "ok", "checks": two_passes(),
                    "_hq_actor": "pr_gemini", "session_ref": "cx-1" }),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("share a session"), "{err}");
}

#[tokio::test]
async fn a_different_agent_passes_it_and_the_verdict_is_on_the_record() {
    let w = World::new();
    let id = w.handed_over(&[]).await;
    let out = w
        .call(
            "task_verify",
            json!({ "task_id": id, "verdict": "pass", "summary": "ran it and read the diff",
                    "checks": two_passes(), "_hq_actor": "pr_gemini", "harness": "gemini-cli" }),
        )
        .await
        .unwrap();
    assert_eq!(out["completed"], true);
    assert_eq!(out["independence"], "different_harness");
    assert_eq!(out["task"]["status"], "complete");

    let verdict =
        w.db.with_conn(|c| t::latest_verdict(c, out["task"]["id"].as_str().unwrap()))
            .unwrap()
            .unwrap();
    assert_eq!(verdict.verifier, "pr_gemini");
    assert_eq!(verdict.level, "peer");
    assert!(verdict.applied);
    assert_eq!(verdict.criteria.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_pass_needs_one_check_per_criterion_with_evidence() {
    let w = World::new();
    let id = w.handed_over(&[]).await;
    let few = w
        .call(
            "task_verify",
            json!({ "task_id": id, "verdict": "pass", "summary": "ok",
                    "checks": [{ "result": "pass", "evidence": "x" }], "_hq_actor": "pr_gemini" }),
        )
        .await
        .unwrap_err();
    assert!(few.to_string().contains("the button shows"), "{few}");

    let failing = w
        .call(
            "task_verify",
            json!({ "task_id": id, "verdict": "pass", "summary": "ok", "_hq_actor": "pr_gemini",
                    "checks": [{ "result": "pass", "evidence": "x" }, { "result": "fail", "evidence": "no file" }] }),
        )
        .await
        .unwrap_err();
    assert!(failing.to_string().contains("send_back"), "{failing}");

    let bare = w
        .call(
            "task_verify",
            json!({ "task_id": id, "verdict": "pass", "summary": "ok", "_hq_actor": "pr_gemini",
                    "checks": [{ "result": "pass", "evidence": "" }, { "result": "pass", "evidence": "y" }] }),
        )
        .await
        .unwrap_err();
    assert!(bare.to_string().contains("evidence"), "{bare}");
}

#[tokio::test]
async fn sending_back_returns_the_task_with_the_feedback() {
    let w = World::new();
    let id = w.handed_over(&[]).await;
    let out = w
        .call(
            "task_verify",
            json!({ "task_id": id, "verdict": "send_back", "_hq_actor": "pr_gemini",
                    "feedback": "The export writes an empty file when the list is empty",
                    "checks": [{ "result": "pass", "evidence": "button shows" }, { "result": "fail", "evidence": "empty file" }] }),
        )
        .await
        .unwrap();
    assert_eq!(out["sent_back"], true);
    assert_eq!(out["task"]["status"], "to_do");

    let cp =
        w.db.with_conn(|c| t::latest_checkpoint(c, &id))
            .unwrap()
            .unwrap();
    assert!(cp.summary.contains("empty file when the list is empty"));
    let comments = w
        .call("task_comment_list", json!({ "task_id": id }))
        .await
        .unwrap();
    assert!(
        comments
            .to_string()
            .contains("empty file when the list is empty")
    );

    // The worker can pick it up again and sees the feedback as where it stands.
    let again = w
        .call(
            "task_pickup",
            json!({ "task_id": id, "actor": "codex", "_hq_actor": "pr_codex" }),
        )
        .await
        .unwrap();
    assert_eq!(again["picked_up"], true);
    assert!(
        again["resume"]["summary"]
            .as_str()
            .unwrap()
            .contains("empty file")
    );
}

#[tokio::test]
async fn a_tier_two_task_is_never_finished_by_an_agent() {
    let w = World::new();
    let id = w.handed_over(&["security"]).await;
    let out = w
        .call(
            "task_verify",
            json!({ "task_id": id, "verdict": "pass", "summary": "reviewed", "checks": two_passes(), "_hq_actor": "pr_gemini" }),
        )
        .await
        .unwrap();
    assert_eq!(out["completed"], false);
    assert_eq!(out["waiting_for"], "owner");
    let task = w.call("task_get", json!({ "id": id })).await.unwrap();
    assert_eq!(task["status"], "ready_for_review");
}

#[tokio::test]
async fn only_work_that_was_handed_over_can_be_verified() {
    let w = World::new();
    let made = w
        .call(
            "task_create",
            json!({ "title": "Not yet", "created_by": "owner" }),
        )
        .await
        .unwrap();
    let err = w
        .call(
            "task_verify",
            json!({ "task_id": made["id"], "verdict": "send_back", "feedback": "x", "_hq_actor": "pr_gemini" }),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not ready_for_review"), "{err}");
}

#[tokio::test]
async fn with_peer_review_on_an_outside_agent_cannot_complete_what_it_worked() {
    let w = World::new();
    w.peer_review(true);
    let made = w
        .call(
            "task_create",
            json!({ "title": "Mine", "created_by": "owner" }),
        )
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    let claim = w
        .call(
            "task_claim",
            json!({ "task_id": id, "actor": "codex", "_hq_actor": "pr_codex" }),
        )
        .await
        .unwrap();
    let lease = claim["lease"].clone();
    let out = w
        .call(
            "task_update",
            json!({ "id": id, "status": "complete", "_hq_actor": "pr_codex", "lease": lease }),
        )
        .await
        .unwrap();
    assert_eq!(out["status"], "ready_for_review");
    assert_eq!(out["verification_queued"], true);

    // The owner is never held back.
    let owner = w
        .call("task_update", json!({ "id": id, "status": "complete" }))
        .await
        .unwrap();
    assert_eq!(owner["status"], "complete");
}

#[tokio::test]
async fn with_peer_review_off_nothing_changes_for_an_outside_agent() {
    let w = World::new();
    let made = w
        .call(
            "task_create",
            json!({ "title": "Mine", "created_by": "owner" }),
        )
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    let claim = w
        .call(
            "task_claim",
            json!({ "task_id": id, "actor": "codex", "_hq_actor": "pr_codex" }),
        )
        .await
        .unwrap();
    let lease = claim["lease"].clone();
    let out = w
        .call(
            "task_update",
            json!({ "id": id, "status": "complete", "_hq_actor": "pr_codex", "lease": lease }),
        )
        .await
        .unwrap();
    assert_eq!(out["status"], "complete");
}
