//! `e2e`'s `page` action reads a file, so the gate judges its `path` as it judges `read_file`'s.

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
    async fn execute(&self, _id: &str, _args: Value) -> anyhow::Result<ToolResult> {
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

#[tokio::test]
async fn a_page_file_is_judged_like_a_read_of_it() {
    let folder = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let mut g = ToolGuardian::new(
        vec![root.clone()],
        SecurityProfile::Guarded,
        PermissionMode::Default,
    );
    g.set_owner_approval(Some(OwnerApproval::new(db, "web:t1")));

    assert_eq!(page(&g, &root.join("order.html")).await, "opened");
    assert!(
        !g.taint().is_tainted(),
        "its own folder is not outside text"
    );
    let outside = page(&g, &elsewhere.path().join("order.html")).await;
    assert!(outside.contains("Waiting for the owner"), "{outside}");
    let key = page(&g, &root.join("id_ed25519")).await;
    assert!(key != "opened", "{key}");
}
