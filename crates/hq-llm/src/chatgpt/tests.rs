use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hq_core::types::{ChatMessage, MessageRole, ToolCall, ToolDefinition};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use wiremock::matchers::{body_string_contains, header, header_exists, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::store::{self, Account, Tokens};
use super::*;
use crate::provider::{ChatRequest, LlmError, LlmProvider};

struct World {
    server: MockServer,
    plan: Plan,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let plan = Plan {
        endpoints: Endpoints::custom(&server.uri()),
        path: dir.path().join(store::FILE_NAME),
    };
    World {
        server,
        plan,
        _dir: dir,
    }
}

fn param(url: &str, name: &str) -> Option<String> {
    url::Url::parse(url)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
}

fn id_token(issuer: &str, nonce: &str) -> String {
    let claims = json!({
        "iss": issuer, "aud": "client_1", "sub": "user-1", "email": "owner@example.com",
        "nonce": nonce, "exp": chrono::Utc::now().timestamp() + 600,
    });
    format!("e30.{}.sig", URL_SAFE_NO_PAD.encode(claims.to_string()))
}

fn grant(access: &str, refresh: &str, id_token: Option<String>) -> Value {
    let mut body = json!({
        "access_token": access, "refresh_token": refresh, "token_type": "Bearer",
        "expires_in": 3600, "scope": "openid offline_access chatgpt.tokens.use.direct",
    });
    if let Some(id) = id_token {
        body["id_token"] = json!(id);
    }
    body
}

async fn token_answers(world: &World, body: Value, status: u16) {
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/token"))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .up_to_n_times(1)
        .mount(&world.server)
        .await;
}

fn signed_in(world: &World, access: &str, expires_in: i64) {
    let account = Account {
        host_id: "urn:uuid:1".into(),
        client_id: Some("client_1".into()),
        subject: Some("user-1".into()),
        email: Some("owner@example.com".into()),
        tokens: Some(Tokens {
            access: access.into(),
            refresh: "refresh-1".into(),
            expires_at: chrono::Utc::now().timestamp() + expires_in,
        }),
    };
    store::write(&world.plan.path, &account).unwrap();
}

#[test]
fn the_sign_in_file_is_one_every_sandbox_walls_off() {
    assert!(hq_core::config::SIGN_IN_FILES.contains(&store::FILE_NAME));
}

#[tokio::test]
async fn a_sign_in_registers_this_device_and_keeps_the_tokens_private() {
    let world = world().await;
    let pending = world.plan.begin(4321).unwrap();
    let url = &pending.authorize_url;
    assert_eq!(param(url, "client_id").unwrap(), "dynamic_agent_client");
    assert_eq!(param(url, "agent_name_hint").unwrap(), "Agent HQ");
    assert_eq!(param(url, "code_challenge_method").unwrap(), "S256");
    assert_eq!(
        param(url, "redirect_uri").unwrap(),
        "http://127.0.0.1:4321/auth/callback"
    );
    assert!(
        param(url, "ext_agent_host_id")
            .unwrap()
            .starts_with("urn:uuid:")
    );
    assert!(
        param(url, "scope")
            .unwrap()
            .contains("chatgpt.tokens.use.direct")
    );

    let nonce = param(url, "nonce").unwrap();
    let issuer = world.plan.endpoints.issuer.clone();
    token_answers(
        &world,
        grant("access-1", "refresh-1", Some(id_token(&issuer, &nonce))),
        200,
    )
    .await;
    let back = format!(
        "http://127.0.0.1:4321/auth/callback?code=abc&state={}&client_id=client_1",
        param(url, "state").unwrap()
    );
    let account = world
        .plan
        .finish(&pending, &parse_callback(&back).unwrap())
        .await
        .unwrap();
    assert_eq!(account.email.as_deref(), Some("owner@example.com"));
    assert_eq!(account.client_id.as_deref(), Some("client_1"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&world.plan.path)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0);
    }

    // The next sign-in reuses the registration and the device's id.
    let again = world.plan.begin(4321).unwrap();
    assert_eq!(
        param(&again.authorize_url, "client_id").unwrap(),
        "client_1"
    );
    assert_eq!(param(&again.authorize_url, "agent_name_hint"), None);
    assert_eq!(
        param(&again.authorize_url, "ext_agent_host_id"),
        param(url, "ext_agent_host_id")
    );
}

#[tokio::test]
async fn a_sign_in_is_refused_without_plan_use_or_with_the_wrong_state() {
    let world = world().await;
    let pending = world.plan.begin(1).unwrap();
    let other = parse_callback("code=abc&state=nope&client_id=client_1").unwrap();
    assert_eq!(
        world.plan.finish(&pending, &other).await.unwrap_err(),
        Failure::NotOurs
    );
    let state = param(&pending.authorize_url, "state").unwrap();
    let declined = parse_callback(&format!("error=access_denied&state={state}")).unwrap();
    assert_eq!(
        world.plan.finish(&pending, &declined).await.unwrap_err(),
        Failure::Declined
    );
    let mut identity_only = grant("a", "r", None);
    identity_only["scope"] = json!("openid email");
    token_answers(&world, identity_only, 200).await;
    let back = parse_callback(&format!("code=abc&state={state}&client_id=client_1")).unwrap();
    assert_eq!(
        world.plan.finish(&pending, &back).await.unwrap_err(),
        Failure::NoPlan
    );
    assert!(store::read(&world.plan.path).tokens.is_none());
}

