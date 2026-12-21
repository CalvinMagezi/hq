//! The owner-approved client registry: ChatGPT, Gemini or any fixed client the owner adds.

use super::*;

const CB: &str = "https://app.example.com/oauth/callback";

async fn add(app: &axum::Router, with_secret: bool) -> Value {
    let (status, _, body) = send(
        app,
        post_json(
            "/api/oauth/clients",
            json!({"name": "Example Assistant", "redirect_uris": [CB], "with_secret": with_secret}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn authorize_for(client_id: &str, redirect: &str) -> Request<Body> {
    let q = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", redirect),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
            ("state", "their-state"),
            ("resource", "https://hq.example.com/mcp"),
        ])
        .finish();
    Request::get(format!("/oauth/authorize?{q}"))
        .header("host", "hq.example.ts.net")
        .body(Body::empty())
        .unwrap()
}

async fn arm(app: &axum::Router) {
    let (status, _, _) = send(app, post_json("/api/oauth/connector/arm", json!({}))).await;
    assert_eq!(status, StatusCode::OK);
}

/// Authorizes as a registry client, approves, and returns the code.
async fn approved(app: &axum::Router, client_id: &str) -> String {
    arm(app).await;
    let (status, location, cookie, _) = send_full(app, authorize_for(client_id, CB)).await;
    assert_eq!(status, StatusCode::FOUND);
    let cookie = cookie.unwrap();
    let id = location.unwrap();
    let id = id.strip_prefix("/connect?request=").unwrap();
    let shown = with_cookie(get(&format!("/api/oauth/requests/{id}")), &cookie);
    let (_, _, shown) = send(app, shown).await;
    assert_eq!(shown["client_name"], "Example Assistant");
    assert_eq!(shown["redirect_host"], "app.example.com");
    let approve = post_json(
        &format!("/api/oauth/requests/{id}/approve"),
        json!({"scope": "read_only"}),
    );
    let (status, _, decided) = send(app, with_cookie(approve, &cookie)).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    let redirect = url::Url::parse(decided["redirect"].as_str().unwrap()).unwrap();
    let params: HashMap<_, _> = redirect.query_pairs().into_owned().collect();
    assert_eq!(params["state"], "their-state");
    params["code"].clone()
}

fn code_form(code: &str, client_id: &str, extra: &[(&str, &str)]) -> Request<Body> {
    let mut pairs = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("client_id", client_id),
        ("code_verifier", VERIFIER),
        ("redirect_uri", CB),
    ];
    pairs.extend_from_slice(extra);
    post_form("/oauth/token", &pairs)
}

fn basic(client_id: &str, secret: &str) -> String {
    use base64::Engine;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{client_id}:{secret}"))
    )
}

#[tokio::test]
async fn an_unknown_client_is_refused() {
    let app = app();
    arm(&app).await;
    for id in ["hqclient_nothing", "https://evil.example/client.json"] {
        let res = app.clone().oneshot(authorize_for(id, CB)).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{id}");
    }
}

#[tokio::test]
async fn a_public_registry_client_runs_the_whole_flow_on_pkce_alone() {
    let app = app();
    let client = add(&app, false).await;
    assert!(client["client_secret"].is_null());
    let id = client["client_id"].as_str().unwrap();
    let code = approved(&app, id).await;
    let (status, _, tokens) = send(&app, code_form(&code, id, &[])).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let access = tokens["access_token"].as_str().unwrap();
    let (status, _, ok) = send(&app, mcp(access, call("vault_search"))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(ok.to_string().contains("vault_search"), "{ok}");
    // A verifier that does not match the challenge is still refused.
    let code = approved(&app, id).await;
    let mut bad = code_form(&code, id, &[]);
    *bad.body_mut() = Body::from(format!(
        "grant_type=authorization_code&code={code}&client_id={id}&redirect_uri={CB}\
         &code_verifier={}",
        "a".repeat(43)
    ));
    let (status, _, _) = send(&app, bad).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_client_with_a_secret_authenticates_by_post_or_by_basic_and_refreshes() {
    let app = app();
    let client = add(&app, true).await;
    let id = client["client_id"].as_str().unwrap();
    let secret = client["client_secret"].as_str().unwrap();

    let code = approved(&app, id).await;
    let (status, _, tokens) = send(&app, code_form(&code, id, &[("client_secret", secret)])).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let refresh = tokens["refresh_token"].as_str().unwrap();

    let refresh_form = |extra: &[(&str, &str)]| {
        let mut pairs = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
            ("client_id", id),
        ];
        pairs.extend_from_slice(extra);
        post_form("/oauth/token", &pairs)
    };
    let (status, _, _) = send(&app, refresh_form(&[])).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, renewed) = send(&app, refresh_form(&[("client_secret", secret)])).await;
    assert_eq!(status, StatusCode::OK, "{renewed}");

    // client_secret_basic, with the id taken from the header alone.
    let code = approved(&app, id).await;
    let mut req = code_form(&code, id, &[]);
    req.headers_mut()
        .insert("authorization", basic(id, secret).parse().unwrap());
    let (status, _, tokens) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
}

