use super::*;
use axum::body::Body;
use axum::http::Request;
use hq_tools::device_actions::store::{Opened, Timeouts};
use http_body_util::BodyExt;
use tower::ServiceExt;

const TOKEN: &str = "test-web-token";
const SENT: &str = "You have sent UGX 32,000 to <NAME>, 0700000000 on 2026-03-04 10:11:12, fee: 218. Reason: . New balance: 80,455. ID :47152250553.";
const RECEIVED: &str = "You have received UGX 5,000 from <NAME> on 2026-03-05 09:00:00. fee:0. Reason: . New balance: UGX 85,455. ID: 47152250554.";

fn state_in(vault: &std::path::Path) -> Arc<WsState> {
    let mut state = WsState::new(vault.to_path_buf(), None);
    state.web_auth_token = Some(TOKEN.to_string());
    Arc::new(state)
}

fn call(path: &str, body: &str, signed_in: bool) -> Request<Body> {
    let mut b = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .header("x-hq-client", "web");
    if signed_in {
        b = b.header("authorization", format!("Bearer {TOKEN}"));
    }
    b.body(Body::from(body.to_string())).unwrap()
}

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn open(state: &WsState, name: &'static str) -> String {
    let payload = json!({"request_id": "r", "senders": ["MTNMobMoney"], "max_messages": 2000});
    match state
        .device_actions
        .open_named(
            name,
            "t1",
            "call",
            &uuid::Uuid::new_v4().to_string(),
            payload,
            Timeouts::default(),
        )
        .ok()
        .unwrap()
    {
        Opened::New { action_id, .. } => action_id,
        Opened::Known { .. } => unreachable!(),
    }
}

fn upload() -> String {
    json!({"messages": [
        {"sender": "MTNMobMoney", "date": 1_772_600_000_000_i64, "body": SENT},
        {"sender": "MTNMobMoney", "date": 1_772_600_100_000_i64, "body": RECEIVED},
        {"sender": "SOMEBANK", "date": 1_772_600_200_000_i64, "body": SENT},
    ]})
    .to_string()
}

fn path(id: &str) -> String {
    format!("/api/finance/import/{id}")
}

#[tokio::test]
async fn the_route_needs_the_web_sign_in() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    let id = open(&state, IMPORT_ACTION_NAME);
    let app = crate::create_router(state);
    let (status, _) = send(&app, call(&path(&id), &upload(), false)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_approved_import_writes_the_ledger_and_tells_the_model_only_counts() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    let id = open(&state, IMPORT_ACTION_NAME);
    state.device_actions.ack(&id).unwrap();
    let app = crate::create_router(state.clone());

    let (status, body) = send(&app, call(&path(&id), &upload(), true)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ledger = std::fs::read_to_string(vault.path().join("_data/finance/ledger.md")).unwrap();
    assert!(ledger.contains("47152250553"), "the ledger holds the row");

    let outcome = state.device_actions.outcome(&id).unwrap();
    assert_eq!(outcome["outcome"], "imported");
    assert_eq!(
        (
            outcome["seen"].as_u64(),
            outcome["ignored"].as_u64(),
            outcome["added"].as_u64()
        ),
        (Some(3), Some(1), Some(2))
    );
    for text in [body, outcome.to_string()] {
        for secret in ["47152250553", "0700000000", "<NAME>", "32,000", "You have"] {
            assert!(
                !text.contains(secret),
                "{secret} reached the response or the model's result"
            );
        }
    }
}

#[tokio::test]
async fn the_id_works_once_only_after_the_phone_acknowledged_and_only_for_this_action() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    let id = open(&state, IMPORT_ACTION_NAME);
    let other = open(&state, hq_tools::calendar::ACTION_NAME);
    state.device_actions.ack(&other).unwrap();
    let app = crate::create_router(state.clone());

    assert_eq!(
        send(&app, call(&path(&id), &upload(), true)).await.0,
        StatusCode::NOT_FOUND,
        "not acknowledged yet"
    );
    assert_eq!(
        send(&app, call(&path(&other), &upload(), true)).await.0,
        StatusCode::NOT_FOUND,
        "another kind of action"
    );
    assert_eq!(
        send(&app, call(&path("0000"), &upload(), true)).await.0,
        StatusCode::NOT_FOUND
    );

    state.device_actions.ack(&id).unwrap();
    assert_eq!(
        send(&app, call(&path(&id), &upload(), true)).await.0,
        StatusCode::OK
    );
    assert_eq!(
        send(&app, call(&path(&id), &upload(), true)).await.0,
        StatusCode::CONFLICT,
        "single use"
    );
    assert!(!vault.path().join("_data/finance/.ledger.md.tmp").exists());
}