#[test]
fn only_a_callback_address_is_read_as_one() {
    for bad in [
        "",
        "hello",
        "https://example.com/?code=a&state=b",
        "http://127.0.0.1:1/auth/callback?state=b",
    ] {
        assert!(parse_callback(bad).is_err(), "{bad}");
    }
    let pasted = "  http://127.0.0.1:9/auth/callback?code=a%2Bb&state=s#x  ";
    assert_eq!(parse_callback(pasted).unwrap().code.as_deref(), Some("a+b"));
}

async fn get(port: u16, target: &str, host: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let request = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer
}

#[tokio::test]
async fn the_listener_waits_past_strangers_for_the_browser() {
    let world = world().await;
    let listener = Listener::open().await.unwrap();
    let port = listener.port;
    let pending = world.plan.begin(port).unwrap();
    let state = param(&pending.authorize_url, "state").unwrap();
    let waiting = tokio::spawn(async move { listener.callback(&pending).await });
    let here = format!("127.0.0.1:{port}");
    let good = format!("/auth/callback?code=c&state={state}&client_id=client_1");
    assert!(
        get(port, "/auth/callback?code=c&state=x", &here)
            .await
            .starts_with("HTTP/1.1 404")
    );
    assert!(
        get(port, &good, "evil.example.com")
            .await
            .starts_with("HTTP/1.1 404")
    );
    assert!(get(port, &good, &here).await.starts_with("HTTP/1.1 200"));
    assert_eq!(waiting.await.unwrap().unwrap().code.as_deref(), Some("c"));
}

#[tokio::test]
async fn an_ending_token_is_renewed_and_the_new_refresh_token_saved() {
    let world = world().await;
    signed_in(&world, "old", 10);
    token_answers(&world, grant("new", "refresh-2", None), 200).await;
    assert_eq!(access_token(&world.plan, None).await.unwrap(), "new");
    let account = store::read(&world.plan.path);
    assert_eq!(account.tokens.unwrap().refresh, "refresh-2");
    // A second call has nothing to renew.
    assert_eq!(access_token(&world.plan, None).await.unwrap(), "new");
}

#[tokio::test]
async fn a_dead_refresh_token_asks_for_a_new_sign_in_and_an_outage_keeps_it() {
    let world = world().await;
    signed_in(&world, "old", 10);
    token_answers(&world, json!({"error": "server_error"}), 503).await;
    assert!(matches!(
        access_token(&world.plan, None).await.unwrap_err(),
        Failure::Unreachable(_)
    ));
    assert!(store::read(&world.plan.path).tokens.is_some());
    token_answers(&world, json!({"error": "refresh_token_reused"}), 400).await;
    assert_eq!(
        access_token(&world.plan, None).await.unwrap_err(),
        Failure::SignInAgain
    );
    let account = store::read(&world.plan.path);
    assert!(account.tokens.is_none());
    assert_eq!(account.client_id.as_deref(), Some("client_1"));
}

#[tokio::test]
async fn signing_out_revokes_and_forgets_all_but_the_device_id() {
    let world = world().await;
    signed_in(&world, "a", 3600);
    Mock::given(method("POST"))
        .and(path("/api/accounts/oauth/revoke"))
        .and(body_string_contains("token=refresh-1"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&world.server)
        .await;
    assert!(sign_out(&world.plan).await.unwrap());
    let account = store::read(&world.plan.path);
    assert_eq!(account.host_id, "urn:uuid:1");
    assert!(account.tokens.is_none() && account.client_id.is_none());
}

#[tokio::test]
async fn signing_out_revokes_where_the_issuer_says() {
    let world = world().await;
    signed_in(&world, "a", 3600);
    let said = format!("{}/oauth/elsewhere", world.server.uri());
    Mock::given(method("GET"))
        .and(path("/.well-known/openid-configuration"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "revocation_endpoint": said })),
        )
        .mount(&world.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/oauth/elsewhere"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&world.server)
        .await;
    assert!(sign_out(&world.plan).await.unwrap());
}

fn request() -> ChatRequest {
    let message = |role, content: &str| ChatMessage {
        role,
        content: content.into(),
        tool_calls: Vec::new(),
        tool_call_id: None,
        reasoning_content: None,
        image_parts: Vec::new(),
    };
    let mut asked = message(MessageRole::Assistant, "");
    asked.tool_calls.push(ToolCall {
        id: "call_1".into(),
        name: "vault_search".into(),
        arguments: json!({"q": "a"}),
    });
    let mut answered = message(MessageRole::Tool, "found");
    answered.tool_call_id = Some("call_1".into());
    ChatRequest {
        model: DEFAULT_MODEL.into(),
        messages: vec![
            message(MessageRole::System, "be brief"),
            message(MessageRole::User, "find it"),
            asked,
            answered,
        ],
        tools: vec![ToolDefinition {
            name: "vault_search".into(),
            description: "search".into(),
            parameters: json!({"type": "object"}),
        }],
        temperature: Some(0.2),
        max_tokens: Some(100),
    }
}