#[tokio::test]
async fn a_wrong_or_missing_secret_is_refused_and_does_not_spend_the_code() {
    let app = app();
    let client = add(&app, true).await;
    let id = client["client_id"].as_str().unwrap();
    let secret = client["client_secret"].as_str().unwrap();
    let code = approved(&app, id).await;

    let (status, _, body) = send(
        &app,
        code_form(&code, id, &[("client_secret", "hqs_wrong")]),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "invalid_client");
    let (status, _, _) = send(&app, code_form(&code, id, &[])).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let mut req = code_form(&code, id, &[]);
    req.headers_mut()
        .insert("authorization", basic(id, "hqs_wrong").parse().unwrap());
    let (status, _, _) = send(&app, req).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // The code survived those attempts.
    let (status, _, _) = send(&app, code_form(&code, id, &[("client_secret", secret)])).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_redirect_that_is_not_listed_exactly_is_refused() {
    let app = app();
    let client = add(&app, false).await;
    let id = client["client_id"].as_str().unwrap();
    arm(&app).await;
    for bad in [
        "https://app.example.com/oauth/callback/",
        "https://app.example.com/oauth/callback?x=1",
        "https://evil.example.com/oauth/callback",
        "https://app.example.com:8443/oauth/callback",
        "https://claude.ai/api/mcp/auth_callback",
    ] {
        let res = app.clone().oneshot(authorize_for(id, bad)).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn a_registry_client_cannot_use_another_clients_code() {
    let app = app();
    let a = add(&app, false).await;
    let b = add(&app, false).await;
    let code = approved(&app, a["client_id"].as_str().unwrap()).await;
    let (status, _, _) = send(
        &app,
        code_form(&code, b["client_id"].as_str().unwrap(), &[]),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn removing_a_client_ends_its_grants_and_leaves_claude_alone() {
    let (app, state, _vault) = app_and_db();
    let client = add(&app, false).await;
    let id = client["client_id"].as_str().unwrap();
    let code = approved(&app, id).await;
    let (_, _, tokens) = send(&app, code_form(&code, id, &[])).await;
    let access = tokens["access_token"].as_str().unwrap();
    let refresh = tokens["refresh_token"].as_str().unwrap();
    // Claude connects too.
    let claude = approved_code(&app, "read_only").await;
    let (_, claude_tokens) = exchange(&app, &claude).await;
    let claude_access = claude_tokens["access_token"].as_str().unwrap();

    let (status, _, _) = send(
        &app,
        post_json(&format!("/api/oauth/clients/{id}/remove"), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(&app, mcp(access, call("vault_search"))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let form = post_form(
        "/oauth/token",
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
            ("client_id", id),
        ],
    );
    let (status, _, _) = send(&app, form).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, _) = send(&app, mcp(claude_access, call("vault_search"))).await;
    assert_eq!(status, StatusCode::OK);
    // It cannot start a new connection either.
    arm(&app).await;
    let res = app.clone().oneshot(authorize_for(id, CB)).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let (status, _, _) = send(
        &app,
        post_json(&format!("/api/oauth/clients/{id}/remove"), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let listed = state
        .db
        .with_conn(hq_db::mcp_connector::clients::list_clients);
    assert!(listed.unwrap().is_empty());
}

#[tokio::test]
async fn a_secret_is_never_stored_or_listed_in_clear() {
    let (app, state, _vault) = app_and_db();
    let client = add(&app, true).await;
    let secret = client["client_secret"].as_str().unwrap();
    let (_, _, status) = send(&app, get("/api/oauth/connector")).await;
    assert!(!status.to_string().contains(secret));
    assert_eq!(status["clients"][0]["has_secret"], true);
    let stored: String = state
        .db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT secret_hash FROM mcp_oauth_clients", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_ne!(stored, secret);
    assert_eq!(stored.len(), 64);
}

#[tokio::test]
async fn bad_client_entries_are_refused() {
    let app = app();
    for body in [
        json!({"name": "", "redirect_uris": [CB]}),
        json!({"name": "X", "redirect_uris": []}),
        json!({"name": "X", "redirect_uris": ["https://*.example.com/cb"]}),
        json!({"name": "X", "redirect_uris": ["http://app.example.com/cb"]}),
        json!({"name": "X", "redirect_uris": ["https://app.example.com/cb#frag"]}),
        json!({"name": "X", "redirect_uris": ["https://user:pw@app.example.com/cb"]}),
    ] {
        let (status, _, _) = send(&app, post_json("/api/oauth/clients", body.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
}
