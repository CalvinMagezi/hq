//! A 2026-07-28 connector client: approvals as MCP tasks.

use super::*;

const TASKS: &str = "io.modelcontextprotocol/tasks";

/// A request as a current client sends it, declaring tasks or not.
fn current(token: &str, method: &str, mut params: Value, takes_tasks: bool) -> Request<Body> {
    let extensions = if takes_tasks {
        json!({ TASKS: {} })
    } else {
        json!({})
    };
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": { "extensions": extensions },
    });
    let mut req = Request::post("/mcp")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .header("mcp-protocol-version", "2026-07-28")
        .header("mcp-method", method);
    if let Some(name) = params["name"].as_str().or(params["taskId"].as_str()) {
        req = req.header("mcp-name", name);
    }
    let body = json!({"jsonrpc": "2.0", "id": 5, "method": method, "params": params});
    req.body(Body::from(body.to_string())).unwrap()
}

fn gated(tool: &str, args: Value) -> Value {
    json!({"name": "hq_call", "arguments": {"tool": tool, "args": args}})
}

fn skill(name: &str) -> Value {
    json!({ "path": format!("skills/{name}/SKILL.md") })
}

/// Makes the call and returns the whole reply's result.
async fn called(app: &axum::Router, token: &str, params: Value) -> Value {
    let (status, _, reply) = send(app, current(token, "tools/call", params, true)).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    reply["result"].clone()
}

async fn task(app: &axum::Router, token: &str, method: &str, id: &str) -> Value {
    let (status, _, reply) = send(app, current(token, method, json!({ "taskId": id }), true)).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    reply["result"].clone()
}

fn id_of(result: &Value) -> String {
    result["taskId"].as_str().expect("a task").to_string()
}

fn cards(db: &hq_db::Database) -> usize {
    hq_db::value_items::list_filtered(db, None, None, 50)
        .unwrap()
        .iter()
        .filter(|i| i.title.contains(" wants to run "))
        .count()
}

#[tokio::test]
async fn a_grant_is_offered_tasks() {
    let (app, _state, _vault) = app_and_db();
    let token = full_access(&app).await;
    let (status, _, reply) = send(&app, current(&token, "server/discover", json!({}), true)).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(
        reply["result"]["capabilities"]["extensions"][TASKS],
        json!({})
    );
}

