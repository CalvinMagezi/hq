use super::*;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use hq_db::topics::actions::{self, Ctx};
use hq_db::topics::wire::Target;
use http_body_util::BodyExt;
use tower::ServiceExt;

const TOKEN: &str = "test-web-token";

async fn get(app: &axum::Router, path: &str) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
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
async fn edit_impact_is_409_off_and_counts_filed_messages_on() {
    let vault = tempfile::tempdir().unwrap();
    let mut state = WsState::new(vault.path().to_path_buf(), None);
    state.web_auth_token = Some(TOKEN.to_string());
    let state = Arc::new(state);
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
    let (thread, ids) = state
        .db
        .with_conn(|c| {
            let thread = hq_db::chat::main_thread(c)?.thread_id;
            let ids: Vec<String> = (0..4)
                .map(|i| {
                    let m = hq_db::chat::add_message(c, &thread, "user", &format!("m{i}"))?;
                    c.execute(
                        "UPDATE chat_messages SET created_at = ?1 WHERE message_id = ?2",
                        rusqlite::params![format!("2026-12-01T10:{i:02}:00+00:00"), m.message_id],
                    )?;
                    Ok(m.message_id)
                })
                .collect::<anyhow::Result<_>>()?;
            actions::fold(
                c,
                &ids[2..],
                &Target::New {
                    name: "Site".into(),
                },
                Ctx::owner(None),
            )
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
            Ok((thread, ids))
        })
        .unwrap();
    let app = crate::create_router(state.clone());
    let path = format!("/api/threads/{thread}/edit-impact?from={}", ids[0]);

    let (status, _) = get(&app, &path).await;
    assert_eq!(status, StatusCode::CONFLICT);

    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
    let (status, body) = get(&app, &path).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["messages"], 2);
    assert_eq!(body["topics"][0]["name"], "Site");

    let (_, none) = get(
        &app,
        &format!("/api/threads/{thread}/edit-impact?from={}", ids[3]),
    )
    .await;
    assert_eq!(none["messages"], 1, "the message itself is filed");
}
