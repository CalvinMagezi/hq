use std::sync::Arc;

use hq_lockbox::{FileKey, Lockbox};
use serde_json::{Value, json};
use tempfile::TempDir;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::github::app::{NextApp, Store};
use crate::github_user::account;

/// A throwaway key made for these tests; it signs in nowhere.
const TEST_KEY: &str = include_str!("testdata/test_app_key.pem");
const BASE: &str = "http://127.0.0.1:5678";
const OWNER: &str = "test-owner";

struct Fixture {
    dir: TempDir,
    lockbox: Arc<Lockbox>,
    server: MockServer,
    app: AppClient,
    sign_ins: SignIns,
}

fn record() -> AppRecord {
    AppRecord {
        app_id: 5,
        client_id: "Iv-test-client".into(),
        slug: "hq-abc".into(),
        owner_login: OWNER.into(),
        owner_id: 42,
        owner_name: None,
        installation_id: None,
        repository_selection: None,
        needs_reconnect: false,
        first_task_confirmed: false,
    }
}

/// An HQ whose App GitHub has made and nobody has signed in to.
async fn made_app() -> Fixture {
    let dir = TempDir::new().unwrap();
    let lockbox = Arc::new(Lockbox::new(
        dir.path().join("lockbox"),
        Arc::new(FileKey(dir.path().join("key"))),
    ));
    let server = MockServer::start().await;
    let store = Store::at(dir.path().join("github")).with_lockbox(lockbox.clone());
    store
        .save_next(&NextApp {
            record: record(),
            client_secret: "test-client-secret".into(),
            pem: TEST_KEY.into(),
        })
        .unwrap();
    let app = AppClient::new(store, &format!("{}/", server.uri()))
        .unwrap()
        .with_web_base(&server.uri());
    Fixture {
        dir,
        lockbox,
        server,
        app,
        sign_ins: SignIns::default(),
    }
}

async fn installations(server: &MockServer, list: Value) {
    Mock::given(method("GET"))
        .and(path("/app/installations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list))
        .mount(server)
        .await;
}

fn installed() -> Value {
    json!([{"id": 77, "account": {"login": OWNER}, "repository_selection": "all"}])
}

/// GitHub's side of one sign-in by `login`.
async fn signs_in(server: &MockServer, login: &str) {
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .and(body_string_contains("code=goodcode"))
        .and(body_string_contains("code_verifier="))
        .and(body_string_contains("client_secret=test-client-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "planted-pass",
            "refresh_token": "planted-renewal",
            "expires_in": 28_800,
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"login": login})))
        .mount(server)
        .await;
}

fn state_of(step: &NextStep) -> String {
    let NextStep::Authorize(url) = step else {
        panic!("not a sign-in: {step:?}");
    };
    let url = Url::parse(url).unwrap();
    assert!(url.query_pairs().any(|(k, _)| k == "code_challenge"));
    url.query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .unwrap()
}

#[tokio::test]
async fn an_app_not_yet_installed_is_installed_first() {
    let f = made_app().await;
    installations(&f.server, json!([])).await;
    let step = f.app.next_step(&f.sign_ins, BASE).await.unwrap();
    assert_eq!(step, NextStep::Install(record().install_url()));
}

#[tokio::test]
async fn an_app_deleted_on_github_is_made_again() {
    let f = made_app().await;
    Mock::given(path("/app/installations"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&f.server)
        .await;
    let step = f.app.next_step(&f.sign_ins, BASE).await.unwrap();
    assert_eq!(step, NextStep::Create);
    assert!(!f.app.waiting_for_sign_in());
}

#[tokio::test]
async fn signing_in_puts_the_connection_in_the_lockbox_and_drops_the_loose_files() {
    let f = made_app().await;
    installations(&f.server, installed()).await;
    signs_in(&f.server, OWNER).await;
    let state = state_of(&f.app.next_step(&f.sign_ins, BASE).await.unwrap());
    let done = f
        .app
        .sign_in(&f.sign_ins, BASE, &state, "goodcode")
        .await
        .unwrap();
    assert_eq!(done.login, OWNER);

    let meta = account::item(&f.lockbox).unwrap();
    assert_eq!(account::login(&meta), OWNER);
    let kept = f.app.store().load().unwrap();
    assert_eq!(kept.installation_id, Some(77));
    assert!(!f.app.waiting_for_sign_in());
    assert_eq!(account::app_key(&f.lockbox).unwrap(), TEST_KEY);
    let record = std::fs::read_to_string(f.dir.path().join("github/app.json")).unwrap();
    for secret in ["planted-pass", "planted-renewal", "test-client-secret"] {
        assert!(!record.contains(secret), "{record}");
    }

    // The state is spent, and a second sign-in is one press with the same App.
    let again = f.app.sign_in(&f.sign_ins, BASE, &state, "goodcode").await;
    assert!(again.is_err());
    let step = f.app.next_step(&f.sign_ins, BASE).await.unwrap();
    assert!(matches!(step, NextStep::Authorize(_)), "{step:?}");
}

#[tokio::test]
async fn another_account_does_not_become_the_connection() {
    let f = made_app().await;
    installations(&f.server, installed()).await;
    signs_in(&f.server, "somebody-else").await;
    let state = state_of(&f.app.next_step(&f.sign_ins, BASE).await.unwrap());
    let refused = f
        .app
        .sign_in(&f.sign_ins, BASE, &state, "goodcode")
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("somebody-else"), "{refused}");
    assert!(account::item(&f.lockbox).is_none());
}

#[tokio::test]
async fn a_made_up_state_never_reaches_github() {
    let f = made_app().await;
    let refused = f
        .app
        .sign_in(&f.sign_ins, BASE, "made-up", "goodcode")
        .await;
    assert!(refused.is_err());
    assert!(f.server.received_requests().await.unwrap().is_empty());
}
