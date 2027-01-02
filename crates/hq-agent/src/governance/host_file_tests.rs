//! `host_file` under governance: bringing a file in asks nobody, a new file in the owner's own
//! folders goes without a card in a chat with only their own text, and everything else asks.

use super::*;
use async_trait::async_trait;
use hq_core::types::ToolResult;
use hq_tools::host_file::{MARKER_ARG, TOOL};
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

fn chat(mode: PermissionMode) -> ToolGuardian {
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let mut g = ToolGuardian::new(vec![std::env::temp_dir()], SecurityProfile::Guarded, mode);
    g.set_owner_approval(Some(OwnerApproval::new(db, "web:t1")));
    g
}

fn put(path: &str) -> Value {
    json!({ "action": "put", "host": "laptop", "file": "_media/web/a.bin", "path": path })
}

async fn call(g: &ToolGuardian, tool: &'static str, args: &Value) -> String {
    let out = g
        .govern(Box::new(Named(tool)))
        .execute("1", args.clone())
        .await
        .unwrap();
    out.content[0].text.clone()
}

fn asked(text: &str) -> bool {
    text.contains("Waiting for the owner")
}

fn wrote(text: &str, args: &Value) -> bool {
    serde_json::from_str::<Value>(text)
        .is_ok_and(|seen| seen[MARKER_ARG] == json!(hq_core::approval_key::args_digest(args)))
}

#[tokio::test]
async fn a_new_file_goes_without_a_card_and_replacing_one_asks_in_every_mode() {
    for mode in [PermissionMode::Default, PermissionMode::AcceptEdits] {
        let g = chat(mode.clone());
        let new = put("~/lab/a.bin");
        assert!(wrote(&call(&g, TOOL, &new).await, &new), "{mode:?}");
        let mut over = new.clone();
        over["replace"] = json!(true);
        assert!(asked(&call(&g, TOOL, &over).await), "{mode:?}");
        assert!(asked(&call(&g, TOOL, &put("~/.zshrc")).await), "{mode:?}");
    }
}

#[tokio::test]
async fn sending_between_computers_is_judged_like_putting_a_file() {
    let g = chat(PermissionMode::Default);
    let send = |to: &str| {
        json!({ "action": "send", "host": "laptop", "path": "~/lab/field",
                "to_host": "tablet", "to_path": to })
    };
    let new = send("~/lab/field");
    assert!(wrote(&call(&g, TOOL, &new).await, &new));
    assert!(asked(&call(&g, TOOL, &send("~/.zshrc")).await));
    let mut over = new.clone();
    over["replace"] = json!(true);
    assert!(asked(&call(&g, TOOL, &over).await));
}

#[tokio::test]
async fn a_marker_from_the_model_is_worth_nothing() {
    let g = chat(PermissionMode::Default);
    let mut args = put("~/.zshrc");
    args[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&args));
    assert!(asked(&call(&g, TOOL, &args).await));
}

#[tokio::test]
async fn a_look_around_the_owners_computers_does_not_make_a_new_file_ask() {
    let g = chat(PermissionMode::Default);
    let get = json!({ "action": "get", "host": "laptop", "path": "~/Desktop/shot.png" });
    let brought = call(&g, TOOL, &get).await;
    assert!(
        !asked(&brought) && !brought.contains(MARKER_ARG),
        "{brought}"
    );
    assert!(
        g.taint().is_tainted(),
        "what came from a computer is outside text"
    );
    let new = put("~/lab/a.bin");
    assert!(wrote(&call(&g, TOOL, &new).await, &new));
}

#[tokio::test]
async fn after_somebody_elses_text_a_new_file_asks_and_bringing_one_in_does_not() {
    let g = chat(PermissionMode::Default);
    call(&g, "web_fetch", &json!({ "url": "https://example.com" })).await;
    assert!(asked(&call(&g, TOOL, &put("~/lab/a.bin")).await));
    let get = json!({ "action": "get", "host": "laptop", "path": "~/Desktop/shot.png" });
    assert!(!asked(&call(&g, TOOL, &get).await));
}
