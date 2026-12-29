//! `e2e`'s `page` action reads a file: every test of one is the owner's yes, and the gate judges
//! its `path` as it judges `read_file`'s.

use super::*;
use async_trait::async_trait;
use hq_core::types::ToolResult;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

struct Browser;

#[async_trait]
impl AgentTool for Browser {
    fn name(&self) -> &str {
        hq_tools::e2e::TOOL
    }
    fn description(&self) -> &str {
        "test tool"
    }
    fn parameters(&self) -> Value {
        json!({})
    }
    async fn execute(&self, _id: &str, args: Value) -> anyhow::Result<ToolResult> {
        // The real tool refuses without what only an approved card adds.
        hq_tools::owner_attestation::require(&args)?;
        Ok(crate::coding::text_result("opened".to_string()))
    }
}

async fn page(g: &ToolGuardian, path: &Path) -> String {
    let out = g
        .govern(Box::new(Browser))
        .execute("1", json!({ "action": "page", "path": path }))
        .await
        .unwrap();
    out.content[0].text.clone()
}

fn newest_card(db: &hq_db::Database) -> String {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT id FROM value_items WHERE dedup_key LIKE '%:e2e:%' ORDER BY rowid DESC LIMIT 1",
            [],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

fn guardian(root: &Path, db: &Arc<hq_db::Database>) -> ToolGuardian {
    let mut g = ToolGuardian::new(
        vec![root.to_path_buf()],
        SecurityProfile::Guarded,
        PermissionMode::Default,
    );
    g.set_owner_approval(Some(OwnerApproval::new(db.clone(), "web:t1")));
    g
}

#[tokio::test]
async fn every_test_of_a_page_file_waits_for_the_owner() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let g = guardian(&root, &db);
    let file = root.join("order.html");

    let first = page(&g, &file).await;
    assert!(first.contains("Waiting for the owner"), "{first}");
    assert!(hq_db::value_items::approve_by_id(&db, &newest_card(&db)).unwrap());
    assert_eq!(page(&g, &file).await, "opened");
    // The yes was for one test.
    let again = page(&g, &file).await;
    assert!(again.contains("Waiting for the owner"), "{again}");
    // Nothing that lifts other cards lifts this one.
    let call = json!({ "action": "page", "path": file });
    assert!(super::tainted_calls::always_ask_reason(hq_tools::e2e::TOOL, &call).is_some());
}

#[tokio::test]
async fn a_page_file_is_judged_like_a_read_of_it() {
    let folder = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let g = guardian(&root, &db);

    let outside = page(&g, &elsewhere.path().join("order.html")).await;
    assert!(outside.contains("Waiting for the owner"), "{outside}");
    let key = page(&g, &root.join("id_ed25519")).await;
    assert!(!key.contains("Waiting") && key != "opened", "{key}");
}
