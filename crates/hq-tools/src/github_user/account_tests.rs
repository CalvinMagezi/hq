use super::*;
use hq_lockbox::FileKey;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn boxed(dir: &tempfile::TempDir) -> Arc<Lockbox> {
    Arc::new(Lockbox::new(
        dir.path().join("lockbox"),
        Arc::new(FileKey(dir.path().join("key"))),
    ))
}

fn tokens(answer: serde_json::Value) -> Tokens {
    parse_tokens(&answer.to_string()).unwrap()
}

/// A connection whose pass lasts `lasts` seconds, renewed at `server`.
fn connect(lockbox: &Lockbox, server: &MockServer, lasts: i64) {
    let token_url = Url::parse(&format!("{}/token", server.uri())).unwrap();
    let pass = tokens(serde_json::json!({
        "access_token": "first-pass",
        "refresh_token": "first-renewal",
        "expires_in": lasts,
    }));
    keep(
        lockbox,
        &SignedIn {
            login: "test-owner",
            client_id: "Iv-test",
            client_secret: "test-client-secret",
            app_key: "line one\nline two\n",
            tokens: &pass,
            api_base: &server.uri(),
            web_base: &server.uri(),
            token_url: &token_url,
        },
    )
    .unwrap();
}

#[tokio::test]
async fn a_sign_in_is_kept_as_one_item_and_forgotten_as_one() {
    let dir = tempfile::tempdir().unwrap();
    let lockbox = boxed(&dir);
    let server = MockServer::start().await;
    assert!(item(&lockbox).is_none());
    connect(&lockbox, &server, 3_600);
    let meta = item(&lockbox).unwrap();
    assert_eq!(login(&meta), "test-owner");
    assert_eq!(app_key(&lockbox).unwrap(), "line one\nline two\n");
    assert_eq!(*client_secret(&lockbox).unwrap(), "test-client-secret");
    let pass = own_pass(&lockbox, "read").await.unwrap().unwrap();
    assert_eq!(*pass, "first-pass");
    // Signing in again goes over it.
    connect(&lockbox, &server, 3_600);
    assert!(forget(&lockbox).unwrap());
    assert!(!forget(&lockbox).unwrap());
    assert!(own_pass(&lockbox, "read").await.unwrap().is_none());
}

#[tokio::test]
async fn an_ending_pass_is_renewed_once() {
    let dir = tempfile::tempdir().unwrap();
    let lockbox = boxed(&dir);
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("refresh_token=first-renewal"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "second-pass",
            "refresh_token": "second-renewal",
            "expires_in": 28_800,
        })))
        .expect(1)
        .mount(&server)
        .await;
    connect(&lockbox, &server, 60);
    for _ in 0..2 {
        let pass = own_pass(&lockbox, "read").await.unwrap().unwrap();
        assert_eq!(*pass, "second-pass");
    }
}

#[tokio::test]
async fn a_refused_renewal_says_to_sign_in_again_and_tells_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let lockbox = boxed(&dir);
    let server = MockServer::start().await;
    Mock::given(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "error": "bad_refresh_token",
            "error_description": "planted-detail",
        })))
        .mount(&server)
        .await;
    connect(&lockbox, &server, 60);
    let said = own_pass(&lockbox, "read").await.unwrap_err().to_string();
    assert!(said.contains("bad_refresh_token"), "{said}");
    assert!(said.contains("Sign in again"), "{said}");
    assert!(!said.contains("planted-detail"), "{said}");
    assert!(!said.contains("first-renewal"), "{said}");
}

#[test]
fn another_item_of_the_same_name_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let lockbox = boxed(&dir);
    let theirs = NewItem {
        name: ITEM.into(),
        label: "A token of my own".into(),
        kind: Kind::ApiKey,
        origins: vec!["api.github.com".into()],
        send_as: SendAs::Bearer,
        on: true,
    };
    let secret = Secret::new()
        .with(field::KEY, "made-up".to_string())
        .unwrap();
    lockbox.put(&theirs, &secret, false).unwrap();
    assert!(item(&lockbox).is_none());
    assert!(!forget(&lockbox).unwrap());
    let pass = tokens(serde_json::json!({"access_token": "x"}));
    let url = Url::parse("https://github.com/login/oauth/access_token").unwrap();
    let made = SignedIn {
        login: "test-owner",
        client_id: "Iv-test",
        client_secret: "s",
        app_key: "k",
        tokens: &pass,
        api_base: "https://api.github.com/",
        web_base: "https://github.com",
        token_url: &url,
    };
    assert!(keep(&lockbox, &made).is_err());
    assert_eq!(lockbox.meta(ITEM).unwrap().label, "A token of my own");
}
