//! The send, resume and link tools turn work down for a used helper before the owner is asked.

use std::sync::Arc;

use hq_db::Database;
use hq_db::harness_sessions_registry::settle::{DoneReport, store_done_report};
use hq_db::task_outcomes::{TaskOutcome, insert};
use hq_tool_api::registry::HqTool;
use serde_json::json;

use super::{HarnessSessionLinkTool, HarnessSessionResumeTool, HarnessSessionSendTool};
use crate::harness_session::owner_note::db_with_session;

#[tokio::test]
async fn a_finished_heavy_helper_is_not_given_new_work() {
    let db: Arc<Database> = db_with_session(Some("tk-1"));
    db.with_conn(|c| {
        hq_db::tasks::create_task(
            c,
            "tk-2",
            "in-1",
            &hq_db::tasks::NewTask {
                title: "Send the reminders",
                created_by: "test",
                ..Default::default()
            },
        )?;
        let mut call = TaskOutcome::now("hs-1", 0, "m", "claude", "harness");
        call.input_tokens = Some(150_000);
        insert(c, &call)?;
        store_done_report(c, "hs-1", &DoneReport::default())
    })
    .unwrap();
    let send = HarnessSessionSendTool {
        db: db.clone(),
        chat: None,
    };
    let resume = HarnessSessionResumeTool {
        db: db.clone(),
        chat: None,
    };
    let link = HarnessSessionLinkTool {
        db: db.clone(),
        chat: None,
    };
    let refused = |v: hq_core::types::ValidationResult| v != hq_core::types::ValidationResult::ok();

    assert!(refused(
        send.validate(&json!({ "session_id": "hs-1", "text": "now the reminders" }))
            .await
    ));
    // Keys answer a screen; they give the helper no new work.
    assert!(!refused(
        send.validate(&json!({ "session_id": "hs-1", "keys": ["esc"] }))
            .await
    ));
    assert!(refused(
        resume
            .validate(&json!({ "session_id": "hs-1", "prompt": "now the reminders" }))
            .await
    ));
    assert!(!refused(
        resume.validate(&json!({ "session_id": "hs-1" })).await
    ));
    let moving = json!({ "session_id": "hs-1", "task_id": "tk-2", "continue": true });
    assert!(refused(link.validate(&moving).await));
    let bookkeeping = json!({ "session_id": "hs-1", "task_id": "tk-2" });
    assert!(!refused(link.validate(&bookkeeping).await));
}
