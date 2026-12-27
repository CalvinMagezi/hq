//! An opened computer under governance: the cards that come off, and the ones that stay.

use super::super::*;
use async_trait::async_trait;
use hq_core::types::ToolResult;
use hq_tools::host_run::{MARKER_ARG, TOOL};
use serde_json::{Value, json};
use std::sync::Arc;

struct Named(&'static str);

#[async_trait]
impl AgentTool for Named {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "test tool"
    }
    fn parameters(&self) -> Value {
        json!({})
    }
    async fn execute(&self, _id: &str, args: Value) -> anyhow::Result<ToolResult> {
        Ok(crate::coding::text_result(args.to_string()))
    }
}

fn chat(open: &[&str]) -> ToolGuardian {
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let approval = OwnerApproval::new(db, "web:t1");
    approval
        .opened_for_test
        .set(open.iter().map(|h| h.to_string()).collect())
        .unwrap();
    let mut g = ToolGuardian::new(
        vec![std::env::temp_dir()],
        SecurityProfile::Guarded,
        PermissionMode::Default,
    );
    g.set_owner_approval(Some(approval));
    g
}

fn command(host: &str, argv: &[&str]) -> Value {
    json!({ "host": host, "cwd": "/root", "argv": argv })
}

async fn call(g: &ToolGuardian, args: &Value) -> String {
    let out = g
        .govern(Box::new(Named(TOOL)))
        .execute("1", args.clone())
        .await
        .unwrap();
    out.content[0].text.clone()
}

fn asked(text: &str) -> bool {
    text.contains("Waiting for the owner")
}

fn marked(text: &str, args: &Value) -> bool {
    serde_json::from_str::<Value>(text)
        .is_ok_and(|seen| seen[MARKER_ARG] == json!(hq_core::approval_key::args_digest(args)))
}

const INSTALL: &[&str] = &["apt-get", "install", "-y", "ripgrep"];

#[tokio::test]
async fn a_command_on_an_opened_computer_runs_with_the_mark_a_yes_would_give() {
    let g = chat(&["box"]);
    let args = command("box", INSTALL);
    let got = call(&g, &args).await;
    assert!(marked(&got, &args), "{got}");
    // The same words on a computer that is not open still ask.
    assert!(asked(&call(&g, &command("laptop", INSTALL)).await));
    assert!(asked(&call(&chat(&[]), &args).await));
}

#[tokio::test]
async fn an_opened_computer_still_asks_before_a_delete_or_a_tap() {
    let g = chat(&["box"]);
    for argv in [
        &["rm", "-rf", "/etc/apt"][..],
        &["adb", "shell", "input", "tap", "1", "2"],
    ] {
        assert!(asked(&call(&g, &command("box", argv)).await), "{argv:?}");
    }
}

#[tokio::test]
async fn a_turn_hq_started_by_itself_gets_nothing_from_it() {
    let g = chat(&["box"]);
    g.taint().set_unattended();
    let got = call(&g, &command("box", INSTALL)).await;
    assert!(!got.contains(MARKER_ARG), "{got}");
}
