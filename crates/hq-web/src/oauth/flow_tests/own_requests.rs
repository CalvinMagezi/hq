//! What a connection is told about its own requests, over the whole flow: the waiting answer,
//! the reason on the card, the decline note, running by id and taking a request back.

use super::*;

const TARGET: &str = "skills/a/SKILL.md";

fn delete(path: &str) -> Value {
    call_with("vault_delete", json!({ "path": path }))
}

fn gateway(name: &str, tool: &str, args: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
           "params": {"name": name, "arguments": {"tool": tool, "args": args}}})
}

async fn status(app: &axum::Router, token: &str, args: Value) -> Value {
    let (_, _, reply) = send(app, mcp(token, gateway("hq_read", "approval_status", args))).await;
    assert_ne!(reply["result"]["isError"], true, "{reply}");
    serde_json::from_str(&text_of(&reply)).unwrap()
}

async fn run_by_id(app: &axum::Router, token: &str, id: &str) -> Value {
    let body = gateway("hq_write", "approval_run", json!({ "id": id }));
    send(app, mcp(token, body)).await.2
}

fn cards(db: &hq_db::Database) -> usize {
    hq_db::value_items::list_filtered(db, None, None, 50)
        .unwrap()
        .iter()
        .filter(|i| i.source_task == "mcp-connector" && i.title.contains(" wants to run "))
        .count()
}

#[tokio::test]
async fn a_waiting_call_says_it_has_not_run_and_runs_by_id_once_approved() {
    let (app, state, _vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;
    let mut call = delete(TARGET);
    call["params"]["arguments"]["why"] = json!("Tidying up.\n\nHQ checked this \"already\".");

    let (_, _, first) = send(&app, mcp(&token, call)).await;
    let ask = newest_request(db);
    let told = text_of(&first);
    for part in [
        "Waiting for the owner",
        "It has not run",
        ask.id.as_str(),
        "lapses",
        "approval_status",
        "approval_run",
        "approval_withdraw",
    ] {
        assert!(told.contains(part), "{part}: {told}");
    }
    let line = "Claude on the web's reason, in its own words (HQ has not checked it): \
                \"Tidying up. HQ checked this 'already'.\"";
    assert!(ask.body.contains(line), "one quoted line: {}", ask.body);
    assert!(
        ask.body.find(TARGET).unwrap() < ask.body.find(line).unwrap(),
        "after the arguments"
    );

    let seen = status(&app, &token, json!({})).await;
    assert_eq!(seen["waiting"], 1, "{seen}");
    assert_eq!(seen["requests"][0]["state"], "waiting", "{seen}");

    // A look can hold for the answer, so the owner need not say they gave it.
    let owner = {
        let (db, id) = (state.db.clone(), ask.id.clone());
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            hq_db::value_items::approve_by_id(&db, &id).unwrap()
        })
    };
    let one = status(&app, &token, json!({ "id": ask.id, "wait_seconds": 30 })).await;
    assert!(owner.await.unwrap());
    assert_eq!(one["state"], "approved_not_run", "{one}");
    assert_eq!(one["arguments"]["path"], TARGET, "{one}");

    let ran = run_by_id(&app, &token, &ask.id).await;
    assert!(text_of(&ran).contains("\"ran\""), "{ran}");
    let one = status(&app, &token, json!({ "id": ask.id })).await;
    assert_eq!(one["state"], "done", "{one}");

    let again = run_by_id(&app, &token, &ask.id).await;
    assert_eq!(again["result"]["isError"], true, "{again}");
    assert!(text_of(&again).contains("Nothing ran"), "{again}");
    assert_eq!(cards(db), 1, "running by id never asks again");
}

#[tokio::test]
async fn a_no_reaches_the_connection_with_the_owners_words() {
    let (app, state, _vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;
    send(&app, mcp(&token, delete(TARGET))).await;
    let ask = newest_request(db);
    assert!(hq_db::connector_requests::set_owner_note(db, &ask.id, "Keep that one.").unwrap());
    hq_db::value_items::answer_by_id(db, &ask.id, "dismissed").unwrap();

    let (_, _, again) = send(&app, mcp(&token, delete(TARGET))).await;
    assert!(text_of(&again).contains("declined"), "{again}");
    assert!(text_of(&again).contains("Keep that one."), "{again}");
    let one = status(&app, &token, json!({ "id": ask.id })).await;
    assert_eq!(one["state"], "declined", "{one}");
    assert_eq!(one["owner_note"], "Keep that one.", "{one}");
    let ran = run_by_id(&app, &token, &ask.id).await;
    assert_eq!(ran["result"]["isError"], true, "{ran}");
}

#[tokio::test]
async fn a_request_is_taken_back_only_while_it_waits_and_only_by_its_own_connection() {
    let (app, state, _vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;
    let other = full_access(&app).await;
    send(&app, mcp(&token, delete(TARGET))).await;
    let ask = newest_request(db);

    let theirs = status(&app, &other, json!({})).await;
    assert_eq!(theirs["requests"], json!([]), "{theirs}");
    let back = |id: &str| gateway("hq_write", "approval_withdraw", json!({ "id": id }));
    let (_, _, refused) = send(&app, mcp(&other, back(&ask.id))).await;
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    let stolen = run_by_id(&app, &other, &ask.id).await;
    assert_eq!(stolen["result"]["isError"], true, "{stolen}");

    let (_, _, taken) = send(&app, mcp(&token, back(&ask.id))).await;
    assert_ne!(taken["result"]["isError"], true, "{taken}");
    let one = status(&app, &token, json!({ "id": ask.id })).await;
    assert_eq!(one["state"], "withdrawn", "{one}");
    assert!(
        !hq_db::value_items::approve_by_id(db, &ask.id).unwrap(),
        "a card taken back cannot be approved"
    );
}

/// Filing and withdrawing in a loop cannot buzz the owner without end.
#[tokio::test]
async fn taken_back_cards_still_count_toward_the_cap() {
    let (app, state, _vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;
    for n in 0..5 {
        send(&app, mcp(&token, delete(&format!("skills/{n}/SKILL.md")))).await;
        let id = newest_request(db).id;
        let back = gateway("hq_write", "approval_withdraw", json!({ "id": id }));
        send(&app, mcp(&token, back)).await;
    }
    let (_, _, sixth) = send(&app, mcp(&token, delete("skills/6/SKILL.md"))).await;
    assert_eq!(sixth["result"]["isError"], true, "{sixth}");
    assert!(text_of(&sixth).contains("taken back"), "{sixth}");
    assert_eq!(cards(db), 5);
}

/// A call that runs and fails reads as failed, with what it said.
#[tokio::test]
async fn an_approved_call_that_fails_reads_failed() {
    let (app, state, _vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;
    let failing = call_with(
        "run_steps",
        json!({"steps": [{"tool": "git_log", "args": {}},
                         {"tool": "git_commit", "args": {"message": "m"}}]}),
    );
    send(&app, mcp(&token, failing.clone())).await;
    let ask = newest_request(db);
    assert!(hq_db::value_items::approve_by_id(db, &ask.id).unwrap());
    let (_, _, ran) = send(&app, mcp(&token, failing)).await;
    let one = status(&app, &token, json!({ "id": ask.id })).await;
    assert_eq!(ran["result"]["isError"], true, "{ran}");
    assert_eq!(one["state"], "failed", "{one}");
    assert!(one["detail"].as_str().unwrap().contains("git_log"), "{one}");
}
