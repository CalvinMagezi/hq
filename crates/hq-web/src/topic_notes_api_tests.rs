use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

use crate::WsState;

const TOKEN: &str = "test-web-token";

fn state_in(vault: &std::path::Path) -> Arc<WsState> {
    let mut state = WsState::new(vault.to_path_buf(), None);
    state.web_auth_token = Some(TOKEN.to_string());
    Arc::new(state)
}

fn req(method: &str, path: &str, body: Option<Value>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("x-hq-client", "web")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::from(body.map(|v| v.to_string()).unwrap_or_default()))
        .unwrap()
}

async fn send(app: &axum::Router, r: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(r).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn write(vault: &std::path::Path, rel: &str, body: &str) {
    let path = vault.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn on(state: &WsState) {
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
}

/// Index the vault the way the daemon's full scan does.
fn scan(state: &WsState) {
    let nb = state.vault_path.join("Notebooks");
    state
        .db
        .with_conn(|c| hq_db::search::sync_index(c, &nb))
        .unwrap();
}

#[tokio::test]
async fn every_notes_route_is_409_while_topics_are_off() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
    let app = crate::create_router(state);
    for (m, p) in [
        ("GET", "/api/topics/t1/notes"),
        ("POST", "/api/topics/t1/notes/add"),
        ("POST", "/api/topics/t1/notes/remove"),
        ("POST", "/api/topics/t1/folders/bind"),
        ("POST", "/api/topics/t1/folders/unbind"),
        ("POST", "/api/topics"),
    ] {
        let body = (m == "POST").then(|| json!({"path": "Notebooks/x.md", "name": "X"}));
        let (status, _) = send(&app, req(m, p, body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{m} {p}");
    }
}

#[tokio::test]
async fn a_topics_page_notes_and_chips_follow_the_owners_actions_and_undo() {
    let vault = tempfile::tempdir().unwrap();
    write(vault.path(), "Notebooks/Site/a.md", "# A\n");
    write(vault.path(), "Notebooks/Site/Deep/b.md", "# B\n");
    write(vault.path(), "Notebooks/Other/c.md", "# C\n");
    let state = state_in(vault.path());
    on(&state);
    scan(&state);
    let app = crate::create_router(state);

    // An empty topic to bind a folder to.
    let (st, made) = send(
        &app,
        req("POST", "/api/topics", Some(json!({"name": "Website"}))),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{made}");
    let id = made["topics"][0]["id"].as_str().unwrap().to_string();

    let (st, bound) = send(
        &app,
        req(
            "POST",
            &format!("/api/topics/{id}/folders/bind"),
            Some(json!({"path": "Notebooks/Site"})),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{bound}");
    let bind_event = bound["undo_event"].as_i64().unwrap();
    let (st, added) = send(
        &app,
        req(
            "POST",
            &format!("/api/topics/{id}/notes/add"),
            Some(json!({"path": "Notebooks/Other/c.md"})),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{added}");

    // The page carries the notes and the folder.
    let (st, page) = send(&app, req("GET", &format!("/api/topics/{id}"), None)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(page["folders"], json!(["Notebooks/Site"]));
    assert_eq!(page["notes"]["total"], 3);
    assert_eq!(page["notes"]["partial"], false);
    let sources: Vec<(String, String)> = page["notes"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["path"].as_str().unwrap().to_string(),
                n["source"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert!(sources.contains(&("Notebooks/Other/c.md".into(), "owner".into())));
    assert!(sources.contains(&("Notebooks/Site/Deep/b.md".into(), "folder".into())));
    assert!(
        page["notes"]["items"][0]["mtime"]
            .as_str()
            .unwrap()
            .contains('T')
    );

    // The paged route.
    let (_, paged) = send(
        &app,
        req(
            "GET",
            &format!("/api/topics/{id}/notes?limit=1&offset=2"),
            None,
        ),
    )
    .await;
    assert_eq!(paged["items"].as_array().unwrap().len(), 1);
    assert_eq!(paged["total"], 3);

    // A note and a folder name their topics.
    let (_, note) = send(
        &app,
        req("GET", "/api/note?path=Notebooks/Site/Deep/b.md", None),
    )
    .await;
    assert_eq!(note["topics"][0]["tag"], "website");
    let (_, folder) = send(&app, req("GET", "/api/note?path=Notebooks/Site/Deep", None)).await;
    assert_eq!(folder["topics"][0]["name"], "Website");
    let (_, unrelated) = send(&app, req("GET", "/api/note?path=Notebooks/Site", None)).await;
    assert_eq!(unrelated["topics"].as_array().unwrap().len(), 1);

    // The owner removes a note from the topic: it stays out.
    send(
        &app,
        req(
            "POST",
            &format!("/api/topics/{id}/notes/remove"),
            Some(json!({"path": "Notebooks/Site/a.md"})),
        ),
    )
    .await;
    let (_, page) = send(&app, req("GET", &format!("/api/topics/{id}"), None)).await;
    assert_eq!(page["notes"]["total"], 2);

    // Undo of the bind is refused (later actions touched the topic); unbinding does it.
    let (st, body) = send(
        &app,
        req(
            "POST",
            &format!("/api/topics/events/{bind_event}/undo"),
            Some(json!({})),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    send(
        &app,
        req(
            "POST",
            &format!("/api/topics/{id}/folders/unbind"),
            Some(json!({"path": "Notebooks/Site"})),
        ),
    )
    .await;
    let (_, page) = send(&app, req("GET", &format!("/api/topics/{id}"), None)).await;
    assert_eq!(page["notes"]["total"], 1);
    assert!(page.get("folders").is_none() || page["folders"] == json!([]));
}

#[tokio::test]
async fn bad_paths_unknown_notes_and_unknown_topics_are_refused_with_their_codes() {
    let vault = tempfile::tempdir().unwrap();
    write(vault.path(), "Notebooks/x.md", "# x\n");
    write(vault.path(), "Elsewhere/y.md", "# y\n");
    let state = state_in(vault.path());
    on(&state);
    scan(&state);
    let app = crate::create_router(state);
    let (_, made) = send(&app, req("POST", "/api/topics", Some(json!({"name": "T"})))).await;
    let id = made["topics"][0]["id"].as_str().unwrap().to_string();
    let post = |route: &str, path: &str| {
        req(
            "POST",
            &format!("/api/topics/{id}/{route}"),
            Some(json!({"path": path})),
        )
    };
    for (route, path, want) in [
        ("notes/add", "../x.md", StatusCode::UNPROCESSABLE_ENTITY),
        (
            "notes/add",
            "Elsewhere/y.md",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        ("notes/add", "Notebooks/missing.md", StatusCode::NOT_FOUND),
        (
            "folders/bind",
            "Notebooks/missing",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "folders/bind",
            "Notebooks",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "folders/bind",
            "Notebooks/x.md",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let (st, body) = send(&app, post(route, path)).await;
        assert_eq!(st, want, "{route} {path}: {body}");
    }
    let (st, body) = send(
        &app,
        req(
            "POST",
            "/api/topics/nope/notes/add",
            Some(json!({"path": "Notebooks/x.md"})),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"], "unknown_topic");
    let (st, _) = send(&app, req("GET", "/api/topics/nope/notes", None)).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, body) = send(
        &app,
        req("POST", "/api/topics", Some(json!({"name": "  "}))),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

#[tokio::test]
async fn a_retry_with_the_same_client_op_id_changes_nothing_twice() {
    let vault = tempfile::tempdir().unwrap();
    write(vault.path(), "Notebooks/x.md", "# x\n");
    let state = state_in(vault.path());
    on(&state);
    scan(&state);
    let app = crate::create_router(state);
    let (_, made) = send(&app, req("POST", "/api/topics", Some(json!({"name": "T"})))).await;
    let id = made["topics"][0]["id"].as_str().unwrap().to_string();
    let body = json!({"path": "Notebooks/x.md", "client_op_id": "op-1"});
    let (_, first) = send(
        &app,
        req(
            "POST",
            &format!("/api/topics/{id}/notes/add"),
            Some(body.clone()),
        ),
    )
    .await;
    let (_, again) = send(
        &app,
        req("POST", &format!("/api/topics/{id}/notes/add"), Some(body)),
    )
    .await;
    assert_eq!(first["undo_event"], again["undo_event"]);
}

#[tokio::test]
async fn lite_never_names_hidden_folders_through_a_topic() {
    let vault = tempfile::tempdir().unwrap();
    write(vault.path(), "Notebooks/x.md", "# x\n");
    let mut state =
        WsState::new(vault.path().to_path_buf(), None).with_profile(hq_core::config::Profile::Lite);
    state.web_auth_token = Some(TOKEN.to_string());
    let state = Arc::new(state);
    on(&state);
    scan(&state);
    // A record that points at one of HQ's own places, as a hand-edited database could hold.
    let topic = state
        .db
        .with_conn(|c| {
            use hq_db::topics::{actions::Ctx, note_actions};
            let id = note_actions::create_topic(c, "T", Ctx::owner(None)).unwrap().topics[0].id.clone();
            c.execute(
                "INSERT INTO topic_folders (topic_id, folder_path, created_at) VALUES (?1, '_system', 'now')",
                [&id],
            )?;
            Ok(id)
        })
        .unwrap();
    let app = crate::create_router(state);
    let (_, page) = send(&app, req("GET", &format!("/api/topics/{topic}"), None)).await;
    assert!(
        page.get("folders").is_none() || page["folders"] == json!([]),
        "{page}"
    );
}