#[tokio::test]
async fn a_gated_call_is_answered_at_once_and_runs_when_the_owner_says_yes() {
    let (app, state, _vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;

    let started = called(&app, &token, gated("vault_delete", skill("a"))).await;
    assert_eq!(started["resultType"], "task", "{started}");
    assert_eq!(started["status"], "working");
    assert!(started["ttlMs"].as_u64().unwrap() > 24 * 3600 * 1000);
    assert!(started["pollIntervalMs"].is_u64());
    for stamp in ["createdAt", "lastUpdatedAt"] {
        chrono::DateTime::parse_from_rfc3339(started[stamp].as_str().unwrap()).unwrap();
    }
    let id = id_of(&started);
    assert_eq!(cards(db), 1);

    let waiting = task(&app, &token, "tasks/get", &id).await;
    assert_eq!(waiting["status"], "working", "{waiting}");
    assert_eq!(waiting["resultType"], "complete");
    assert!(
        waiting["statusMessage"]
            .as_str()
            .unwrap()
            .contains("Waiting for the owner")
    );
    let again = called(&app, &token, gated("vault_delete", skill("a"))).await;
    assert_eq!(id_of(&again), id, "the same call is the same task");
    assert_eq!(cards(db), 1);

    assert!(hq_db::value_items::approve_by_id(db, &newest_request(db).id).unwrap());
    let done = task(&app, &token, "tasks/get", &id).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(done["result"]["resultType"], "complete");
    assert_eq!(done["result"]["isError"], false);
    assert!(
        done["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"ran\"")
    );
    let kept = task(&app, &token, "tasks/get", &id).await;
    assert_eq!(kept["result"], done["result"], "it runs once and is kept");

    let next = called(&app, &token, gated("vault_delete", skill("a"))).await;
    assert_eq!(next["status"], "working", "the approval was spent: {next}");
    assert_ne!(id_of(&next), id);

    let log = state
        .db
        .with_conn(|c| hq_db::mcp_connector::recent_calls(c, None, 20))
        .unwrap();
    assert_eq!(
        log.iter().filter(|e| e.outcome == "ok").count(),
        1,
        "{log:?}"
    );
}

#[tokio::test]
async fn a_call_that_needs_no_approval_is_answered_with_its_result() {
    let (app, _state, _vault) = app_and_db();
    let token = full_access(&app).await;
    let result = called(&app, &token, gated("vault_search", json!({}))).await;
    assert_eq!(result["resultType"], "complete", "{result}");
    assert!(result.get("taskId").is_none());
}

#[tokio::test]
async fn a_declined_task_says_so_and_runs_nothing() {
    let (app, state, _vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;
    let id = id_of(&called(&app, &token, gated("vault_delete", skill("d"))).await);
    assert!(hq_db::value_items::dismiss_by_id(db, &newest_request(db).id).unwrap());
    let done = task(&app, &token, "tasks/get", &id).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(done["result"]["isError"], true);
    assert!(
        done["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("declined")
    );
}

#[tokio::test]
async fn cancelling_a_task_takes_its_card_back() {
    let (app, state, _vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;
    let id = id_of(&called(&app, &token, gated("vault_delete", skill("c"))).await);
    let card = newest_request(db).id;

    let ack = task(&app, &token, "tasks/cancel", &id).await;
    assert_eq!(ack["resultType"], "complete", "{ack}");
    assert!(hq_db::card_withdraw::was_withdrawn(db, &card).unwrap());
    let gone = task(&app, &token, "tasks/get", &id).await;
    assert_eq!(gone["status"], "cancelled", "{gone}");
    // Asking to cancel again, or to update, is only acknowledged.
    task(&app, &token, "tasks/cancel", &id).await;
    task(&app, &token, "tasks/update", &id).await;
}

#[tokio::test]
async fn a_task_is_its_connections_alone() {
    let (app, _state, _vault) = app_and_db();
    let token = full_access(&app).await;
    let other = full_access(&app).await;
    let id = id_of(&called(&app, &token, gated("vault_delete", skill("o"))).await);
    for method in ["tasks/get", "tasks/cancel", "tasks/update"] {
        let (_, _, reply) =
            send(&app, current(&other, method, json!({ "taskId": id }), true)).await;
        assert_eq!(reply["error"]["code"], -32602, "{method}: {reply}");
    }
    let still = task(&app, &token, "tasks/get", &id).await;
    assert_eq!(still["status"], "working");

    let (status, _, reply) = send(
        &app,
        current(&token, "tasks/get", json!({ "taskId": id }), false),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
    assert_eq!(reply["error"]["code"], -32021);
    assert_eq!(
        reply["error"]["data"]["requiredCapabilities"]["extensions"][TASKS],
        json!({})
    );
}

#[tokio::test]
async fn a_computer_that_is_off_keeps_the_approved_task_waiting() {
    let (app, state, vault) = app_and_db();
    let db = &state.db;
    let token = full_access(&app).await;
    let off = vault.path().join("off");
    let args = json!({"path": "skills/a/SKILL.md", "off": off.to_string_lossy()});
    let id = id_of(&called(&app, &token, gated("vault_delete", args)).await);
    assert!(hq_db::value_items::approve_by_id(db, &newest_request(db).id).unwrap());

    std::fs::write(&off, "").unwrap();
    let waiting = task(&app, &token, "tasks/get", &id).await;
    assert_eq!(waiting["status"], "working", "{waiting}");
    assert!(
        waiting["statusMessage"]
            .as_str()
            .unwrap()
            .contains("not connected")
    );

    std::fs::remove_file(&off).unwrap();
    let done = task(&app, &token, "tasks/get", &id).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(done["result"]["isError"], false, "{done}");
}

#[tokio::test]
async fn a_task_cut_off_by_a_restart_does_not_run_again() {
    let (app, state, _vault) = app_and_db();
    let token = full_access(&app).await;
    let id = id_of(&called(&app, &token, gated("vault_delete", skill("r"))).await);
    let before = state
        .db
        .with_conn(|c| hq_db::mcp_tasks::start(c, &id, "an earlier process", now()))
        .unwrap();
    assert!(before);
    let done = task(&app, &token, "tasks/get", &id).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(done["result"]["isError"], true);
    assert!(
        done["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("restarted")
    );
}

#[tokio::test]
async fn a_client_that_takes_no_tasks_waits_as_before() {
    let (app, _state, _vault) = app_and_db();
    let token = full_access(&app).await;
    let params = gated("vault_delete", skill("n"));
    let (status, _, reply) = send(&app, current(&token, "tools/call", params, false)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply["result"]["resultType"], "complete", "{reply}");
    assert!(text_of(&reply).contains("Waiting for the owner"), "{reply}");
}
