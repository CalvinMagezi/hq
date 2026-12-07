//! The whole sign-in against a stand-in for GitHub: personal and organization seats, and each way
//! it can end without one.

use super::*;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn github() -> (MockServer, Endpoints) {
    let server = MockServer::start().await;
    let ep = Endpoints::custom(&server.uri(), &server.uri());
    Mock::given(method("POST"))
        .and(path("/login/device/code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "device_code": "dc-secret", "user_code": "ABCD-1234",
            "verification_uri": format!("{}/login/device", server.uri()),
            "expires_in": 900, "interval": 0
        })))
        .mount(&server)
        .await;
    (server, ep)
}

async fn token_after_one_wait(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"error": "authorization_pending"})),
        )
        .up_to_n_times(1)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"access_token": "gho_realtoken"})),
        )
        .mount(server)
        .await;
}

async fn run(ep: &Endpoints) -> (Result<Linked, Failure>, Vec<Event>) {
    let mut seen = Vec::new();
    let out = sign_in(ep, Duration::ZERO, |e| seen.push(e)).await;
    (out, seen)
}

#[tokio::test]
async fn a_personal_seat_signs_in_and_says_whose() {
    let (server, ep) = github().await;
    token_after_one_wait(&server).await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/v2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"token": "tid=x;exp=1", "expires_at": 4_000_000_000u64, "refresh_in": 1500}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"login": "octo", "copilot_plan": "individual_pro", "organization_login_list": []}),
        ))
        .mount(&server)
        .await;

    let (out, seen) = run(&ep).await;
    let linked = out.unwrap();
    assert_eq!(linked.token, "gho_realtoken");
    assert_eq!(linked.seat.plan, Plan::Personal);
    assert_eq!(linked.seat.login.as_deref(), Some("octo"));
    assert_eq!(linked.seat.api_base, None);
    assert!(matches!(&seen[0], Event::Code { user_code, .. } if user_code == "ABCD-1234"));
    assert_eq!(seen[1], Event::Checking);
    assert!(
        !format!("{linked:?}").contains("gho_realtoken"),
        "the token stays out of debug output"
    );
}

#[tokio::test]
async fn an_organization_seat_keeps_its_own_api_address_and_names_the_organization() {
    let (server, ep) = github().await;
    token_after_one_wait(&server).await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/v2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "token": "tid=x;exp=1;sku=business", "refresh_in": 1500,
            "endpoints": {"api": "https://api.business.githubcopilot.com"}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"login": "octo", "copilot_plan": "business", "organization_login_list": ["acme"]}),
        ))
        .mount(&server)
        .await;

    let linked = run(&ep).await.0.unwrap();
    assert!(linked.seat.plan.is_org());
    assert_eq!(linked.seat.orgs, ["acme"]);
    assert_eq!(
        linked.seat.api_base.as_deref(),
        Some("https://api.business.githubcopilot.com")
    );
    assert_eq!(
        linked.seat.line(),
        "Signed in as octo with the Copilot seat from acme."
    );
}

#[tokio::test]
async fn an_organization_that_blocks_copilot_is_named_with_a_next_step() {
    let (server, ep) = github().await;
    token_after_one_wait(&server).await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/v2/token"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({"message": "forbidden"})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/user"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"login": "octo", "organization_login_list": ["acme"]})),
        )
        .mount(&server)
        .await;

    let f = run(&ep).await.0.unwrap_err();
    assert_eq!(f.reason, Reason::OrgBlocked);
    assert_eq!(f.detail.as_deref(), Some("acme"));
    assert!(f.message().starts_with("acme "));
    assert!(f.next().contains("admin"));
}

#[tokio::test]
async fn single_sign_on_gives_the_link_to_approve() {
    let (server, ep) = github().await;
    token_after_one_wait(&server).await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/v2/token"))
        .respond_with(ResponseTemplate::new(403).insert_header(
            "x-github-sso",
            "required; url=https://github.com/orgs/acme/sso?authorization_request=1",
        ))
        .mount(&server)
        .await;
    let f = run(&ep).await.0.unwrap_err();
    assert_eq!(f.reason, Reason::SsoRequired);
    assert!(f.next().contains("https://github.com/orgs/acme/sso"));
}

#[tokio::test]
async fn an_account_with_no_seat_is_named() {
    let (server, ep) = github().await;
    token_after_one_wait(&server).await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/v2/token"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"login": "octo"})))
        .mount(&server)
        .await;
    let f = run(&ep).await.0.unwrap_err();
    assert_eq!(f.reason, Reason::NoSeat);
    assert!(f.message().contains("octo"));
}

#[tokio::test]
async fn pressing_cancel_on_github_ends_it_plainly() {
    let (server, ep) = github().await;
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"error": "access_denied"})))
        .mount(&server)
        .await;
    let (out, seen) = run(&ep).await;
    assert_eq!(out.unwrap_err().reason, Reason::Denied);
    assert_eq!(
        seen.len(),
        1,
        "the code was shown, the seat was never checked"
    );
}

#[tokio::test]
async fn a_github_that_is_down_says_unreachable() {
    let ep = Endpoints::custom("http://127.0.0.1:1", "http://127.0.0.1:1");
    assert_eq!(run(&ep).await.0.unwrap_err().reason, Reason::Unreachable);
}
