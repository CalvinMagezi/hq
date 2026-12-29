//! What the owner lets a connected app do with one of their tools (`docs/security/LOCKBOX.md`, "Levels"),
//! from the app's first message to the tool's own server.

use super::*;
use hq_core::config::{HqConfig, RemoteMcpServer};
use hq_lockbox::{Access, Kind, NewItem, Secret, SendAs, field};
use wiremock::matchers::body_partial_json;
use wiremock::{Mock, MockServer, ResponseTemplate};

const VALUE: &str = "planted-fake-key-0123456789";

/// A tool with an MCP server of its own: one tool that looks, one that adds, one that deletes.
async fn stand_in() -> MockServer {
    let server = MockServer::start().await;
    let adds = json!({"readOnlyHint": false, "destructiveHint": false});
    let list = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [
        {"name": "find-tasks", "annotations": {"readOnlyHint": true}, "inputSchema": {}},
        {"name": "add-tasks", "annotations": adds, "inputSchema": {}},
        {"name": "delete-task", "annotations": {"destructiveHint": true}, "inputSchema": {}},
    ]}});
    let done = json!({"jsonrpc": "2.0", "id": 1, "result": {"content": [{"type": "text", "text": "buy milk"}]}});
    for (method, reply) in [("tools/list", list), ("tools/call", done)] {
        Mock::given(body_partial_json(json!({"method": method})))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .mount(&server)
            .await;
    }
    server
}

/// HQ as it is built for real, with that tool under `name`.
fn hq_with(server: &MockServer, name: &str) -> (axum::Router, Arc<WsState>, tempfile::TempDir) {
    let (lockbox, _) = crate::lockbox_api::tests::lockbox();
    lockbox
        .put(
            &NewItem {
                name: name.into(),
                label: "Todo".into(),
                kind: Kind::ApiKey,
                origins: vec![server.uri()],
                send_as: SendAs::Bearer,
                on: true,
            },
            &Secret::new().with(field::KEY, VALUE.to_string()).unwrap(),
            true,
        )
        .unwrap();
    super::super::cimd::remember(super::super::cimd::ClientMetadata {
        client_id: CLIENT.into(),
        client_name: "Claude".into(),
        redirect_uris: vec![REDIRECT.into()],
    });
    let vault = tempfile::TempDir::new().unwrap();
    let path = vault.path().to_path_buf();
    let mut state = WsState::new(path.clone(), None);
    let config = HqConfig {
        remote_mcp: vec![RemoteMcpServer {
            name: name.into(),
            url: format!("{}/mcp", server.uri()),
            api_key: Some(format!("lockbox:{name}")),
            live_user_turn_only: true,
        }],
        ..HqConfig::default()
    };
    let registry = hq_mcp::registry::create_default_registry(
        Arc::new(hq_vault::VaultClient::new(path.clone()).unwrap()),
        Arc::new(state.db.clone()),
        path.join("skills"),
        path.join("agents"),
        Some(&config),
    );
    state = state.with_registry(Arc::new(registry));
    state.connector = Some(settings(CONSENT));
    let state = Arc::new(state);
    let app = routes(axum::Router::new(), &state)
        .route("/mcp", axum::routing::post(crate::mcp_http::mcp_handler))
        .with_state(state.clone());
    (app, state, vault)
}

async fn connected(app: &axum::Router, scope: &str) -> String {
    let code = approved_code(app, scope).await;
    exchange(app, &code).await.1["access_token"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The one app connected here, by the name the Lockbox knows it by.
fn app_name(state: &WsState) -> hq_lockbox::Who {
    let all = hq_tools::lockbox::door::levels::callers(&state.db).unwrap();
    all[0].who.clone()
}

fn through(door: &str, tool: &str, args: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
           "params": {"name": door, "arguments": {"tool": tool, "args": args}}})
}

async fn asked(app: &axum::Router, token: &str, request: Value) -> String {
    let (_, _, reply) = send(app, mcp(token, request)).await;
    let text = reply.to_string();
    assert!(!text.contains(VALUE), "{text}");
    text
}

fn cards(db: &hq_db::Database) -> usize {
    let all = hq_db::value_items::list_filtered(db, None, None, 50).unwrap();
    // Connecting an app tells the owner; that is news, not a request.
    let asks = |i: &&hq_core::types::ValueItem| i.kind == hq_core::types::ValueKind::ActionNeeded;
    all.iter().filter(asks).count()
}

async fn calls(server: &MockServer) -> Vec<String> {
    let all = server.received_requests().await.unwrap();
    all.iter()
        .filter_map(|r| serde_json::from_slice::<Value>(&r.body).ok())
        .filter(|b| b["method"] == "tools/call")
        .map(|b| b["params"]["name"].as_str().unwrap().to_string())
        .collect()
}

