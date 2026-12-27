use super::*;
use crate::setup_api::TEST_ENV_LOCK;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hq_llm::chatgpt::{Endpoints, store};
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

fn query(url: &str, name: &str) -> String {
    reqwest::Url::parse(url)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

/// Answer the token exchange for the sign-in that `authorize_url` asked for.
async fn openai_grants(server: &MockServer, authorize_url: &str) {
    let claims = json!({
        "iss": server.uri(), "aud": "client_1", "sub": "user-1", "email": "owner@example.com",
        "nonce": query(authorize_url, "nonce"), "exp": chrono::Utc::now().timestamp() + 600,
    });
    let id = format!("e30.{}.sig", URL_SAFE_NO_PAD.encode(claims.to_string()));
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "access-websecret", "refresh_token": "refresh-websecret",
            "expires_in": 3600, "scope": "openid offline_access chatgpt.tokens.use.direct",
            "id_token": id,
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": [
            {"slug": "gpt-6-sol", "display_name": "GPT-6 Sol", "visibility": "list"},
            {"slug": "gpt-6-luna", "display_name": "GPT-6 Luna", "visibility": "list"},
        ]})))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_pasted_address_connects_the_plan_and_answers_with_luna() {
    let _env = TEST_ENV_LOCK.lock().await;
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.yaml");
    std::fs::write(&config_path, "vault_path: /tmp/unused\n").unwrap();
    let plan = Plan {
        endpoints: Endpoints::custom(&server.uri()),
        path: dir.path().join(store::FILE_NAME),
    };
    *TEST_PLAN.lock().unwrap() = Some((plan, config_path.clone()));
    let app = router(Some("s3cret"), dir.path());

    // The phone app listens on its own port and hands the address on.
    let (status, started) =
        json_of(&app, req("POST", "/api/chatgpt/signin", r#"{"port":4321}"#)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(started["phase"], "waiting");
    let url = started["authorize_url"].as_str().unwrap().to_string();
    assert_eq!(
        query(&url, "redirect_uri"),
        "http://127.0.0.1:4321/auth/callback"
    );
    openai_grants(&server, &url).await;

    // A paste for some other attempt is turned away and waiting goes on.
    let (_, wrong) = json_of(
        &app,
        req(
            "POST",
            "/api/chatgpt/signin/callback",
            r#"{"url":"http://127.0.0.1:4321/auth/callback?code=c&state=other"}"#,
        ),
    )
    .await;
    assert_eq!(wrong["phase"], "waiting");
    assert!(wrong["rejected"]["message"].is_string());

    let paste = json!({"url": format!(
        "http://127.0.0.1:4321/auth/callback?code=c1&state={}&client_id=client_1",
        query(&url, "state")
    )});
    let (_, done) = json_of(
        &app,
        req("POST", "/api/chatgpt/signin/callback", &paste.to_string()),
    )
    .await;
    assert_eq!(done["phase"], "done", "{done}");
    assert_eq!(done["connected"], true);
    assert_eq!(done["answering"], true);
    assert_eq!(done["model"], "gpt-6-luna");
    assert_eq!(done["email"], "owner@example.com");
    let text = done.to_string();
    assert!(!text.contains("websecret"), "no token leaves HQ: {text}");
    let config = std::fs::read_to_string(&config_path).unwrap();
    assert!(
        !config.contains("websecret"),
        "tokens stay out of config.yaml"
    );

    let (_, out) = json_of(&app, req("POST", "/api/chatgpt/signout", "")).await;
    assert_eq!(out["connected"], false, "{out}");
    *TEST_PLAN.lock().unwrap() = None;
}

#[tokio::test]
async fn a_server_with_no_web_token_will_not_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(None, dir.path());
    let (status, _) = json_of(&app, req("POST", "/api/chatgpt/signin", "{}")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
