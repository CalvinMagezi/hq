use super::*;
use serde_json::{Value, json};

async fn call(tools: &[Box<dyn hq_tool_api::registry::HqTool>], name: &str, args: Value) -> Value {
    tools
        .iter()
        .find(|t| t.name() == name)
        .unwrap()
        .execute(args)
        .await
        .unwrap()
}

#[tokio::test]
async fn an_id_given_as_a_name_is_that_list_and_lists_come_in_pages() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
    let tools = create_task_tools(
        dir.path().to_path_buf(),
        vault,
        Arc::new(Database::open_memory().unwrap()),
    );
    let first = call(&tools, "task_create", json!({"title": "one"})).await;
    let list = first["initiative_id"].as_str().unwrap().to_string();
    let by_id = call(
        &tools,
        "task_create",
        json!({"title": "two", "initiative": list}),
    )
    .await;
    assert_eq!(by_id["initiative_id"], list.as_str());

    for name in ["Alpha", "Beta"] {
        call(
            &tools,
            "task_create",
            json!({"title": "x", "initiative": name}),
        )
        .await;
    }
    let page = call(&tools, "initiative_list", json!({"limit": 2})).await;
    assert_eq!(
        (page["total"].clone(), page["has_more"].clone()),
        (json!(3), json!(true))
    );
    let rest = call(
        &tools,
        "initiative_list",
        json!({"limit": 2, "offset": page["next_offset"]}),
    )
    .await;
    assert_eq!(rest["initiatives"].as_array().unwrap().len(), 1);
    assert_eq!(rest["has_more"], false);

    // A merge is only counted until it is asked for, and filing by the old name follows it.
    let args = json!({"from": "PERSONAL-ALPHA", "into": "PERSONAL-INBOX"});
    let plan = call(&tools, "initiative_merge", args).await;
    assert_eq!(
        (plan["tasks"].clone(), plan["applied"].clone()),
        (json!(1), json!(false))
    );
    let args = json!({"from": "PERSONAL-ALPHA", "into": "PERSONAL-INBOX", "apply": true});
    call(&tools, "initiative_merge", args).await;
    let after = call(
        &tools,
        "task_create",
        json!({"title": "three", "initiative": "Alpha"}),
    )
    .await;
    assert_eq!(after["initiative_id"], list.as_str());
}
