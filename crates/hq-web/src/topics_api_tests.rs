use super::*;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt;

const TOKEN: &str = "test-web-token";

fn state_in(vault: &std::path::Path) -> Arc<WsState> {
    let mut state = WsState::new(vault.to_path_buf(), None);
    state.web_auth_token = Some(TOKEN.to_string());
    Arc::new(state)
}

fn req(method: &str, path: &str, body: Option<Value>) -> Request<Body> {
    let b = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("x-hq-client", "web")
        .header("authorization", format!("Bearer {TOKEN}"));
    b.body(Body::from(body.map(|v| v.to_string()).unwrap_or_default()))
        .unwrap()
}

async fn send(app: &axum::Router, r: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(r).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let v = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, v)
}

/// The main chat with `n` messages, a minute apart.
fn seed(state: &WsState, n: usize) -> (String, Vec<String>) {
    state
        .db
        .with_conn(|c| {
            let thread = hq_db::chat::main_thread(c)?.thread_id;
            let ids = (0..n)
                .map(|i| {
                    let m = hq_db::chat::add_message(c, &thread, "user", &format!("message {i}"))?;
                    c.execute(
                        "UPDATE chat_messages SET created_at = ?1 WHERE message_id = ?2",
                        rusqlite::params![format!("2026-12-01T10:{i:02}:00+00:00"), m.message_id],
                    )?;
                    Ok(m.message_id)
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            Ok((thread, ids))
        })
        .unwrap()
}

fn turn_on(state: &WsState) {
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
}

#[tokio::test]
async fn the_config_probe_answers_even_when_topics_are_off() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
    let app = crate::create_router(state);
    let (status, body) = send(&app, req("GET", "/api/topics/config", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["enabled"], false);
    assert_eq!(body["contract"], CONTRACT_VERSION);
}

#[tokio::test]
async fn everything_else_is_409_while_off() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
    let app = crate::create_router(state);
    for (m, p) in [
        ("GET", "/api/topics"),
        ("GET", "/api/topics/locate?message_id=x"),
        ("GET", "/api/topics/t1"),
        ("POST", "/api/topics/fold"),
        ("POST", "/api/topics/events/1/undo"),
    ] {
        let body = (m == "POST").then(|| json!({"message_ids": [], "into": {"loose": null}}));
        let (status, _) = send(&app, req(m, p, body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{m} {p}");
    }
}

#[tokio::test]
async fn the_owner_can_switch_topics_on_over_the_api() {
    let vault = tempfile::tempdir().unwrap();
    let app = crate::create_router(state_in(vault.path()));
    let (status, body) = send(
        &app,
        req("PUT", "/api/topics/config", Some(json!({"enabled": true}))),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["enabled"], true);
    let (status, _) = send(&app, req("GET", "/api/topics", None)).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn the_flat_route_is_unchanged_when_off_and_when_asked_for_flat() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    let (thread, ids) = seed(&state, 4);
    let app = crate::create_router(state.clone());
    let path = format!("/api/threads/{thread}/messages");
    let (status, flat_off) = send(&app, req("GET", &path, None)).await;
    assert_eq!(status, StatusCode::OK);

    // view=topics with the switch off gives the flat list in the mixed shape.
    let (status, mixed_off) = send(&app, req("GET", &format!("{path}?view=topics"), None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(mixed_off["items"].is_array(), "{mixed_off}");
    let kinds: Vec<_> = mixed_off["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["kind"].as_str().unwrap().to_string())
        .collect();
    assert!(kinds.iter().all(|k| k == "message"), "{kinds:?}");
    assert_eq!(kinds.len(), ids.len());

    // The old flat route does not change shape once topics are on.
    turn_on(&state);
    let (_, flat_on) = send(&app, req("GET", &path, None)).await;
    assert_eq!(flat_off, flat_on);
}

#[tokio::test]
async fn a_fold_shows_as_a_card_and_tells_every_device() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    let (thread, ids) = seed(&state, 5);
    turn_on(&state);
    let mut rx = state.tx.subscribe();
    let app = crate::create_router(state.clone());

    let (status, done) = send(
        &app,
        req(
            "POST",
            "/api/topics/fold",
            Some(json!({
                "message_ids": [ids[1], ids[2], ids[3]],
                "into": {"new": {"name": "Planning"}},
                "client_op_id": "op-1",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["ok"], true);
    assert!(done["undo_event"].is_i64());
    assert_eq!(done["topics"][0]["name"], "Planning");

    let frame: Value = serde_json::from_str(&rx.try_recv().expect("a sync frame")).unwrap();
    assert_eq!(frame["type"], SYNC_FRAME_TYPE);
    assert_eq!(frame["thread_id"], thread);
    assert_eq!(frame["rev"], done["rev"]);

    let (_, mixed) = send(
        &app,
        req(
            "GET",
            &format!("/api/threads/{thread}/messages?view=topics"),
            None,
        ),
    )
    .await;
    let kinds: Vec<_> = mixed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["message", "card", "message"], "{mixed}");

    // The same tap again changes nothing and sends no second frame.
    let (status, again) = send(
        &app,
        req(
            "POST",
            "/api/topics/fold",
            Some(json!({
                "message_ids": [ids[1], ids[2], ids[3]],
                "into": {"new": {"name": "Planning"}},
                "client_op_id": "op-1",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["rev"], done["rev"]);
    assert!(rx.try_recv().is_err(), "a replay must not broadcast");

    // Undo puts the chat back as it was.
    let undo = done["undo_event"].as_i64().unwrap();
    let (status, _) = send(
        &app,
        req(
            "POST",
            &format!("/api/topics/events/{undo}/undo"),
            Some(json!({})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, mixed) = send(
        &app,
        req(
            "GET",
            &format!("/api/threads/{thread}/messages?view=topics"),
            None,
        ),
    )
    .await;
    assert_eq!(mixed["items"].as_array().unwrap().len(), 5, "{mixed}");
}

#[tokio::test]
async fn a_topic_that_does_not_exist_is_404_and_a_bad_name_is_422() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    let (_, ids) = seed(&state, 2);
    turn_on(&state);
    let app = crate::create_router(state);
    let (status, _) = send(&app, req("GET", "/api/topics/nope", None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &app,
        req(
            "POST",
            "/api/topics/fold",
            Some(json!({"message_ids": [ids[0]], "into": {"new": {"name": "  "}}})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn locate_says_which_item_stands_for_a_message_and_404s_for_a_stranger() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    let (thread, ids) = seed(&state, 4);
    turn_on(&state);
    let app = crate::create_router(state);
    let (_, done) = send(
        &app,
        req(
            "POST",
            "/api/topics/fold",
            Some(json!({"message_ids": [ids[1], ids[2]], "into": {"new": {"name": "Site"}}})),
        ),
    )
    .await;
    let fold = done["fold_id"].as_str().unwrap().to_string();
    let (status, hidden) = send(
        &app,
        req(
            "GET",
            &format!("/api/topics/locate?message_id={}", ids[1]),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hidden["thread_id"], thread);
    assert_eq!(hidden["item_id"], format!("card:{fold}"));
    assert_eq!(hidden["topic"]["name"], "Site");
    let (_, loose) = send(
        &app,
        req(
            "GET",
            &format!("/api/topics/locate?message_id={}", ids[0]),
            None,
        ),
    )
    .await;
    assert_eq!(loose["item_id"], format!("m:{}", ids[0]));
    let (status, _) = send(&app, req("GET", "/api/topics/locate?message_id=nope", None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
