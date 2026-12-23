use super::*;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

const TOKEN: &str = "test-web-token";

async fn call(app: &axum::Router, method: &str, path: &str) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("x-hq-client", "web")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

#[tokio::test]
async fn a_topic_chat_opens_once_and_shows_on_the_topic_and_in_the_filtered_list() {
    let vault = tempfile::tempdir().unwrap();
    let mut state = WsState::new(vault.path().to_path_buf(), None);
    state.web_auth_token = Some(TOKEN.to_string());
    let state = Arc::new(state);
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
    let (topic, other) = state
        .db
        .with_conn(|c| {
            let main = hq_db::chat::main_thread(c)?.thread_id;
            let source = store::NameSource::Owner;
            let topic = store::create(c, &main, "Website", source, None)?;
            let other = store::create(c, &main, "Land", source, None)?;
            Ok((topic.id, other.id))
        })
        .unwrap();
    let app = crate::create_router(state.clone());
    let path = format!("/api/topics/{topic}/chat");

    let (status, first) = call(&app, "POST", &path).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["created"], true);
    let (_, again) = call(&app, "POST", &path).await;
    assert_eq!(again["thread_id"], first["thread_id"]);
    assert_eq!(again["created"], false);
    let (status, _) = call(&app, "POST", "/api/topics/nothing/chat").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, detail) = call(&app, "GET", &format!("/api/topics/{topic}")).await;
    assert_eq!(detail["chat"]["thread_id"], first["thread_id"]);
    assert_eq!(detail["chat"]["running"], false);
    assert_eq!(detail["chat"]["needs_owner"], false);
    let (_, none) = call(&app, "GET", &format!("/api/topics/{other}")).await;
    assert!(none.get("chat").is_none());

    let (_, listed) = call(&app, "GET", "/api/topics?has_chat=1").await;
    let topics = listed["topics"].as_array().unwrap();
    assert_eq!(topics.len(), 1, "{listed}");
    assert_eq!(topics[0]["chat"]["thread_id"], first["thread_id"]);

    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
    let (status, _) = call(&app, "POST", &path).await;
    assert_eq!(status, StatusCode::CONFLICT);
}
