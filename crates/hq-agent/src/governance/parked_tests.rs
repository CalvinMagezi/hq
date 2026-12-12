use std::sync::Arc;

use hq_db::Database;
use hq_db::value_items;
use serde_json::json;

use super::super::owner_approval::{AskedBecause, OwnerApproval};

fn private_approval_key_dir() {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    // SAFETY: set once to the same value before any approval is signed.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", dir.path().join("config.yaml")) };
}

fn approval(scope: &str) -> (Arc<Database>, Arc<OwnerApproval>) {
    private_approval_key_dir();
    let db = Arc::new(Database::open_memory().unwrap());
    let approval = OwnerApproval::new(db.clone(), scope);
    (db, approval)
}

fn newest_request(db: &Database) -> String {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT id FROM value_items ORDER BY rowid DESC LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )?)
    })
    .unwrap()
}

#[tokio::test]
async fn an_unanswered_call_is_parked_and_the_model_is_told_to_carry_on() {
    let (db, approval) = approval("web:t1");
    let args = json!({"command": "ls /tmp", "_hq_caller_session": "s-1"});
    let text = approval.check("bash", &args).await.unwrap();
    assert!(text.contains("Waiting for the owner"), "{text}");
    assert!(text.contains("Carry on"), "{text}");
    assert!(!text.contains("make exactly the same call again"), "{text}");
    let parked = hq_db::parked_calls::list_parked(&db).unwrap();
    assert_eq!(parked.len(), 1);
    assert_eq!(parked[0].tool, "bash");
    assert_eq!(parked[0].args_json, r#"{"command":"ls /tmp"}"#);
}

#[tokio::test]
async fn a_chat_that_cannot_be_resumed_keeps_the_ask_again_words() {
    let (db, approval) = approval("relay:telegram:42");
    let text = approval
        .check("bash", &json!({"command": "ls"}))
        .await
        .unwrap();
    assert!(text.contains("make exactly the same call again"), "{text}");
    assert!(hq_db::parked_calls::list_parked(&db).unwrap().is_empty());
}

#[tokio::test]
async fn an_approval_after_parking_runs_the_call_once_with_the_same_arguments() {
    let (db, approval) = approval("web:t1");
    let args = json!({"command": "echo hi"});
    approval.check("bash", &args).await.unwrap();
    assert!(value_items::approve_by_id(&db, &newest_request(&db)).unwrap());
    let other = json!({"command": "echo bye"});
    assert!(
        approval.check("bash", &other).await.is_some(),
        "other arguments"
    );
    assert!(
        approval.check("bash", &args).await.is_none(),
        "approved call runs"
    );
    assert!(
        approval.check("bash", &args).await.is_some(),
        "and only once"
    );
}

#[tokio::test]
async fn a_call_parked_in_a_clean_chat_does_not_run_once_the_chat_is_tainted() {
    let (db, approval) = approval("web:t1");
    let args = json!({"command": "echo hi"});
    approval.check("bash", &args).await.unwrap();
    assert!(value_items::approve_by_id(&db, &newest_request(&db)).unwrap());
    let tainted = AskedBecause {
        tainted: true,
        ..AskedBecause::default()
    };
    let text = approval.check_asked("bash", &args, tainted).await.unwrap();
    assert!(text.contains("read outside text after"), "{text}");
}

#[tokio::test]
async fn a_call_parked_in_a_tainted_chat_runs_when_approved_and_still_tainted() {
    let (db, approval) = approval("web:t1");
    let args = json!({"command": "echo hi"});
    let tainted = AskedBecause {
        tainted: true,
        ..AskedBecause::default()
    };
    approval.check_asked("bash", &args, tainted).await.unwrap();
    assert!(value_items::approve_by_id(&db, &newest_request(&db)).unwrap());
    assert!(approval.check_asked("bash", &args, tainted).await.is_none());
}