#[test]
fn a_request_carries_only_what_the_route_takes() {
    let provider = ChatgptProvider::with_plan(
        Plan {
            endpoints: Endpoints::default(),
            path: "unused".into(),
        },
        Some("low".into()),
    );
    let body = provider.body(&request(), true);
    assert_eq!(body["store"], json!(false));
    assert_eq!(body["stream"], json!(true));
    assert_eq!(body["instructions"], json!("be brief"));
    assert_eq!(body["reasoning"]["effort"], json!("low"));
    for refused in [
        "max_output_tokens",
        "temperature",
        "top_p",
        "user",
        "metadata",
    ] {
        assert!(body.get(refused).is_none(), "{refused}");
    }
    assert_eq!(body["tools"][0]["type"], json!("namespace"));
    assert_eq!(body["tools"][0]["tools"][0]["name"], json!("vault_search"));
    let call = body["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["type"] == "function_call")
        .unwrap();
    assert_eq!(call["namespace"], json!("hq"));
}

#[test]
fn turns_that_begin_the_same_way_carry_the_same_cache_name() {
    let provider = ChatgptProvider::with_plan(
        Plan {
            endpoints: Endpoints::default(),
            path: "unused".into(),
        },
        None,
    );
    let key = |r: &ChatRequest| {
        provider.body(r, true)["prompt_cache_key"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = request();
    let mut later = request();
    later.messages.truncate(2);
    later.messages[1].content = "find something else".into();
    assert_eq!(key(&first), key(&later));
    assert!(key(&first).len() <= 64);
    let mut another = request();
    another.messages[0].content = "summarise".into();
    assert_ne!(key(&first), key(&another));
}

fn sse(events: &[Value]) -> ResponseTemplate {
    let body: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
    ResponseTemplate::new(200).set_body_raw(body, "text/event-stream")
}

fn answer() -> ResponseTemplate {
    sse(&[
        json!({"type": "response.output_item.added", "output_index": 0, "item":
            {"type": "function_call", "call_id": "call_2", "name": "vault_search", "namespace": "hq", "arguments": ""}}),
        json!({"type": "response.function_call_arguments.delta", "output_index": 0, "delta": "{\"q\":\"b\"}"}),
        json!({"type": "response.completed", "response": {"model": "gpt-6-luna", "status": "completed",
            "usage": {"input_tokens": 7, "output_tokens": 3}}}),
    ])
}

#[tokio::test]
async fn a_turn_is_streamed_from_the_plan_and_a_turned_down_token_is_renewed() {
    let world = world().await;
    signed_in(&world, "ended-early", 3600);
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .and(header("authorization", "Bearer ended-early"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&world.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .and(header("authorization", "Bearer renewed"))
        .and(header_exists("session-id"))
        .respond_with(answer())
        .expect(1)
        .mount(&world.server)
        .await;
    token_answers(&world, grant("renewed", "refresh-2", None), 200).await;
    let provider = ChatgptProvider::with_plan(world.plan.clone(), None);
    let reply = provider.chat(&request()).await.unwrap();
    assert_eq!(reply.message.tool_calls[0].name, "vault_search");
    assert_eq!(reply.message.tool_calls[0].arguments, json!({"q": "b"}));
    assert_eq!((reply.input_tokens, reply.output_tokens), (7, 3));
}

#[tokio::test]
async fn a_used_up_share_reads_as_out_of_credit() {
    let world = world().await;
    signed_in(&world, "a", 3600);
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(sse(&[
            json!({"type": "response.failed", "response": {"error":
            {"code": "subscription_sharing_usage_limit_exceeded", "message": "limit"}}}),
        ]))
        .mount(&world.server)
        .await;
    let provider = ChatgptProvider::with_plan(world.plan.clone(), None);
    let error = provider.chat(&request()).await.unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<LlmError>(),
            Some(LlmError::Auth { status: 402, .. })
        ),
        "{error:#}"
    );
}

#[tokio::test]
async fn the_account_lists_its_models_and_luna_is_chosen() {
    let world = world().await;
    signed_in(&world, "a", 3600);
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": [
            {"slug": "gpt-6.1-sol", "display_name": "GPT-6.1 Sol", "visibility": "list"},
            {"slug": "hidden", "display_name": "Hidden", "visibility": "hide"},
            {"slug": "gpt-6-luna", "display_name": "GPT-6 Luna", "visibility": "list"},
        ]})))
        .mount(&world.server)
        .await;
    let models = list_models(&world.plan).await.unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(choose_model(&models), "gpt-6-luna");
    assert_eq!(choose_model(&models[..1]), "gpt-6.1-sol");
    assert_eq!(choose_model(&[]), "gpt-6-luna");
}
