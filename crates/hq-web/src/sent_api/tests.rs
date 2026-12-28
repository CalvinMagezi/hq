use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use hq_lockbox::Sent;

use super::picture;

use crate::lockbox_api::tests::{TOKEN, TURN, call, rig};

/// Text made up for these tests.
const TEXT: &str = "planted-sent-text-0011223344";

#[tokio::test]
async fn only_the_owner_gets_in() {
    let r = rig();
    for (method, uri) in [
        ("GET", "/api/sent"),
        ("POST", "/api/sent"),
        ("DELETE", "/api/sent"),
        ("DELETE", "/api/sent/abc"),
    ] {
        for (token, api_key, wanted) in [
            (None, false, StatusCode::UNAUTHORIZED),
            (Some(TOKEN), true, StatusCode::FORBIDDEN),
        ] {
            let mut b = Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json");
            if let Some(t) = token {
                b = b.header("authorization", format!("Bearer {t}"));
            }
            if api_key {
                b = b.header("x-api-key", "anything");
            }
            let req = b
                .body(Body::from(json!({"text": TEXT}).to_string()))
                .unwrap();
            let res = r.app.clone().oneshot(req).await.unwrap();
            assert_eq!(res.status(), wanted, "{method} {uri}");
        }
    }
}

#[tokio::test]
async fn the_owner_sends_reads_and_removes() {
    let _turn = TURN.lock().await;
    let r = rig();
    let (status, body) = call(&r.app, "POST", "/api/sent", json!({"text": TEXT})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = serde_json::from_str::<Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = call(&r.app, "GET", "/api/sent", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let shown: Value = serde_json::from_str(&body).unwrap();
    let one = shown["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == json!(id))
        .expect("listed")
        .clone();
    assert_eq!(one["text"], TEXT);

    let (status, _) = call(&r.app, "DELETE", &format!("/api/sent/{id}"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = call(&r.app, "GET", "/api/sent", Value::Null).await;
    assert!(!body.contains(TEXT), "{body}");

    let (status, body) = call(&r.app, "POST", "/api/sent", json!({"text": "\u{1b}[2J"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

#[test]
fn the_words_stay_back_while_hq_is_at_a_screen() {
    let item = || Sent {
        id: "1".into(),
        from: "you".into(),
        at: 1,
        until: 2,
        secret: false,
        text: TEXT.into(),
    };
    let held = picture(vec![item()], false, true).unwrap();
    assert_eq!(held["hidden"], json!(true));
    assert!(!held.to_string().contains(TEXT), "{held}");
    let shown = picture(vec![item()], false, false).unwrap();
    assert_eq!(shown["items"][0]["text"], TEXT);
}
