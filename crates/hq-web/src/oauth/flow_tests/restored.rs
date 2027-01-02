//! A database restored from a copy holds its connections until the owner turns them back on.

use super::*;
use crate::auth::WebCredential;

fn refresh_with(token: &str) -> Request<Body> {
    post_form(
        "/oauth/token",
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", token),
            ("client_id", CLIENT),
        ],
    )
}

fn resume(id: &str) -> Request<Body> {
    post_json(&format!("/api/oauth/grants/{id}/resume"), json!({}))
}

fn by_owner(mut req: Request<Body>) -> Request<Body> {
    req.extensions_mut().insert(WebCredential::Configured);
    req
}

#[tokio::test]
async fn a_held_connection_waits_for_the_owner_and_keeps_its_token() {
    let (app, state, _vault) = app_with_web_token(CONSENT, Some("owner-web-token"));
    let code = approved_code(&app, "read_only").await;
    let tokens = exchange(&app, &code).await.1;
    let access = tokens["access_token"].as_str().unwrap();
    let token = tokens["refresh_token"].as_str().unwrap();
    state.db.with_conn(hq_db::copy_hold::hold).unwrap();
    let id = state
        .db
        .with_conn(|c| hq_db::mcp_connector::list_grants(c, false, 0))
        .unwrap()[0]
        .id
        .clone();

    let (status, _, _) = send(&app, mcp(access, call("vault_read"))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // A server error, not `invalid_grant`: the client keeps its token and tries again.
    for _ in 0..2 {
        let (status, _, body) = send(&app, refresh_with(token)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(body["error"], "temporarily_unavailable");
    }
    let (status, _, _) = send(&app, resume(&id)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "nobody is signed in");

    let (status, _, body) = send(&app, by_owner(resume(&id))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = send(&app, refresh_with(token)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, _) = send(&app, by_owner(resume(&id))).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no longer held");
}