#[tokio::test]
async fn a_phone_cannot_widen_the_senders_it_was_told_to_read() {
    let vault = tempfile::tempdir().unwrap();
    let state = state_in(vault.path());
    let id = open(&state, IMPORT_ACTION_NAME);
    state.device_actions.ack(&id).unwrap();
    let app = crate::create_router(state.clone());
    let only_other = json!({"messages": [
        {"sender": "SOMEBANK", "date": 1_772_600_000_000_i64, "body": SENT},
    ]})
    .to_string();
    assert_eq!(
        send(&app, call(&path(&id), &only_other, true)).await.0,
        StatusCode::OK
    );
    let outcome = state.device_actions.outcome(&id).unwrap();
    assert_eq!(
        (outcome["ignored"].as_u64(), outcome["added"].as_u64()),
        (Some(1), Some(0))
    );
}

fn request(method: &str, path: &str, body: &str, extra: Option<(&str, &str)>) -> Request<Body> {
    let mut req = call(path, body, true);
    *req.method_mut() = method.parse().unwrap();
    if let Some((name, value)) = extra {
        req.headers_mut().insert(
            axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
            value.parse().unwrap(),
        );
    }
    req
}

const OWNER_ROUTES: [(&str, &str, &str); 3] = [
    ("POST", AUTO_IMPORT_PATH, r#"{"messages":[]}"#),
    ("GET", REVIEW_PATH, ""),
    ("POST", REVIEW_PATH, r#"{"edits":[]}"#),
];

#[tokio::test]
async fn the_owner_routes_refuse_api_keys_strangers_and_an_open_server() {
    let vault = tempfile::tempdir().unwrap();
    let app = crate::create_router(state_in(vault.path()));
    let open_server = crate::create_router(Arc::new(WsState::new(vault.path().into(), None)));
    for (method, route, body) in OWNER_ROUTES {
        let keyed = request(method, route, body, Some(("x-api-key", "mcp")));
        assert_eq!(send(&app, keyed).await.0, StatusCode::FORBIDDEN, "{route}");
        let mut stranger = request(method, route, body, None);
        stranger.headers_mut().remove("authorization");
        assert_eq!(
            send(&app, stranger).await.0,
            StatusCode::UNAUTHORIZED,
            "{route}"
        );
        let mut unsigned = request(method, route, body, None);
        unsigned.headers_mut().remove("authorization");
        assert!(
            !send(&open_server, unsigned).await.0.is_success(),
            "{route}"
        );
    }
    assert!(!vault.path().join(LEDGER_REL).exists());
}

#[tokio::test]
async fn auto_import_reads_only_the_fixed_senders_and_review_confirms_a_row() {
    let vault = tempfile::tempdir().unwrap();
    let app = crate::create_router(state_in(vault.path()));
    let mut widened: Value = serde_json::from_str(&upload()).unwrap();
    widened["senders"] = json!(["SOMEBANK"]);
    let post = |path: &str, body: String| request("POST", path, &body, None);

    let (status, body) = send(&app, post(AUTO_IMPORT_PATH, widened.to_string())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let receipt: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (receipt["ignored"].as_u64(), receipt["added"].as_u64()),
        (Some(1), Some(2))
    );
    let (_, body) = send(&app, post(AUTO_IMPORT_PATH, upload())).await;
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["added"], 0);

    let res = app
        .clone()
        .oneshot(request("GET", REVIEW_PATH, "", None))
        .await
        .unwrap();
    assert_eq!(res.headers()["cache-control"], "no-store");
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let rows: Value = serde_json::from_slice(&bytes).unwrap();
    let row = &rows["rows"][0];
    let edit = json!({"edits": [{
        "key": row["key"],
        "expect": {"status": row["status"], "category": row["category"], "flow": row["flow"]},
        "category": "rent",
        "status": "confirmed",
    }]});
    let (status, body) = send(&app, post(REVIEW_PATH, edit.to_string())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("applied"), "{body}");
    let (_, body) = send(&app, post(REVIEW_PATH, edit.to_string())).await;
    assert!(body.contains("stale"), "{body}");

    send(&app, post(AUTO_IMPORT_PATH, upload())).await;
    let (_, body) = send(&app, request("GET", REVIEW_PATH, "", None)).await;
    let left: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        left["rows"].as_array().unwrap().len(),
        1,
        "the edit survived a re-import"
    );
}

#[tokio::test]
async fn a_damaged_ledger_is_refused_with_a_fixed_word_and_left_alone() {
    let vault = tempfile::tempdir().unwrap();
    let path = vault.path().join(LEDGER_REL);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "# Not a ledger\n").unwrap();
    let app = crate::create_router(state_in(vault.path()));
    let (status, body) = send(&app, request("POST", AUTO_IMPORT_PATH, &upload(), None)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body, r#"{"error":"ledger_unreadable"}"#);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Not a ledger\n");
}
