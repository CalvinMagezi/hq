use super::*;
use hq_lockbox::FileKey;
use std::sync::atomic::{AtomicUsize, Ordering};
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn rig() -> (tempfile::TempDir, Arc<Lockbox>) {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = Lockbox::new(
        tmp.path().join("lockbox"),
        Arc::new(FileKey(tmp.path().join("key"))),
    );
    (tmp, Arc::new(lockbox))
}

fn tool(server: &MockServer, name: &str) -> Tool {
    Tool {
        name: name.into(),
        label: "Notes".into(),
        url: Url::parse(&format!("{}/mcp", server.uri())).unwrap(),
        client: None,
        on_its_own: true,
    }
}

fn metadata(at: &str) -> Value {
    json!({
        "issuer": at,
        "authorization_endpoint": format!("{at}/authorize"),
        "token_endpoint": format!("{at}/token"),
        "registration_endpoint": format!("{at}/register"),
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true,
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": ["notes", "offline_access"],
    })
}

async fn json_at(server: &MockServer, at: &str, v: Value) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(ResponseTemplate::new(200).set_body_json(v))
        .mount(server)
        .await;
}

/// A tool that runs its own sign-in. `change` edits what it says about it.
async fn service(change: impl FnOnce(&mut Value, &mut Value)) -> MockServer {
    let server = MockServer::start().await;
    let at = server.uri();
    let mut about = json!({"resource": format!("{at}/mcp"), "authorization_servers": [at]});
    let mut meta = metadata(&at);
    change(&mut about, &mut meta);
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(
            ResponseTemplate::new(401).insert_header("WWW-Authenticate", "Bearer scope=\"notes\""),
        )
        .with_priority(9)
        .mount(&server)
        .await;
    json_at(&server, "/.well-known/oauth-protected-resource/mcp", about).await;
    json_at(&server, "/.well-known/oauth-authorization-server", meta).await;
    Mock::given(path("/register"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"client_id": "made-up"})))
        .mount(&server)
        .await;
    server
}

const BASE: &str = "http://127.0.0.1:1";

async fn begun(flows: &Flows, lockbox: &Lockbox, tool: Tool) -> Url {
    match flows.begin(lockbox, tool, BASE).await.unwrap() {
        Begun::SignIn(url) => Url::parse(&url).unwrap(),
        Begun::Open(_) => panic!("it wants a sign-in"),
    }
}

