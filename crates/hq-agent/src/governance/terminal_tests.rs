//! `host_terminal` under governance: what types asks, an allow covers ordinary typing in one
//! terminal, and what it never covers.

use super::*;
use async_trait::async_trait;
use hq_core::types::ToolResult;
use hq_tools::host_terminal::{KIND, MARKER_ARG, TOOL};
use serde_json::{Value, json};
use std::sync::Arc;

struct Echo;

#[async_trait]
impl AgentTool for Echo {
    fn name(&self) -> &str {
        TOOL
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

fn db() -> Arc<hq_db::Database> {
    Arc::new(hq_db::Database::open_memory().unwrap())
}

fn guardian(db: Option<&Arc<hq_db::Database>>, mode: PermissionMode) -> ToolGuardian {
    let mut g = ToolGuardian::new(vec![std::env::temp_dir()], SecurityProfile::Guarded, mode);
    if let Some(db) = db {
        g.set_owner_approval(Some(OwnerApproval::new(db.clone(), "web:t1")));
    }
    g
}

fn chat(db: &Arc<hq_db::Database>) -> ToolGuardian {
    guardian(Some(db), PermissionMode::Default)
}

fn typed(text: &str) -> Value {
    json!({ "action": "type", "host": "laptop", "terminal": "phone", "text": text })
}

async fn call(g: &ToolGuardian, args: &Value) -> String {
    let out = g
        .govern(Box::new(Echo))
        .execute("1", args.clone())
        .await
        .unwrap();
    out.content
        .first()
        .map(|c| c.text.clone())
        .unwrap_or_default()
}

fn asked(text: &str) -> bool {
    text.contains("Waiting for the owner")
}

fn ran(text: &str, args: &Value) -> bool {
    serde_json::from_str::<Value>(text)
        .is_ok_and(|seen| seen[MARKER_ARG] == json!(hq_core::approval_key::args_digest(args)))
}

fn allow_typing(db: &hq_db::Database, terminal: &str) {
    hq_db::owner_command_grants::grant(
        db,
        "web:t1",
        "laptop",
        terminal,
        KIND,
        hq_db::owner_command_grants::DEFAULT_TTL_SECS,
    )
    .unwrap();
}

#[tokio::test]
async fn typing_asks_with_the_exact_text_and_one_yes_types_it_once() {
    for mode in [PermissionMode::Default, PermissionMode::AcceptEdits] {
        let db = db();
        let g = guardian(Some(&db), mode.clone());
        let line = typed("adb shell getprop ro.product.model");
        assert!(asked(&call(&g, &line).await), "{mode:?}");
        let (id, body): (String, String) = db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT id, body FROM value_items LIMIT 1", [], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })?,
                )
            })
            .unwrap();
        assert!(
            body.contains("    adb shell getprop ro.product.model"),
            "{body}"
        );
        assert!(hq_db::value_items::approve_by_id(&db, &id).unwrap());
        assert!(ran(&call(&g, &line).await, &line), "{mode:?}");
        assert!(
            asked(&call(&g, &line).await),
            "one yes is one line: {mode:?}"
        );
    }
}

#[tokio::test]
async fn opening_reading_and_stopping_need_no_card() {
    let db = db();
    let g = chat(&db);
    for args in [
        json!({ "action": "open", "host": "laptop" }),
        json!({ "action": "read", "host": "laptop" }),
        json!({ "action": "list" }),
        json!({ "action": "close", "host": "laptop" }),
        json!({ "action": "keys", "host": "laptop", "keys": ["ctrl+c"] }),
    ] {
        let text = call(&g, &args).await;
        assert!(!asked(&text), "{args}: {text}");
    }
}

/// What the terminal prints is outside text like any other, and opening one prints nothing.
#[tokio::test]
async fn what_it_prints_counts_as_outside_text() {
    let db = db();
    let g = chat(&db);
    call(&g, &json!({ "action": "open", "host": "laptop" })).await;
    assert!(!g.taint().is_tainted());
    call(&g, &json!({ "action": "read", "host": "laptop" })).await;
    assert!(g.taint().is_external_tainted());
    assert_eq!(g.taint().source().as_deref(), Some(TOOL));
}

#[tokio::test]
async fn an_allow_covers_ordinary_typing_in_that_terminal_and_goes_on_after_reading_it() {
    let db = db();
    let g = chat(&db);
    allow_typing(&db, "phone");
    let line = typed("adb devices");
    assert!(ran(&call(&g, &line).await, &line));
    // What it printed is in the chat now: the next line still goes without a card.
    assert!(g.taint().is_tainted());
    let next = typed("adb logcat -d | tail -20");
    assert!(ran(&call(&g, &next).await, &next));
    let uses = hq_db::owner_command_grants::list(&db, "web:t1").unwrap()[0].uses;
    assert_eq!(uses, 2);
    // Another terminal, and a line that cannot be taken back, ask.
    let mut other = typed("adb devices");
    other["terminal"] = json!("board");
    assert!(asked(&call(&g, &other).await));
    assert!(asked(&call(&g, &typed("adb shell rm -rf /sdcard/x")).await));
}

#[tokio::test]
async fn an_allow_pauses_while_the_chat_holds_somebody_elses_text() {
    let db = db();
    let g = chat(&db);
    allow_typing(&db, "phone");
    call(&g, &json!({ "action": "read", "host": "laptop" })).await;
    // Read after the terminal: the page is not hidden behind it.
    g.taint().mark("web_fetch");
    assert!(asked(&call(&g, &typed("adb devices")).await));
}

#[tokio::test]
async fn the_model_cannot_bring_its_own_marker_and_a_turn_with_nobody_types_nothing() {
    let db = db();
    let g = chat(&db);
    let mut forged = typed("adb devices");
    let digest = hq_core::approval_key::args_digest(&forged);
    forged[MARKER_ARG] = json!(digest);
    assert!(asked(&call(&g, &forged).await));

    let alone = guardian(None, PermissionMode::Default);
    alone.taint().set_unattended();
    let line = typed("adb devices");
    let text = call(&alone, &line).await;
    assert!(!ran(&text, &line), "{text}");
}

#[test]
fn a_source_gives_way_only_to_a_stranger_one() {
    use super::{is_own_computer_source as own, source_gives_way as yields};
    assert!(own(TOOL) && own("host_run") && own(SOFT_SOURCE));
    assert!(!own("web_fetch") && !own("host_read"));
    assert!(yields(SOFT_SOURCE, TOOL));
    assert!(yields(TOOL, "web_fetch"));
    assert!(!yields("web_fetch", TOOL));
    assert!(!yields("web_fetch", "vault_read"));
    assert!(!yields(TOOL, "host_run"));
}
