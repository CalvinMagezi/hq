use super::*;
use wiremock::matchers::{body_partial_json, header, header_exists, method};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn wire<'a>(http: &'a Client, name: &'a str, url: &'a str) -> Wire<'a> {
    Wire {
        http,
        name,
        url,
        auth: None,
        secret: None,
    }
}

fn result(v: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"jsonrpc": "2.0", "id": "x", "result": v}))
}

fn asks(what: &str) -> wiremock::matchers::BodyPartialJsonMatcher {
    body_partial_json(json!({"method": what}))
}

async fn sent(server: &MockServer) -> Vec<(String, Request)> {
    let all = server.received_requests().await.unwrap();
    all.into_iter()
        .map(|r| {
            let body: Value = serde_json::from_slice(&r.body).unwrap();
            (body["method"].as_str().unwrap().to_string(), r)
        })
        .collect()
}

fn methods(sent: &[(String, Request)]) -> Vec<&str> {
    sent.iter().map(|(m, _)| m.as_str()).collect()
}

#[tokio::test]
async fn a_server_of_today_gets_requests_that_stand_alone() {
    let server = MockServer::start().await;
    let tools = json!([
        {"name": "ask", "inputSchema": {"properties": {"region": {"type": "string", "x-mcp-header": "Region"}}}},
        {"name": "bad", "inputSchema": {"properties": {"n": {"type": "number", "x-mcp-header": "N"}}}},
    ]);
    Mock::given(asks("tools/list"))
        .and(body_partial_json(json!({"params": {"cursor": "2"}})))
        .respond_with(result(json!({"tools": [{"name": "more"}]})))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(asks("tools/list"))
        .respond_with(result(json!({"tools": tools, "nextCursor": "2"})))
        .mount(&server)
        .await;
    Mock::given(asks("tools/call"))
        .respond_with(result(json!({"content": []})))
        .mount(&server)
        .await;
    let http = Client::new();
    let url = server.uri();
    let w = wire(&http, "today", &url);
    w.call("ask", &json!({"region": "eu"})).await.unwrap();
    let all = sent(&server).await;
    assert_eq!(methods(&all), ["tools/list", "tools/list", "tools/call"]);
    let (_, call) = &all[2];
    let h = |n: &str| call.headers.get(n).unwrap().to_str().unwrap();
    assert_eq!(h("mcp-protocol-version"), NOW);
    assert_eq!((h("mcp-method"), h("mcp-name")), ("tools/call", "ask"));
    assert_eq!(h("mcp-param-region"), "eu");
    let body: Value = serde_json::from_slice(&call.body).unwrap();
    assert_eq!(
        body["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"],
        NOW
    );
    // The tool with a broken mark is left out, the others stay.
    let names: Vec<_> = w.list().await.unwrap();
    let names: Vec<_> = names.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["ask", "more"]);
}

async fn older(server: &MockServer, session: &str) {
    Mock::given(asks("initialize"))
        .respond_with(
            result(json!({"protocolVersion": "2025-06-18", "capabilities": {}}))
                .insert_header("Mcp-Session-Id", session),
        )
        .mount(server)
        .await;
    Mock::given(asks("notifications/initialized"))
        .respond_with(ResponseTemplate::new(202))
        .mount(server)
        .await;
    Mock::given(header("Mcp-Session-Id", session))
        .and(asks("tools/list"))
        .respond_with(result(json!({"tools": [{"name": "do"}]})))
        .mount(server)
        .await;
    Mock::given(header("Mcp-Session-Id", session))
        .and(asks("tools/call"))
        .respond_with(result(
            json!({"content": [{"type": "text", "text": "done"}]}),
        ))
        .mount(server)
        .await;
}

#[tokio::test]
async fn an_older_server_gets_a_session_and_the_call_is_sent_once() {
    let server = MockServer::start().await;
    older(&server, "s1").await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_body_string("no session"))
        .with_priority(9)
        .mount(&server)
        .await;
    let http = Client::new();
    let url = server.uri();
    let w = wire(&http, "older", &url);
    w.call("do", &json!({})).await.unwrap();
    w.call("do", &json!({})).await.unwrap();
    let all = sent(&server).await;
    assert_eq!(
        methods(&all),
        [
            "tools/list",
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call",
            "tools/call"
        ]
    );
    let last = &all[4].1;
    assert_eq!(
        last.headers.get("mcp-protocol-version").unwrap(),
        "2025-06-18"
    );
    assert!(last.headers.get("mcp-method").is_none());
    let body: Value = serde_json::from_slice(&last.body).unwrap();
    assert!(body["params"].get("_meta").is_none());
}

#[tokio::test]
async fn a_session_that_is_over_is_opened_again() {
    let server = MockServer::start().await;
    older(&server, "s2").await;
    let http = Client::new();
    let url = server.uri();
    let w = wire(&http, "over", &url);
    let old = Known {
        era: Era::Session {
            version: "2025-06-18".into(),
            id: Some(HeaderValue::from_static("gone")),
        },
        headers: HashMap::new(),
        names: Vec::new(),
    };
    known().insert(w.key(), Arc::new(old));
    // Anything with another session, or none, is a 404 here, which is what the standard asks.
    w.call("do", &json!({})).await.unwrap();
    let all = sent(&server).await;
    assert_eq!(
        methods(&all),
        [
            "tools/call",
            "tools/list",
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call"
        ]
    );
}

