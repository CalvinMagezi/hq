use super::*;
use crate::tls::tests::support::{WEB_TOKEN, mint_grant, world, world_with};

async fn door(router: Router, state: Arc<WsState>) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = guard(router, state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

async fn call(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)]) -> u16 {
    let mut req = reqwest::Client::new()
        .request(method.parse().unwrap(), format!("http://{addr}{path}"))
        .header("content-type", "application/json")
        .body(if method == "POST" { "{}" } else { "" });
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    req.send().await.unwrap().status().as_u16()
}

fn device_token(state: &WsState) -> String {
    let now = chrono::Utc::now().timestamp();
    hq_db::web_auth::mint(&state.db, "phone", now, None)
        .unwrap()
        .token
}

/// Mutation: `is_device` returns true for everything. The configured token then reaches `/api`.
#[tokio::test]
async fn only_a_device_sign_in_gets_past_the_sign_in() {
    let w = world();
    let addr = door(w.router.clone(), w.state.clone()).await;
    let device = format!("Bearer {}", device_token(&w.state));
    assert_eq!(
        call(addr, "GET", "/api/tree", &[("authorization", &device)]).await,
        200
    );
    let grant = mint_grant(&w.state);
    for secret in [WEB_TOKEN, grant.access_token.as_str(), "hqw_notadevice"] {
        let bearer = format!("Bearer {secret}");
        for path in ["/api/tree", "/api/hello", "/ws", "/"] {
            assert_eq!(
                call(addr, "GET", path, &[("authorization", &bearer)]).await,
                401,
                "{path} took a credential that is not a device sign-in"
            );
        }
    }
    // 401 is what tells the web app to show its sign-in.
    for path in [
        "/api/tree",
        "/api/settings",
        "/api/auth/devices",
        "/api/unknown",
    ] {
        assert_eq!(call(addr, "GET", path, &[]).await, 401, "{path}");
    }
    assert_eq!(
        call(addr, "GET", "/api/tree", &[("authorization", "Basic abc")]).await,
        401
    );
    assert_eq!(call(addr, "POST", "/", &[]).await, 404);
}

#[tokio::test]
async fn mcp_oauth_hooks_health_setup_and_backups_never_answer() {
    let w = world();
    let addr = door(w.router.clone(), w.state.clone()).await;
    let device = format!("Bearer {}", device_token(&w.state));
    for path in [
        "/mcp",
        "/mcp/extra",
        "/oauth/authorize",
        "/oauth/token",
        "/.well-known/oauth-authorization-server",
        "/hooks/gmail",
        "/health",
        "/api/setup/status",
        "/backup/latest",
        "/backup/file/x",
        "/backup/fresh",
        "/github/connect/start",
        "/google/return",
        "/connect/return",
        "/api/hello?proof=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8",
    ] {
        for method in ["GET", "POST"] {
            for headers in [vec![], vec![("authorization", device.as_str())]] {
                assert_eq!(
                    call(addr, method, path, &headers).await,
                    404,
                    "{method} {path}"
                );
            }
        }
    }
}

#[tokio::test]
async fn a_signed_out_phone_can_load_the_app_say_hello_and_trade_a_code() {
    let w = world();
    let addr = door(w.router.clone(), w.state.clone()).await;
    assert_eq!(call(addr, "GET", "/api/hello", &[]).await, 200);
    // Past the door: the handler answers a wrong code, not the door's 404.
    assert_eq!(
        call(
            addr,
            "POST",
            crate::device_auth::EXCHANGE_PATH,
            &[("x-hq-client", "web")]
        )
        .await,
        401
    );
    // The socket is opened by the auth middleware only for a ticket.
    assert_ne!(call(addr, "GET", "/ws", &[]).await, 200);
    // No web build in a test: the fallback answers, not a refusal of the door's.
    let (code, _) = w.state.device_codes.issue(chrono::Utc::now().timestamp());
    let body = serde_json::json!({ "code": code });
    let answer = reqwest::Client::new()
        .post(format!(
            "http://{addr}{}",
            crate::device_auth::EXCHANGE_PATH
        ))
        .header("x-hq-client", "web")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status().as_u16(), 200);
    let token = answer.json::<serde_json::Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let bearer = format!("Bearer {token}");
    assert_eq!(
        call(addr, "GET", "/api/tree", &[("authorization", &bearer)]).await,
        200
    );
}

#[tokio::test]
async fn stays_shut_without_a_web_token_or_under_lite() {
    assert!(refusal(&world().state).is_none());
    assert!(refusal(&world_with(hq_core::config::Profile::Lite).state).is_some());
    let vault = tempfile::TempDir::new().unwrap();
    let no_token = WsState::new(vault.path().to_path_buf(), None);
    hq_db::web_auth::mint(&no_token.db, "phone", 0, None).unwrap();
    assert!(refusal(&no_token).is_some());
}
