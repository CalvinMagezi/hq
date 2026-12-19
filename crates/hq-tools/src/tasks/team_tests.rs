//! A launched member keeps its own lease alive, saves the state of its work as a checkpoint, and a
//! lead reads that state while the member is still running.

use super::*;
use hq_db::harness_sessions_registry::{self as registry, NewSession, Placement};
use hq_db::tasks as t;
use serde_json::{Value, json};

const ARG: &str = crate::harness_session::CALLER_SESSION_ARG;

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

    /// A task, and a running session that holds a lease on it. `parent` makes it a sub-task.
    async fn member(&self, session: &str, parent: Option<&str>) -> String {
        let mut args = json!({ "title": format!("work of {session}"), "created_by": "hq" });
        if let Some(parent) = parent {
            args["parent_id"] = json!(parent);
        }
        let made = self.call("task_create", args).await.unwrap();
        let id = made["id"].as_str().unwrap().to_string();
        let task = id.clone();
        self.db
            .with_conn(|c| {
                registry::insert(
                    c,
                    &NewSession {
                        id: session,
                        harness: "claude-code",
                        label: session,
                        cwd: "/t",
                        mission_id: Some(&task),
                        placement: Placement {
                            host: "native",
                            agent_name: session,
                            workspace_id: "w",
                            pane_id: "p",
                        },
                        purpose: None,
                    },
                )?;
                t::open_for_session(c, &task, session, session, "claude-code", "", "")?;
                Ok(())
            })
            .unwrap();
        id
    }
}

#[tokio::test]
async fn a_member_heartbeats_its_own_lease_with_no_token_and_its_lead_reads_the_checkpoint() {
    let w = World::new();
    let lead_task = w.member("hs-lead", None).await;
    let member_task = w.member("hs-1", Some(&lead_task)).await;

    // The token is not needed, and a token a model invents changes nothing: the lease is found by
    // the session id HQ proved.
    let beat = w
        .call(
            "task_heartbeat",
            json!({
                ARG: "hs-1",
                "lease": "hql_not_a_real_token",
                "checkpoint": {
                    "summary": "parsed the three inputs",
                    "next_step": "write the comparison table",
                    "open_questions": "is 2025 data enough?"
                }
            }),
        )
        .await
        .unwrap();
    assert_eq!(beat["ok"], true);
    assert_eq!(beat["checkpoint_saved"], true);

    // A lead reads the member's next step mid-flight.
    let history = w
        .call("task_history", json!({ ARG: "hs-lead", "id": member_task }))
        .await
        .unwrap();
    assert_eq!(history["state"]["next_step"], "write the comparison table");
    assert_eq!(history["state"]["open_questions"], "is 2025 data enough?");
    assert_eq!(history["held_by"][0]["session"], "hs-1");

    // A session outside the team cannot read it.
    w.member("hs-stranger", None).await;
    let refused = w
        .call(
            "task_history",
            json!({ ARG: "hs-stranger", "id": member_task }),
        )
        .await;
    assert!(refused.is_err(), "{refused:?}");
}

#[tokio::test]
async fn a_member_releases_its_own_lease_and_only_that_one() {
    let w = World::new();
    let a = w.member("hs-a", None).await;
    let b = w.member("hs-b", None).await;

    let out = w
        .call(
            "task_release",
            json!({ ARG: "hs-a", "status": "ready_for_review", "summary": "done, note written" }),
        )
        .await
        .unwrap();
    assert_eq!(out["released"], true);
    assert_eq!(out["task"]["status"], "ready_for_review");

    // The release is the state of the work, and the other member's lease is untouched.
    let history = w
        .call("task_history", json!({ ARG: "hs-b", "id": a }))
        .await;
    assert!(history.is_err(), "hs-b is not on hs-a's team");
    let b_lease = w.db.with_conn(|c| t::lease_for_session(c, "hs-b")).unwrap();
    assert!(b_lease.is_some_and(|l| l.task_id == b));
    // Once released it holds no lease, so there is nothing more to heartbeat.
    let again = w.call("task_heartbeat", json!({ ARG: "hs-a" })).await;
    assert!(again.is_err());
}

#[tokio::test]
async fn a_caller_with_no_session_and_no_token_is_still_refused() {
    let w = World::new();
    for tool in ["task_heartbeat", "task_release"] {
        let err = w.call(tool, json!({})).await.unwrap_err().to_string();
        assert!(err.contains("lease is required"), "{tool}: {err}");
    }
}
