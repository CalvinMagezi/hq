//! `task_job` through the tool layer: who may do what, and what a claim says about a job.

use super::*;
use serde_json::json;
use std::path::PathBuf;

const DIGEST: &str = "sha256:1670fb6f399738ebf3e3c0b3c2984736d4ef83d038279e8760c3c59cb8ec4bc2";

fn tools() -> Vec<Box<dyn HqTool>> {
    let vault_path = PathBuf::from("/tmp/test-vault");
    let vault = Arc::new(VaultClient::new(vault_path.clone()).unwrap());
    create_task_tools(
        vault_path,
        vault,
        Arc::new(Database::open_memory().unwrap()),
    )
}

async fn call(
    all: &[Box<dyn HqTool>],
    name: &str,
    args: serde_json::Value,
) -> anyhow::Result<serde_json::Value> {
    all.iter()
        .find(|t| t.name() == name)
        .unwrap()
        .execute(args)
        .await
}

#[tokio::test]
async fn a_job_waits_is_claimed_and_takes_its_result_once() {
    let all = tools();
    let made = call(&all, "task_create", json!({ "title": "Draw layout" }))
        .await
        .unwrap();
    let id = made["display_id"].as_str().unwrap().to_string();
    let set = call(
        &all,
        "task_job",
        json!({ "action": "set", "task_id": id, "needs": ["r1/room.height"], "replay_safe": true }),
    )
    .await
    .unwrap();
    assert_eq!(set["waiting"][0], "r1/room.height has not been recorded");

    let claim = json!({ "task_id": id, "actor": "worker" });
    let refused = call(&all, "task_claim", claim.clone()).await.unwrap_err();
    assert!(
        refused.to_string().contains("this work is waiting"),
        "{refused}"
    );

    let ranked = call(&all, "task_unblocks", json!({})).await.unwrap();
    assert_eq!(ranked["unblocks"][0]["fact"], "r1/room.height");

    let recorded = call(
        &all,
        "task_job",
        json!({ "action": "fact", "name": "r1/room.height", "revision": "as:1", "source": "tape" }),
    )
    .await
    .unwrap();
    assert_eq!(recorded["can_start_now"][0], id.as_str());

    let claimed = call(&all, "task_claim", claim).await.unwrap();
    assert_eq!(claimed["job"]["job"]["fence"], 1);
    let result = json!({
        "action": "result", "task_id": id, "lease": claimed["lease"],
        "key": "k1", "digest": DIGEST, "artifact": "Exports/2027-01/layout.png",
    });
    let first = call(&all, "task_job", result.clone()).await.unwrap();
    assert_eq!(first["status"], "accepted");
    let again = call(&all, "task_job", result).await.unwrap();
    assert_eq!(again["status"], "duplicate");
}

#[tokio::test]
async fn a_helper_cannot_record_evidence_set_rules_or_cancel() {
    let all = tools();
    let helper = crate::harness_session::CALLER_SESSION_ARG;
    for mut args in [
        json!({ "action": "fact", "name": "r1/room.height", "revision": "1", "source": "me" }),
        json!({ "action": "set", "task_id": "x", "needs": [] }),
        json!({ "action": "cancel", "task_id": "x" }),
    ] {
        args[helper] = "hs-1".into();
        let refused = call(&all, "task_job", args).await.unwrap_err().to_string();
        assert!(refused.contains("only the owner"), "{refused}");
    }
    let mut unnamed = json!({ "action": "result", "task_id": "x", "key": "k", "digest": DIGEST });
    unnamed["lease"] = serde_json::Value::Null;
    assert!(call(&all, "task_job", unnamed).await.is_err());
}
