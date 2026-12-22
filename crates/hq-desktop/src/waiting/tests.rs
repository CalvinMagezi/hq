use super::*;
use crate::hub_session::HubSession;
use crate::proxy::{self, ProxyConfig};
use axum::{
    Router,
    extract::{Path, State, WebSocketUpgrade, ws},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post as route_post},
};
use serde_json::json;
use std::net::Ipv4Addr;
use std::sync::Mutex;

/// One item of every kind, as HQ sends them (the fixture the web app and the phone read too).
fn fixture_inbox() -> Value {
    let items: serde_json::Map<String, Value> = serde_json::from_str(include_str!(
        "../../../hq-web/tests/fixtures/waiting_items.json"
    ))
    .unwrap();
    json!({ "notifications": items.into_iter().map(|(_, v)| v).collect::<Vec<_>>() })
}

#[test]
fn the_menu_bar_lists_what_holds_work_up_in_general_words() {
    let inbox = fixture_inbox();
    let rows = tray_rows(&inbox);
    let items = inbox["notifications"].as_array().unwrap();
    let held = items.iter().filter(|i| i["waiting"]["blocks"] == true);
    assert_eq!(rows.len(), held.count());
    for row in &rows {
        let item = items.iter().find(|i| i["id"] == row.id.as_str()).unwrap();
        assert!(!row.label.is_empty());
        assert_ne!(Some(row.label.as_str()), item["title"].as_str(), "{row:?}");
    }
    let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
    assert!(labels.contains(&"A helper is paused"), "{labels:?}");
}

#[test]
fn an_older_hq_without_waiting_lists_only_its_approvals() {
    let inbox = json!({ "notifications": [
        { "id": "a", "state": "pending", "reach": { "places": {} } },
        { "id": "b", "state": "pending" },
        { "id": "c", "state": "approved", "reach": { "places": {} } },
    ]});
    let rows = tray_rows(&inbox);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "a");
}

#[derive(Clone, Default)]
struct Fake {
    answers: Arc<Mutex<Vec<(String, Value)>>>,
}

fn signed(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .is_some_and(|v| v == "Bearer right")
}

async fn action(
    State(fake): State<Fake>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !signed(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let body = serde_json::from_slice(&body).unwrap();
    fake.answers.lock().unwrap().push((id, body));
    axum::Json(json!({ "success": true })).into_response()
}

async fn ticket(headers: HeaderMap) -> Response {
    if !signed(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    axum::Json(json!({ "ticket": "t-1" })).into_response()
}

async fn socket(upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(|mut ws| async move {
        for kind in ["notes:change", "inbox:change"] {
            let text = json!({ "type": kind }).to_string();
            let _ = ws.send(ws::Message::Text(text.into())).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
}

/// A stand-in for HQ on loopback.
async fn fake_hq() -> (SocketAddr, Fake) {
    let fake = Fake::default();
    let app = Router::new()
        .route("/api/notifications", get(|| async { "{}" }))
        .route("/api/notifications/{id}/action", route_post(action))
        .route("/api/ws-ticket", route_post(ticket))
        .route("/ws", get(socket))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, fake)
}

#[tokio::test]
async fn an_answer_names_this_computer_so_hq_checks_it() {
    let (hq, fake) = fake_hq().await;
    send_answer(hq, "right", "val_1", Answer::Allow)
        .await
        .unwrap();
    send_answer(hq, "right", "val_2", Answer::Decline)
        .await
        .unwrap();
    let said = fake.answers.lock().unwrap().clone();
    assert_eq!(
        said,
        vec![
            (
                "val_1".to_string(),
                json!({ "action": "approve", "from": "desktop" })
            ),
            (
                "val_2".to_string(),
                json!({ "action": "reject", "from": "desktop" })
            ),
        ]
    );
}

#[tokio::test]
async fn a_refused_token_is_told_apart_and_a_strange_id_is_never_sent() {
    let (hq, fake) = fake_hq().await;
    let refused = send_answer(hq, "old", "val_1", Answer::Allow)
        .await
        .unwrap_err();
    assert!(refused.is::<SignInRefused>(), "{refused:#}");
    for id in ["", "../config", "a/b", "a?b"] {
        assert!(
            send_answer(hq, "right", id, Answer::Allow).await.is_err(),
            "{id}"
        );
    }
    assert!(fake.answers.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_live_socket_says_when_what_waits_may_have_changed() {
    let (hq, _) = fake_hq().await;
    let changed = Arc::new(Notify::new());
    let heard = changed.clone();
    let count = Arc::new(Mutex::new(0));
    let counting = count.clone();
    let counter = tokio::spawn(async move {
        loop {
            heard.notified().await;
            *counting.lock().unwrap() += 1;
        }
    });
    listen(hq, "right", &changed, Duration::from_secs(5))
        .await
        .ok();
    tokio::time::sleep(Duration::from_millis(50)).await;
    counter.abort();
    // Once on opening, once for the inbox; a note changing is not ours.
    assert_eq!(*count.lock().unwrap(), 2);
}

#[tokio::test]
async fn the_proxy_learns_the_sign_in_the_hub_accepts_from_the_window() {
    let (hq, _) = fake_hq().await;
    let session = HubSession::default();
    let config = ProxyConfig {
        listen: SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 0),
        upstream: hq,
    };
    let proxy = proxy::start_for_hub(config, None, None, session.clone())
        .await
        .unwrap();
    assert_eq!(session.token(), None);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let got = client
        .get(format!("{}/api/notifications", proxy.origin()))
        .bearer_auth("right")
        .send()
        .await
        .unwrap();
    assert!(got.status().is_success());
    assert_eq!(session.token().as_deref(), Some("right"));
    proxy.shutdown().await;
}