/// An app that may only use notes and tasks gets one tool of the owner's on top, as far as they say.
#[tokio::test]
async fn an_app_for_notes_uses_a_tool_as_far_as_the_owner_lets_it() {
    let server = stand_in().await;
    let (app, state, _vault) = hq_with(&server, "todo_notes");
    let token = connected(&app, "notes").await;
    let (lockbox, _) = crate::lockbox_api::tests::lockbox();
    let (list, use_it) = ("todo_notes_discover", "todo_notes_call");
    let find = json!({"tool": "find-tasks", "args": {}});
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});

    // The owner said nothing: the tool is not there, by name or in what the app is told.
    let said = asked(&app, &token, through("hq_read", list, json!({}))).await;
    assert!(said.contains("unknown tool"), "{said}");
    assert!(!asked(&app, &token, hello.clone()).await.contains(list));
    let search = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "hq_discover", "arguments": {"query": "todo_notes"}}});
    assert!(!asked(&app, &token, search.clone()).await.contains(list));

    let who = app_name(&state);
    let level = |access| {
        lockbox
            .allow(who.clone(), "todo_notes", access, None)
            .unwrap()
    };
    level(Access::Read);
    assert!(asked(&app, &token, hello.clone()).await.contains(list));
    assert!(asked(&app, &token, search.clone()).await.contains(list));
    let said = asked(&app, &token, through("hq_read", list, json!({}))).await;
    assert!(said.contains("find-tasks"), "{said}");
    // Looking runs through the door an app needs no leave for.
    let said = asked(&app, &token, through("hq_read", use_it, find.clone())).await;
    assert!(said.contains("buy milk"), "{said}");
    assert_eq!(cards(&state.db), 0, "looking asked nobody");

    // Deleting is further than the owner said, so nobody is asked; and hq_read never does it.
    let delete = json!({"tool": "delete-task", "args": {"id": "1"}});
    let said = asked(&app, &token, through("hq_read", use_it, delete.clone())).await;
    assert!(said.contains("does not run through hq_read"), "{said}");
    let said = asked(&app, &token, through("hq_call", use_it, delete.clone())).await;
    assert!(said.contains("only look"), "{said}");
    assert_eq!(cards(&state.db), 0);

    level(Access::Change);
    let add = json!({"tool": "add-tasks", "args": {"content": "x"}});
    let said = asked(&app, &token, through("hq_write", use_it, add)).await;
    assert!(said.contains("buy milk"), "{said}");
    let tell = json!({"tool": "add-tasks", "args": {"content": "x", "notifyUsers": ["1"]}});
    let said = asked(&app, &token, through("hq_write", use_it, tell)).await;
    assert!(said.contains("look and save"), "{said}");
    // A save that goes out later is no save.
    let later = json!({"tool": "add-tasks", "args": {"content": "x", "isSchedule": true}});
    let said = asked(&app, &token, through("hq_write", use_it, later)).await;
    assert!(said.contains("look and save"), "{said}");
    assert_eq!(calls(&server).await, ["find-tasks", "add-tasks"]);

    // To act is leave to ask, for each exact call, and the approved call reaches the tool.
    level(Access::Act);
    let said = asked(&app, &token, through("hq_call", use_it, delete.clone())).await;
    assert!(said.contains("Waiting for the owner"), "{said}");
    assert_eq!(calls(&server).await.len(), 2);
    let card = newest_request(&state.db);
    assert!(hq_db::value_items::approve_by_id(&state.db, &card.id).unwrap());
    let said = asked(&app, &token, through("hq_call", use_it, delete.clone())).await;
    assert!(said.contains("buy milk"), "{said}");
    assert_eq!(calls(&server).await.len(), 3);

    // Nothing else came with it, and Off takes it away again.
    for other in ["config_edit", "google", "lockbox_from_file"] {
        let said = asked(&app, &token, through("hq_call", other, json!({}))).await;
        assert!(said.contains("unknown tool"), "{other}: {said}");
    }
    level(Access::Off);
    let said = asked(&app, &token, through("hq_call", use_it, find)).await;
    assert!(said.contains("unknown tool"), "{said}");
    assert!(!asked(&app, &token, hello).await.contains(list));
}

/// An app with everything asks once to look at a tool the owner said nothing about, not each time, and
/// a tool they shut it out of is gone.
#[tokio::test]
async fn an_app_with_everything_asks_once_to_look() {
    let server = stand_in().await;
    let (app, state, _vault) = hq_with(&server, "todo_full");
    let token = connected(&app, "full").await;
    let list = through("hq_call", "todo_full_discover", json!({}));

    let said = asked(&app, &token, list.clone()).await;
    assert!(said.contains("asked the owner"), "{said}");
    assert_eq!(cards(&state.db), 1);
    let all = hq_db::value_items::list_filtered(&state.db, None, None, 5).unwrap();
    let card = all.iter().find(|i| i.source_task == "lockbox").unwrap();
    assert!(
        card.title.starts_with("Let Claude on the web"),
        "{}",
        card.title
    );
    assert!(hq_db::value_items::approve_by_id(&state.db, &card.id).unwrap());
    for _ in 0..2 {
        let said = asked(&app, &token, list.clone()).await;
        assert!(said.contains("find-tasks"), "{said}");
    }
    assert_eq!(cards(&state.db), 1);

    let (lockbox, _) = crate::lockbox_api::tests::lockbox();
    let allow = |access| {
        lockbox
            .allow(app_name(&state), "todo_full", access, None)
            .unwrap()
    };
    // Several steps on one card: a step past what the owner set is refused before they are asked.
    let step =
        json!({"tool": "todo_full_call", "args": {"tool": "delete-task", "args": {"id": "1"}}});
    let steps = through("hq_call", "run_steps", json!({"steps": [step, step]}));
    let said = asked(&app, &token, steps).await;
    assert!(
        said.contains("step 1") && said.contains("only look"),
        "{said}"
    );
    assert_eq!(cards(&state.db), 1);

    allow(Access::Off);
    let said = asked(&app, &token, list).await;
    assert!(said.contains("unknown tool"), "{said}");
}
