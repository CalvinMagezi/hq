//! The owner changing what a live connection may do: the same tokens, judged by the new scope.

use super::*;
use crate::auth::WebCredential;

const WRITE: &str = "vault_write_note";

fn signed_in_app() -> (axum::Router, Arc<WsState>, tempfile::TempDir) {
    app_with_web_token(CONSENT, Some("owner-web-token"))
}

fn grant_id(db: &hq_db::Database) -> String {
    db.with_conn(|c| hq_db::mcp_connector::list_grants(c, false, 0))
        .unwrap()[0]
        .id
        .clone()
}

fn change(id: &str, was: &str, scope: &str) -> Request<Body> {
    post_json(
        &format!("/api/oauth/grants/{id}/scope"),
        json!({"was": was, "scope": scope}),
    )
}

/// As the web sign-in layer leaves a request it has let through.
fn by_owner(mut req: Request<Body>) -> Request<Body> {
    req.extensions_mut().insert(WebCredential::Configured);
    req
}

async fn may_call(app: &axum::Router, token: &str, tool: &str) -> bool {
    let (_, _, reply) = send(app, mcp(token, call(tool))).await;
    reply.get("error").is_none()
}

#[tokio::test]
async fn the_owner_raises_and_lowers_a_live_connection_without_it_connecting_again() {
    let (app, state, _vault) = signed_in_app();
    let code = approved_code(&app, "read_only").await;
    let token = exchange(&app, &code).await.1["access_token"]
        .as_str()
        .unwrap()
        .to_string();
    let id = grant_id(&state.db);
    assert!(!may_call(&app, &token, WRITE).await);

    let (status, _, body) = send(&app, by_owner(change(&id, "read_only", "notes"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(may_call(&app, &token, WRITE).await, "the same token");

    let (status, _, _) = send(&app, by_owner(change(&id, "notes", "read_only"))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!may_call(&app, &token, WRITE).await);
}

#[tokio::test]
async fn only_the_owner_signed_in_can_change_access_and_only_from_what_they_saw() {
    let (app, state, _vault) = signed_in_app();
    let code = approved_code(&app, "read_only").await;
    let token = exchange(&app, &code).await.1["access_token"]
        .as_str()
        .unwrap()
        .to_string();
    let id = grant_id(&state.db);

    // Not signed in, with an API key, and as the connection itself.
    let (status, _, _) = send(&app, change(&id, "read_only", "full")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let mut keyed = by_owner(change(&id, "read_only", "full"));
    keyed
        .headers_mut()
        .insert("x-api-key", "a-key".parse().unwrap());
    let (status, _, _) = send(&app, keyed).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let mut own = change(&id, "read_only", "full");
    own.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    let (status, _, _) = send(&app, own).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A screen that is out of date changes nothing.
    let (status, _, _) = send(&app, by_owner(change(&id, "notes", "full"))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _, _) = send(&app, by_owner(change(&id, "read_only", "root"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!may_call(&app, &token, WRITE).await);

    // A connection that has ended stays ended.
    state
        .db
        .with_conn(|c| hq_db::mcp_connector::revoke_grant(c, &id, "test", crate::oauth::now()))
        .unwrap();
    let (status, _, _) = send(&app, by_owner(change(&id, "read_only", "full"))).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn an_hq_with_no_web_sign_in_cannot_change_access() {
    let (app, state, _vault) = app_and_db();
    let code = approved_code(&app, "read_only").await;
    exchange(&app, &code).await;
    let id = grant_id(&state.db);
    let (status, _, _) = send(&app, by_owner(change(&id, "read_only", "full"))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn narrowing_takes_back_a_card_for_a_tool_it_can_no_longer_call() {
    let (app, state, _vault) = signed_in_app();
    let token = full_access(&app).await;
    let id = grant_id(&state.db);
    let held = call_with("vault_delete", json!({ "path": "skills/a/SKILL.md" }));
    send(&app, mcp(&token, held)).await;
    let ask = newest_request(&state.db);

    let (status, _, _) = send(&app, by_owner(change(&id, "full", "notes"))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !hq_db::value_items::approve_by_id(&state.db, &ask.id).unwrap(),
        "nothing is left to approve"
    );
}

#[tokio::test]
async fn the_next_approval_is_told_what_this_app_had_before() {
    let (app, _, _vault) = app_and_db();
    let (id, cookie) = authorized(&app).await;
    let shown = with_cookie(get(&format!("/api/oauth/requests/{id}")), &cookie);
    let (_, _, shown) = send(&app, shown).await;
    assert_eq!(shown["previous_scope"], Value::Null, "{shown}");

    let code = approved_code(&app, "notes").await;
    exchange(&app, &code).await;
    let (id, cookie) = authorized(&app).await;
    let shown = with_cookie(get(&format!("/api/oauth/requests/{id}")), &cookie);
    let (_, _, shown) = send(&app, shown).await;
    assert_eq!(shown["previous_scope"], "notes", "{shown}");
    assert_eq!(
        shown["default_scope"], "read_only",
        "a hint, not the choice"
    );
}
