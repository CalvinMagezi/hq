//! `run_steps` over the connector: one card for a list of calls, bound to exactly that list.

use super::*;

fn steps(list: &[(&str, Value)]) -> Value {
    let list: Vec<Value> = list
        .iter()
        .map(|(tool, args)| json!({"tool": tool, "args": args}))
        .collect();
    call_with("run_steps", json!({ "steps": list }))
}

fn requests(db: &hq_db::Database) -> usize {
    hq_db::value_items::list_filtered(db, None, None, 50)
        .unwrap()
        .iter()
        .filter(|i| i.source_task == "mcp-connector" && i.title.contains(" wants to "))
        .count()
}

fn commit(message: &str) -> Value {
    steps(&[
        ("git_status", json!({})),
        ("git_commit", json!({ "message": message })),
    ])
}

#[tokio::test]
async fn one_approval_runs_the_listed_steps_once() {
    let (app, state, _vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;

    let (_, _, wait) = send(&app, mcp(&token, commit("one"))).await;
    assert!(text_of(&wait).contains("Waiting for the owner"), "{wait}");
    let ask = newest_request(db);
    assert_eq!(ask.title, "Claude on the web wants to run 2 steps");
    for shown in ["1. Git status", "2. Git commit", "Message: one"] {
        assert!(ask.body.contains(shown), "{shown}: {}", ask.body);
    }
    assert_eq!(requests(db), 1, "one card for both calls");

    assert!(hq_db::value_items::approve_by_id(db, &ask.id).unwrap());
    let (_, _, ran) = send(&app, mcp(&token, commit("one"))).await;
    assert_eq!(ran["result"]["isError"], false, "{ran}");
    let out: Value = serde_json::from_str(&text_of(&ran)).unwrap();
    assert_eq!(out["not_run"], 0, "{out}");
    assert_eq!(out["steps"].as_array().unwrap().len(), 2, "{out}");

    let (_, _, again) = send(&app, mcp(&token, commit("one"))).await;
    assert!(text_of(&again).contains("Waiting"), "spent: {again}");
    assert!(hq_db::value_items::approve_by_id(db, &newest_request(db).id).unwrap());
    let (_, _, changed) = send(&app, mcp(&token, commit("two"))).await;
    assert!(
        text_of(&changed).contains("Waiting"),
        "an approval is for that exact list: {changed}"
    );
}

#[tokio::test]
async fn a_step_that_asks_on_its_own_keeps_the_batch_from_being_asked() {
    let (app, state, _vault) = app_and_db();
    let token = full_access(&app).await;
    let mixed = steps(&[
        ("git_status", json!({})),
        ("vault_delete", json!({"path": "skills/a/SKILL.md"})),
    ]);
    let (_, _, refused) = send(&app, mcp(&token, mixed)).await;
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert!(text_of(&refused).contains("on its own"), "{refused}");
    assert_eq!(requests(&state.db), 0);
}

#[tokio::test]
async fn steps_that_need_no_approval_run_at_once_and_a_failure_stops_the_rest() {
    let (app, state, _vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;

    let reads = steps(&[("vault_search", json!({})), ("vault_search", json!({}))]);
    let (_, _, ran) = send(&app, mcp(&token, reads)).await;
    assert_eq!(ran["result"]["isError"], false, "{ran}");
    assert_eq!(requests(db), 0);

    let failing = steps(&[
        ("git_log", json!({})),
        ("git_commit", json!({"message": "m"})),
    ]);
    send(&app, mcp(&token, failing.clone())).await;
    assert!(hq_db::value_items::approve_by_id(db, &newest_request(db).id).unwrap());
    let (_, _, stopped) = send(&app, mcp(&token, failing)).await;
    assert_eq!(stopped["result"]["isError"], true, "{stopped}");
    let out: Value = serde_json::from_str(&text_of(&stopped)).unwrap();
    assert_eq!(out["not_run"], 1, "{out}");
}

#[tokio::test]
async fn hq_read_refuses_a_batch() {
    let (app, state, _vault) = app_and_db();
    let token = full_access(&app).await;
    let mut body = commit("x");
    body["params"]["name"] = json!("hq_read");
    let (_, _, read) = send(&app, mcp(&token, body)).await;
    assert!(
        read["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("hq_write"),
        "{read}"
    );
    assert_eq!(requests(&state.db), 0);
}

#[tokio::test]
async fn a_list_of_skill_changes_is_one_card_and_one_yes() {
    let (app, state, vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;
    let skill = |name: &str| vault.path().join("skills").join(name).join("SKILL.md");
    for name in ["first", "second"] {
        std::fs::create_dir_all(skill(name).parent().unwrap()).unwrap();
        std::fs::write(skill(name), "---\ndescription: \"d\"\n---\nBody\n").unwrap();
    }
    // Longer than an ordinary card holds: a card for this list may carry it.
    let text = format!("---\ndescription: \"d\"\n---\n{}\n", "A rule. ".repeat(600));
    let list = call_with(
        "skill_manage",
        json!({"action": "batch", "changes": [
            {"action": "delete", "name": "first"},
            {"action": "write_file", "name": "second", "content": text},
        ]}),
    );

    let (_, _, wait) = send(&app, mcp(&token, list.clone())).await;
    assert!(text_of(&wait).contains("Waiting for the owner"), "{wait}");
    let ask = newest_request(db);
    assert_eq!(ask.title, "Claude on the web wants to change 2 skills");
    assert_eq!(requests(db), 1, "one card for both changes");
    assert!(skill("first").exists(), "nothing runs before the yes");

    assert!(hq_db::value_items::approve_by_id(db, &ask.id).unwrap());
    let (_, _, ran) = send(&app, mcp(&token, list)).await;
    assert_eq!(ran["result"]["isError"], false, "{ran}");
    assert!(!skill("first").exists());
    assert_eq!(std::fs::read_to_string(skill("second")).unwrap(), text);
}
