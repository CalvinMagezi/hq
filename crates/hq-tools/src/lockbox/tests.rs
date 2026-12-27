use super::*;
use hq_lockbox::{FileKey, NewItem, Secret, field};
use std::sync::Arc;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const VALUE: &str = "planted-fake-key-0123456789";

fn rig(site: &str) -> (tempfile::TempDir, Lockbox) {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = Lockbox::new(
        tmp.path().join("lockbox"),
        Arc::new(FileKey(tmp.path().join("key"))),
    );
    lockbox
        .put(
            &NewItem {
                name: "acme".into(),
                label: "Acme".into(),
                kind: Kind::ApiKey,
                origins: vec![site.into()],
                send_as: SendAs::Bearer,
                on: true,
            },
            &Secret::new().with(field::KEY, VALUE.to_string()).unwrap(),
            false,
        )
        .unwrap();
    (tmp, lockbox)
}

fn call(args: Value) -> Call {
    Call::parse(&args).unwrap()
}

async fn sent(lockbox: &Lockbox, call: Call) -> Result<Value> {
    send(lockbox, call, &Door::Chat, &Value::Null).await
}

#[tokio::test]
async fn the_key_goes_out_and_never_comes_back() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/me"))
        .and(header("Authorization", format!("Bearer {VALUE}").as_str()))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"you_sent": VALUE, "name": "Sam"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let (_tmp, lockbox) = rig(&server.uri());
    let out = sent(
        &lockbox,
        call(json!({"item": "acme", "url": format!("{}/v1/me", server.uri())})),
    )
    .await
    .unwrap();
    assert_eq!(out["body"]["name"], "Sam");
    assert_eq!(out["body"]["you_sent"], "[REDACTED]");
    assert!(!out.to_string().contains(VALUE));
    let last = &lockbox.uses(1)[0];
    assert_eq!((last.item.as_str(), last.ok), ("acme", true));
    assert!(last.what.starts_with("GET "));
}

/// A key must not follow a redirect to another address, nor go to a site the owner did not name.
#[tokio::test]
async fn a_redirect_or_another_site_never_gets_the_key() {
    let elsewhere = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&elsewhere)
        .await;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", elsewhere.uri()))
        .mount(&server)
        .await;
    let (_tmp, lockbox) = rig(&server.uri());
    let err = sent(
        &lockbox,
        call(json!({"item": "acme", "url": format!("{}/x", server.uri())})),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("redirect"), "{err}");
    let err = sent(
        &lockbox,
        call(json!({"item": "acme", "url": format!("{}/x", elsewhere.uri())})),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("may not be sent"), "{err}");
}

#[tokio::test]
async fn an_error_that_names_the_key_is_cleaned_too() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(401).set_body_string(format!("bad token Bearer {VALUE}")),
        )
        .mount(&server)
        .await;
    let (_tmp, lockbox) = rig(&server.uri());
    let out = sent(&lockbox, call(json!({"item": "acme", "url": server.uri()})))
        .await
        .unwrap();
    assert_eq!(out["status"], 401);
    assert_eq!(out["body"], "bad token Bearer [REDACTED]");
}

#[test]
fn looking_is_free_and_changing_asks() {
    let asks = |args: Value| changes_something(&args);
    let post =
        |url: &str, body: Value| json!({"item": "a", "method": "POST", "url": url, "body": body});
    for free in [
        json!({"item": "a", "url": "https://api.example.com/x"}),
        json!({"item": "a", "method": "head", "url": "https://api.example.com/x"}),
        post(
            "https://api.example.com/v1/search",
            json!({"query": "rent"}),
        ),
        post(
            "https://api.example.com/v1/databases/1/query",
            json!({"filter": {}}),
        ),
        post(
            "https://api.example.com/graphql",
            json!({"query": "{ viewer { id } }"}),
        ),
        post(
            "https://api.example.com/graphql",
            json!("{\"query\":\"query A { a }\"}"),
        ),
        json!({"item": "a", "url": "https://api.example.com/v1/senders?sort=sent&action=list"}),
        json!({"item": "a", "url": "https://api.example.com/v1/messages?q=delete"}),
    ] {
        assert!(!asks(free.clone()), "{free}");
    }
    for change in [
        // Gateways that act on a GET.
        json!({"item": "a", "url": "https://sms.example.com/sendsms.php?to=1&msg=hi"}),
        json!({"item": "a", "url": "https://api.example.com/bot/sendMessage?chat_id=1&text=hi"}),
        json!({"item": "a", "url": "https://api.example.com/v1/%73end?to=1"}),
        json!({"item": "a", "url": "https://api.example.com/api?action=delete&id=1"}),
        json!({"item": "a", "url": "https://api.example.com/api?cmd=sendsms&to=1"}),
        post("https://api.example.com/v1/pages", json!({"title": "x"})),
        post(
            "https://api.example.com/v1/database/query",
            json!({"query": "drop table x"}),
        ),
        post(
            "https://api.example.com/graphql",
            json!({"query": "mutation { a }"}),
        ),
        post("https://api.example.com/graphql", json!("mutation { a }")),
        post(
            "https://api.example.com/graphql",
            json!([{"query": "mutation { a }"}]),
        ),
        json!({"item": "a", "method": "POST", "url": "https://api.example.com/search"}),
        json!({"item": "a", "method": "PATCH", "url": "https://api.example.com/search"}),
        json!({"item": "a", "method": "DELETE", "url": "https://api.example.com/x"}),
        json!({"item": "a"}),
        json!("nonsense"),
    ] {
        assert!(asks(change.clone()), "{change}");
    }
}

/// A read must not be turned into something else by a header, nor name its own key.
#[test]
fn headers_that_change_the_request_are_refused() {
    let with = |name: &str| {
        Call::parse(&json!({
            "item": "a", "url": "https://api.example.com", "headers": {name: "x"}
        }))
        .is_ok()
    };
    for ok in [
        "Notion-Version",
        "Accept",
        "Content-Type",
        "Idempotency-Key",
    ] {
        assert!(with(ok), "{ok}");
    }
    for bad in [
        "Authorization",
        "X-Api-Key",
        "Cookie",
        "Host",
        "X-HTTP-Method-Override",
        "X-HTTP-Method",
        "X-Forwarded-Host",
        "Proxy-Authorization",
        "X-Original-URL",
        "Transfer-Encoding",
        "a b",
        "",
    ] {
        assert!(!with(bad), "{bad}");
    }
}

#[tokio::test]
async fn a_change_without_the_owners_yes_does_not_run() {
    let err = LockboxCallTool { door: Door::Chat }
        .execute(json!({
            "item": "acme", "method": "DELETE", "url": "https://api.example.com/x",
            "_hq_owner_approved": "guess"
        }))
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), owner_attestation::REFUSED);
}

#[test]
fn the_card_says_what_and_where() {
    let text = describe(&json!({
        "item": "acme", "method": "POST", "url": "https://api.example.com/v1/pages",
        "body": {"title": "Rent"}
    }))
    .unwrap();
    assert!(
        text.contains("POST https://api.example.com/v1/pages"),
        "{text}"
    );
    assert!(text.contains("Rent"));
}
