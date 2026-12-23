//! A long queue read through `task_list` with `compact`, and the age table of `task_overview`.

use super::*;
use hq_core::microcompact::PAGE_BUDGET_BYTES;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn tools() -> Vec<Box<dyn HqTool>> {
    let vault_path = PathBuf::from("/tmp/test-vault");
    let vault = Arc::new(VaultClient::new(vault_path.clone()).unwrap());
    let db = Arc::new(Database::open_memory().unwrap());
    create_task_tools(vault_path, vault, db)
}

async fn call(tools: &[Box<dyn HqTool>], name: &str, args: Value) -> Value {
    tools
        .iter()
        .find(|t| t.name() == name)
        .unwrap()
        .execute(args)
        .await
        .unwrap()
}

#[tokio::test]
async fn every_task_of_a_long_queue_arrives_in_pages_that_fit() {
    let tools = tools();
    let many: Vec<Value> = (0..100)
        .map(|n| json!({"title": format!("Task {n} {}", "with a long title ".repeat(6))}))
        .collect();
    for _ in 0..3 {
        // The same titles three times over, on purpose.
        let args = json!({"tasks": many, "defaults": {"allow_duplicate": true}});
        call(&tools, "task_create_many", args).await;
    }

    let mut seen = BTreeSet::new();
    let (mut offset, mut pages) = (0, 0);
    loop {
        let page = call(
            &tools,
            "task_list",
            json!({"compact": true, "offset": offset}),
        )
        .await;
        assert!(page.to_string().len() <= PAGE_BUDGET_BYTES, "{page}");
        assert_eq!(page["columns"][0], "id");
        assert_eq!(page["columns"].as_array().unwrap().len(), 9);
        assert_eq!(page["rows"][0].as_array().unwrap().len(), 9);
        for row in page["rows"].as_array().unwrap() {
            seen.insert(row[0].as_str().unwrap().to_string());
        }
        offset = page["next_offset"].as_u64().unwrap();
        pages += 1;
        if page["has_more"] != true {
            break;
        }
    }
    assert_eq!(seen.len(), 300);
    assert!(pages <= 6, "{pages} pages");
}

#[tokio::test]
async fn the_age_table_lists_initiatives_and_pages() {
    let tools = tools();
    for name in ["Gate", "Water"] {
        call(
            &tools,
            "task_create",
            json!({"title": "One thing", "initiative": name}),
        )
        .await;
    }
    let table = call(&tools, "task_overview", json!({"by_initiative": true})).await;
    assert_eq!(table["total_rows"], 2);
    assert_eq!(table["has_more"], false);
    assert_eq!(table["rows"][0][0], "Gate");
    let rest = call(
        &tools,
        "task_overview",
        json!({"by_initiative": true, "offset": 5}),
    )
    .await;
    assert_eq!(rest["rows"], json!([]));
}