fn query(url: &Url, k: &str) -> String {
    url.query_pairs()
        .find(|(n, _)| n == k)
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

fn back(url: &Url, server: &MockServer) -> Returned {
    Returned {
        state: query(url, "state"),
        code: "planted-code".into(),
        iss: Some(server.uri()),
    }
}

async fn tokens(server: &MockServer, grant: &str, v: Value) {
    Mock::given(path("/token"))
        .and(body_string_contains(format!("grant_type={grant}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(v))
        .mount(server)
        .await;
}

async fn refused(server: &MockServer) -> anyhow::Error {
    let (_tmp, lockbox) = rig();
    let done = Flows::default()
        .begin(&lockbox, tool(server, "notes"), BASE)
        .await;
    done.err().expect("it was taken")
}

#[tokio::test]
async fn a_tool_is_signed_in_to_once_and_used_and_renewed() {
    let server = service(|_, _| {}).await;
    let first = json!({"access_token": "planted-access-1", "refresh_token": "planted-refresh-1",
        "token_type": "Bearer", "expires_in": 3600, "scope": "notes"});
    tokens(&server, "authorization_code", first).await;
    let (_tmp, lockbox) = rig();
    let flows = Flows::default();
    let url = begun(&flows, &lockbox, tool(&server, "notes")).await;
    assert_eq!(query(&url, "client_id"), "made-up");
    assert_eq!(query(&url, "redirect_uri"), format!("{BASE}{RETURN_PATH}"));
    assert_eq!(query(&url, "resource"), format!("{}/mcp", server.uri()));
    assert_eq!(query(&url, "scope"), "notes offline_access");
    assert_eq!(query(&url, "code_challenge_method"), "S256");
    flows.finish(&lockbox, &back(&url, &server)).await.unwrap();
    assert!(flows.finish(&lockbox, &back(&url, &server)).await.is_err());

    let sent = server.received_requests().await.unwrap();
    let form = String::from_utf8(
        sent.iter()
            .find(|r| r.url.path() == "/token")
            .unwrap()
            .body
            .clone(),
    )
    .unwrap();
    for part in [
        "client_id=made-up",
        "code=planted-code",
        "code_verifier=",
        "resource=http",
    ] {
        assert!(form.contains(part), "{form}");
    }
    let registered: Value = serde_json::from_slice(
        &sent
            .iter()
            .find(|r| r.url.path() == "/register")
            .unwrap()
            .body,
    )
    .unwrap();
    assert_eq!(registered["application_type"], "native");

    let mcp = tool(&server, "notes").url;
    let open = || {
        lockbox
            .open("notes", &Who::Hq, Access::Change, "look")
            .unwrap()
    };
    assert!(is_tool_sign_in(&open()));
    let same = fresh(&lockbox, open(), &mcp, false).await.unwrap();
    assert_eq!(
        same.secret.header(&same.meta).unwrap().1.as_str(),
        "Bearer planted-access-1"
    );
    // Never sent anywhere but the tool, the sign-in service included.
    let other = Url::parse("https://other.example.com/mcp").unwrap();
    assert!(fresh(&lockbox, open(), &other, false).await.is_err());

    // Turned away at once by several askers, it is renewed once.
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    Mock::given(path("/token"))
        .and(body_string_contains("refresh_token=planted-refresh-1"))
        .respond_with(move |_: &Request| {
            seen.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(json!({"access_token": "planted-access-2",
                "refresh_token": "planted-refresh-2", "expires_in": "3600"}))
        })
        .mount(&server)
        .await;
    let (a, b, c) = tokio::join!(
        fresh(&lockbox, open(), &mcp, true),
        fresh(&lockbox, open(), &mcp, true),
        fresh(&lockbox, open(), &mcp, true),
    );
    for r in [a, b, c] {
        let r = r.unwrap();
        assert_eq!(r.secret.get(field::ACCESS_TOKEN), Some("planted-access-2"));
        assert_eq!(
            r.secret.get(field::REFRESH_TOKEN),
            Some("planted-refresh-2")
        );
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);

    // The service ends it: the owner is told where to go.
    Mock::given(path("/token"))
        .and(body_string_contains("refresh_token=planted-refresh-2"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
        .mount(&server)
        .await;
    let e = fresh(&lockbox, open(), &mcp, true)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("Settings, Lockbox"), "{e}");
}

#[tokio::test]
async fn an_answer_from_another_service_is_not_believed() {
    let server = service(|_, _| {}).await;
    let (_tmp, lockbox) = rig();
    let flows = Flows::default();
    for iss in [Some("https://evil.example.com".to_string()), None] {
        let url = begun(&flows, &lockbox, tool(&server, "notes")).await;
        let mut answer = back(&url, &server);
        answer.iss = iss;
        assert!(flows.finish(&lockbox, &answer).await.is_err());
    }
    let sent = server.received_requests().await.unwrap();
    assert!(
        sent.iter().all(|r| r.url.path() != "/token"),
        "the code was sent"
    );
    assert!(lockbox.list().is_empty());
}

#[tokio::test]
async fn a_service_that_does_not_add_up_is_refused() {
    let other = "https://other.example.com";
    let server = service(|about, _| about["resource"] = json!(other)).await;
    assert!(
        refused(&server)
            .await
            .to_string()
            .contains("another address")
    );
    let server = service(|_, meta| meta["issuer"] = json!(other)).await;
    assert!(refused(&server).await.to_string().contains("somebody else"));
    let server =
        service(|_, meta| meta["code_challenge_methods_supported"] = json!(["plain"])).await;
    assert!(refused(&server).await.to_string().contains("PKCE"));
    let server =
        service(|_, meta| meta["authorization_endpoint"] = json!("javascript:alert(1)")).await;
    assert!(
        refused(&server)
            .await
            .to_string()
            .contains("does not go to")
    );
}

#[tokio::test]
async fn a_tool_hq_cannot_introduce_itself_to_takes_the_owners_client() {
    let server = service(|_, meta| {
        meta["registration_endpoint"] = Value::Null;
        meta["token_endpoint_auth_methods_supported"] = json!(["client_secret_basic"]);
        meta["issuer"] = json!(format!("{}/", meta["issuer"].as_str().unwrap()));
        meta["authorization_response_iss_parameter_supported"] = json!(false);
    })
    .await;
    let e = refused(&server).await.to_string();
    assert!(e.contains(&format!("{BASE}{RETURN_PATH}")), "{e}");

    Mock::given(path("/token"))
        .and(header(
            "authorization",
            "Basic bWluZTpwbGFudGVkJTJCc2VjcmV0",
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"access_token": "planted-access"})),
        )
        .mount(&server)
        .await;
    let (_tmp, lockbox) = rig();
    let flows = Flows::default();
    let mut mine = tool(&server, "notes");
    mine.client = Some(("mine".into(), Zeroizing::new("planted+secret".into())));
    let url = begun(&flows, &lockbox, mine).await;
    let mut answer = back(&url, &server);
    answer.iss = None;
    flows.finish(&lockbox, &answer).await.unwrap();
    // Without an end and without a way to renew, it is used as it is until it is turned away.
    let mcp = tool(&server, "notes").url;
    let open = || {
        lockbox
            .open("notes", &Who::Hq, Access::Change, "look")
            .unwrap()
    };
    assert!(fresh(&lockbox, open(), &mcp, false).await.is_ok());
    assert!(fresh(&lockbox, open(), &mcp, true).await.is_err());
    // Signing in again uses the client that is there.
    let url = begun(&flows, &lockbox, tool(&server, "notes")).await;
    assert_eq!(query(&url, "client_id"), "mine");
}

#[tokio::test]
async fn a_name_in_use_is_not_taken() {
    let server = service(|_, _| {}).await;
    let (_tmp, lockbox) = rig();
    let item = NewItem {
        name: "notes".into(),
        label: String::new(),
        kind: Kind::ApiKey,
        origins: vec![server.uri()],
        send_as: SendAs::Bearer,
        on: true,
    };
    let secret = Secret::new()
        .with(field::KEY, "planted-key".to_string())
        .unwrap();
    lockbox.put(&item, &secret, false).unwrap();
    let e = Flows::default()
        .begin(&lockbox, tool(&server, "notes"), BASE)
        .await
        .err()
        .unwrap();
    assert!(e.to_string().contains("choose another name"), "{e}");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_tool_that_asks_for_nothing_needs_no_sign_in() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": []}})),
        )
        .mount(&server)
        .await;
    let (_tmp, lockbox) = rig();
    let done = Flows::default()
        .begin(&lockbox, tool(&server, "notes"), BASE)
        .await;
    assert!(matches!(done, Ok(Begun::Open(_))));
}

#[tokio::test]
async fn permission_a_tool_asked_for_later_is_asked_for_next_time() {
    let server = service(|_, _| {}).await;
    let (_tmp, lockbox) = rig();
    wants_more("more", "notes:write notes");
    let url = begun(&Flows::default(), &lockbox, tool(&server, "more")).await;
    assert_eq!(query(&url, "scope"), "notes offline_access notes:write");
}

#[test]
fn a_public_tool_cannot_point_hq_at_the_owners_network() {
    let public = Reach::of(&Url::parse("https://mcp.example.com/mcp").unwrap()).unwrap();
    assert!(public.check("https://login.example.org/x").is_ok());
    for bad in [
        "http://login.example.org/x",
        "https://127.0.0.1/x",
        "https://192.168.1.1/x",
        "https://localhost/x",
        "https://me:pw@login.example.org/x",
        "file:///etc/passwd",
        "nonsense",
    ] {
        assert!(public.check(bad).is_err(), "{bad}");
    }
    assert!(Reach::of(&Url::parse("http://mcp.example.com/mcp").unwrap()).is_err());
    let own = Reach::of(&Url::parse("http://192.168.1.5:80/mcp").unwrap()).unwrap();
    assert!(own.check("http://192.168.1.6/x").is_ok());
    for bad in [
        "http://login.example.org/x",
        "javascript:alert(1)",
        "file:///x",
    ] {
        assert!(own.check(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_tools_own_name_is_this_address_or_above_it() {
    let server = Url::parse("https://mcp.example.com/team/mcp").unwrap();
    for ok in [
        "https://mcp.example.com",
        "https://mcp.example.com/",
        "https://mcp.example.com/team",
        "https://mcp.example.com/team/mcp",
    ] {
        assert_eq!(resource_for(Some(ok), &server).unwrap(), ok);
    }
    for bad in [
        "https://example.com",
        "https://mcp.example.com/te",
        "https://mcp.example.com/other",
        "http://mcp.example.com",
    ] {
        assert!(resource_for(Some(bad), &server).is_err(), "{bad}");
    }
    assert_eq!(resource_for(None, &server).unwrap(), server.as_str());
}
