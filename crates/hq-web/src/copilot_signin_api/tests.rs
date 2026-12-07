use super::*;
use crate::setup_api::TEST_ENV_LOCK;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn router(token: Option<&str>, vault: &std::path::Path) -> axum::Router {
    let mut state = WsState::new(vault.to_path_buf(), None);
    state.web_auth_token = token.map(str::to_string);
    crate::create_router(Arc::new(state))
}

fn req(verb: &str, uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(verb)
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", "Bearer s3cret")
        .header("x-hq-client", "web")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn json_of(app: &axum::Router, r: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(r).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn github() -> MockServer {
    let server = MockServer::start().await;
    let uri = server.uri();
    let ok = |v: Value| ResponseTemplate::new(200).set_body_json(v);
    Mock::given(method("POST"))
        .and(path("/login/device/code"))
        .respond_with(ok(json!({
            "device_code": "dc", "user_code": "WXYZ-9876",
            "verification_uri": format!("{uri}/login/device"), "expires_in": 900, "interval": 0
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .respond_with(ok(json!({"access_token": "gho_websecret"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/v2/token"))
        .respond_with(ok(
            json!({"token": "tid=x;exp=1", "refresh_in": 1500, "endpoints": {"api": uri}}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/user"))
        .respond_with(ok(
            json!({"login": "octo", "copilot_plan": "individual_pro"}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .respond_with(ok(json!({"data": [{
            "id": "claude-haiku-5.5", "model_picker_enabled": true,
            "policy": {"state": "enabled"},
            "capabilities": {"type": "chat", "supports": {"tool_calls": true}},
            "supported_endpoints": ["/v1/messages"]
        }]})))
        .mount(&server)
        .await;
    server
}

/// This test owns the process env and the one flow while it holds `TEST_ENV_LOCK`.
#[tokio::test]
async fn the_page_connects_a_seat_stores_it_privately_and_never_shows_the_token() {
    let _env = TEST_ENV_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.yaml");
    unsafe {
        std::env::set_var("HQ_CONFIG_PATH", &config_path);
        for name in ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"] {
            std::env::remove_var(name);
        }
    }
    let server = github().await;
    *TEST_ENDPOINTS.lock().unwrap() = Some((
        Endpoints::custom(&server.uri(), &server.uri()),
        Duration::ZERO,
    ));

    // Without a web token nothing starts.
    let open = router(None, dir.path());
    let (status, _) = json_of(&open, req("POST", "/api/copilot/signin", "{}")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let app = router(Some("s3cret"), dir.path());
    let (_, before) = json_of(&app, req("GET", "/api/copilot/signin", "")).await;
    assert_eq!(before["connected"], false);

    let (status, started) = json_of(&app, req("POST", "/api/copilot/signin", "{}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        matches!(
            started["phase"].as_str(),
            Some("code" | "checking" | "done")
        ),
        "{started}"
    );

    let mut last = Value::Null;
    for _ in 0..50 {
        let (_, v) = json_of(&app, req("GET", "/api/copilot/signin", "")).await;
        last = v;
        if last["phase"] == "done" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(last["phase"], "done", "{last}");
    assert_eq!(last["model"], "claude-haiku-5.5");
    assert_eq!(last["connected"], true);
    assert_eq!(last["source"], "signin");
    assert!(
        !last.to_string().contains("gho_websecret"),
        "the token is never returned"
    );

    let token_file = dir.path().join("copilot-token");
    assert_eq!(
        std::fs::read_to_string(&token_file).unwrap().trim(),
        "gho_websecret"
    );
    let saved = HqConfig::load_from_path(&config_path).unwrap();
    assert_eq!(saved.backends.primary, "copilot");
    assert!(
        !std::fs::read_to_string(&config_path)
            .unwrap()
            .contains("gho_websecret")
    );

    let (_, out) = json_of(&app, req("POST", "/api/copilot/signout", "")).await;
    assert_eq!(out["removed"], true);
    assert!(!token_file.exists());

    *TEST_ENDPOINTS.lock().unwrap() = None;
    unsafe { std::env::remove_var("HQ_CONFIG_PATH") };
}