#[tokio::test]
async fn a_call_that_failed_is_not_sent_again() {
    let server = MockServer::start().await;
    Mock::given(asks("tools/list"))
        .respond_with(result(json!({"tools": []})))
        .mount(&server)
        .await;
    Mock::given(asks("tools/call"))
        .respond_with(ResponseTemplate::new(500).set_body_string("halfway"))
        .mount(&server)
        .await;
    let http = Client::new();
    let url = server.uri();
    let w = wire(&http, "fails", &url);
    for _ in 0..2 {
        let e = w.call("pay", &json!({})).await.unwrap_err();
        assert!(e.to_string().contains("halfway"), "{e}");
    }
    let all = sent(&server).await;
    assert_eq!(methods(&all), ["tools/list", "tools/call", "tools/call"]);
}

#[tokio::test]
async fn a_server_that_is_only_newer_is_not_asked_for_a_session() {
    let server = MockServer::start().await;
    let no = json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32022, "message": "no",
        "data": {"supported": ["2031-01-01"]}}});
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_body_json(no))
        .mount(&server)
        .await;
    let http = Client::new();
    let url = server.uri();
    assert!(wire(&http, "newer", &url).list().await.is_err());
    assert_eq!(methods(&sent(&server).await), ["tools/list"]);
}

#[tokio::test]
async fn an_answer_in_a_stream_is_found_and_cleaned() {
    let server = MockServer::start().await;
    let stream = concat!(
        ": hello\r\n\r\n",
        "event: message\r\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\r\n\r\n",
        "data: {\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}\n\n",
        "data: {\"jsonrpc\":\"2.0\",\"id\":\"x\",\n",
        "data: \"result\":{\"tools\":[{\"name\":\"planted-value\"}]}}\n\n",
    );
    Mock::given(header_exists("accept"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(stream, "text/event-stream; charset=utf-8"),
        )
        .mount(&server)
        .await;
    let secret = Secret::new()
        .with("key", "planted-value".to_string())
        .unwrap();
    let http = Client::new();
    let url = server.uri();
    let mut w = wire(&http, "stream", &url);
    w.secret = Some(&secret);
    let tools = w.list().await.unwrap();
    assert_eq!(tools[0]["name"], "[REDACTED]");
}

#[tokio::test]
async fn a_stream_that_ends_without_an_answer_says_so() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("data: {}\n\n", "text/event-stream"))
        .mount(&server)
        .await;
    let http = Client::new();
    let url = server.uri();
    let e = wire(&http, "ends", &url).list().await.unwrap_err();
    assert!(e.to_string().contains("before it answered"), "{e}");
}

#[tokio::test]
async fn a_sign_in_that_is_missing_or_too_small_is_told_apart() {
    let server = MockServer::start().await;
    Mock::given(asks("tools/list"))
        .respond_with(ResponseTemplate::new(401).insert_header(
            "WWW-Authenticate",
            "Bearer resource_metadata=\"https://a.example/x\", scope=\"a b\"",
        ))
        .mount(&server)
        .await;
    Mock::given(asks("tools/call"))
        .respond_with(ResponseTemplate::new(403).insert_header(
            "WWW-Authenticate",
            "Bearer error=\"insufficient_scope\", scope=\"files:write\"",
        ))
        .mount(&server)
        .await;
    let http = Client::new();
    let url = server.uri();
    let w = wire(&http, "wants", &url);
    match w.list().await.unwrap_err() {
        Fault::SignIn { challenge } => {
            assert_eq!(challenge_part(&challenge, "scope").as_deref(), Some("a b"));
        }
        e => panic!("{e}"),
    }
    known().insert(
        w.key(),
        Arc::new(Known {
            era: Era::Now,
            headers: HashMap::new(),
            names: Vec::new(),
        }),
    );
    match w.call("t", &json!({})).await.unwrap_err() {
        Fault::Scope { needs } => assert_eq!(needs, "files:write"),
        e => panic!("{e}"),
    }
}

#[test]
fn events_end_at_an_empty_line_however_lines_end() {
    for nl in ["\n", "\r\n", "\r"] {
        let text = format!("data: a{nl}{nl}data: b{nl}{nl}x");
        let (first, rest) = next_event(text.as_bytes()).unwrap();
        assert_eq!(event_data(std::str::from_utf8(first).unwrap()), "a");
        let (second, rest) = next_event(rest).unwrap();
        assert_eq!(event_data(std::str::from_utf8(second).unwrap()), "b");
        assert_eq!(rest, b"x");
        assert!(next_event(rest).is_none());
    }
    // Cut in the middle of a line's end: wait for the rest.
    assert!(next_event(b"data: a\r\n\r").is_none());
}

#[test]
fn a_challenge_is_read_by_whole_names() {
    let c = "Bearer realm=\"x scope=no\", error_scope=\"no\", scope=\"files:read\", error=invalid_token";
    assert_eq!(challenge_part(c, "error").as_deref(), Some("invalid_token"));
    assert_eq!(challenge_part(c, "realm").as_deref(), Some("x scope=no"));
    assert_eq!(challenge_part(c, "scope").as_deref(), Some("files:read"));
    assert_eq!(challenge_part(c, "nothing"), None);
}

/// The examples of the specification.
#[test]
fn header_values_are_written_as_the_standard_says() {
    for (value, written) in [
        ("us-west1", "us-west1"),
        ("Hello, 世界", "=?base64?SGVsbG8sIOS4lueVjA==?="),
        (" padded ", "=?base64?IHBhZGRlZCA=?="),
        ("line1\nline2", "=?base64?bGluZTEKbGluZTI=?="),
        ("=?base64?literal?=", "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?="),
    ] {
        assert_eq!(encoded(value), written);
    }
}
