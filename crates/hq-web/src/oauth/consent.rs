//! `/api/oauth/*`: what the PWA's consent page and Settings section call. Every route sits
//! behind the web token and the origin guard, and changes need `X-HQ-Client`.

use crate::WsState;
use crate::auth::WebCredential;
use crate::secrets_api::require_owner;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hq_db::mcp_connector::{self as store, GrantScope};
use hq_tools::lockbox::door::levels;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

const DEFAULT_ARM_MINUTES: i64 = 10;
const MAX_ARM_MINUTES: i64 = 60;
const MAX_LABEL_CHARS: usize = 60;
/// Calls Settings lists, newest first.
const RECENT_CALLS: i64 = 20;
/// The cookie tying a pending request to the browser that started it.
const BINDER_COOKIE: &str = "hq_oauth_request";
/// Matches the request's lifetime in the store.
const BINDER_MAX_AGE_SECS: i64 = store::REQUEST_TTL_SECS;
const GONE: &str = "this request has expired, was already answered, or was started in another \
                    browser; press Connect in the app again from this one";

/// `Set-Cookie` for a request's binder: unreadable by scripts, sent only to the request routes.
/// `Secure` is left off only for a plain-http loopback consent origin, where WebKit drops a
/// `Secure` cookie and the connection never leaves the device.
pub(crate) fn binder_cookie(binder: &str, secure: bool) -> String {
    let secure = if secure { " Secure;" } else { "" };
    format!(
        "{BINDER_COOKIE}={binder}; Path=/api/oauth/requests; HttpOnly;{secure} \
         SameSite=Strict; Max-Age={BINDER_MAX_AGE_SECS}"
    )
}

/// The binder this browser holds, if any.
fn binder(headers: &HeaderMap) -> String {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == BINDER_COOKIE)
        .map(|(_, value)| value.to_string())
        .unwrap_or_default()
}

fn refuse(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn db_error(e: anyhow::Error) -> Response {
    tracing::error!("oauth: consent API failed: {e}");
    refuse(StatusCode::INTERNAL_SERVER_ERROR, "database error")
}

fn connector_off() -> Response {
    refuse(StatusCode::NOT_FOUND, "the claude.ai connector is off")
}

/// The connector's state for Settings: origins, the arming window and live grants.
pub(crate) async fn status(State(state): State<Arc<WsState>>) -> Response {
    let Some(origins) = state.connector.as_ref() else {
        return Json(json!({ "enabled": false })).into_response();
    };
    let now = super::now();
    let read = state.db.with_conn(|c| {
        Ok((
            store::armed_until(c, now)?,
            store::list_grants(c, false, now)?,
            store::recent_calls(c, None, RECENT_CALLS)?,
            store::clients::list_clients(c)?,
        ))
    });
    match read {
        Ok((armed_until, grants, calls, clients)) => Json(json!({
            "enabled": true,
            "url": origins.resource(),
            "consent_origin": origins.consent,
            "default_scope": state.connector_default_scope().as_str(),
            "armed_until": armed_until,
            "grants": grants,
            "recent_calls": calls,
            "clients": clients,
        }))
        .into_response(),
        Err(e) => db_error(e),
    }
}

#[derive(Deserialize, Default)]
pub(crate) struct ArmBody {
    minutes: Option<i64>,
}

pub(crate) async fn arm(
    State(state): State<Arc<WsState>>,
    body: Option<Json<ArmBody>>,
) -> Response {
    if state.connector.is_none() {
        return connector_off();
    }
    let minutes = body
        .and_then(|Json(b)| b.minutes)
        .unwrap_or(DEFAULT_ARM_MINUTES)
        .clamp(1, MAX_ARM_MINUTES);
    let until = super::now() + minutes * 60;
    match state.db.with_conn(|c| store::arm(c, until)) {
        Ok(()) => Json(json!({ "armed_until": until })).into_response(),
        Err(e) => db_error(e),
    }
}

/// Closes the window and drops requests waiting in it.
pub(crate) async fn disarm(State(state): State<Arc<WsState>>) -> Response {
    match state.db.with_conn(store::close_window) {
        Ok(()) => Json(json!({ "armed_until": null })).into_response(),
        Err(e) => db_error(e),
    }
}

/// The kill switch: every grant revoked and the window closed.
pub(crate) async fn off(State(state): State<Arc<WsState>>) -> Response {
    let revoked = state
        .db
        .with_conn(|c| store::revoke_all(c, "owner turned the connector off", super::now()));
    match revoked {
        Ok(n) => Json(json!({ "revoked": n })).into_response(),
        Err(e) => db_error(e),
    }
}

pub(crate) async fn revoke_grant(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
) -> Response {
    let revoked = state
        .db
        .with_conn(|c| store::revoke_grant(c, &id, "revoked by the owner", super::now()));
    match revoked {
        Ok(true) => Json(json!({ "revoked": true })).into_response(),
        Ok(false) => refuse(StatusCode::NOT_FOUND, "no live grant with that id"),
        Err(e) => db_error(e),
    }
}

/// Turns back on a connection held since HQ was moved or restored (`hq_db::copy_hold`).
/// Owner-only, like giving more.
pub(crate) async fn resume_grant(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    credential: Option<axum::Extension<WebCredential>>,
) -> Response {
    if let Some(refused) = require_owner(&state, &headers, credential.as_ref().map(|e| &e.0)).await
    {
        return refused;
    }
    let resumed = state
        .db
        .with_conn(|c| hq_db::copy_hold::resume_grant(c, &id, super::now()));
    match resumed {
        Ok(true) => {
            tracing::warn!(grant = %id, "oauth: the owner turned a held connection back on");
            Json(json!({ "resumed": true })).into_response()
        }
        Ok(false) => refuse(StatusCode::NOT_FOUND, "no held grant with that id"),
        Err(e) => db_error(e),
    }
}

#[derive(Deserialize)]
pub(crate) struct ScopeBody {
    scope: String,
    /// The scope the owner's screen showed when they chose.
    was: String,
}

/// The owner changes what a connection may do, without it connecting again. Owner-only, unlike
/// taking it away: this can give more, so an API key or a HQ with no web sign-in cannot.
pub(crate) async fn set_grant_scope(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    credential: Option<axum::Extension<WebCredential>>,
    Json(body): Json<ScopeBody>,
) -> Response {
    if let Some(refused) = require_owner(&state, &headers, credential.as_ref().map(|e| &e.0)).await
    {
        return refused;
    }
    if state.connector.is_none() {
        return connector_off();
    }
    let (Some(to), Some(was)) = (GrantScope::parse(&body.scope), GrantScope::parse(&body.was))
    else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "scope must be full, agent, notes, tasks or read_only",
        );
    };
    let db = state.db.clone();
    let done = tokio::task::spawn_blocking(move || change_scope(&db, &id, was, to)).await;
    match done {
        Ok(Ok(true)) => Json(json!({ "scope": to.as_str() })).into_response(),
        Ok(Ok(false)) => refuse(
            StatusCode::CONFLICT,
            "this connection has ended or already changed; reload and choose again",
        ),
        Ok(Err(e)) => db_error(e),
        Err(e) => db_error(e.into()),
    }
}

/// Why a card went when the connection's access no longer reaches its tool.
const ACCESS_CHANGED: &str = "you changed what this connection may do";

/// Applies the change and tidies what it leaves behind. False when the grant is not live with
/// scope `was`. The Lockbox levels come down first: a failure then leaves the connection with
/// less, never with a tool its new scope should not have.
fn change_scope(
    db: &hq_db::Database,
    id: &str,
    was: GrantScope,
    to: GrantScope,
) -> anyhow::Result<bool> {
    let now = super::now();
    let live = db
        .with_conn(|c| store::list_grants(c, false, now))?
        .into_iter()
        .any(|g| g.id == id && g.grant_scope == was.as_str());
    if !live {
        return Ok(false);
    }
    let actor = hq_db::actors::grant(id);
    if let Ok(lockbox) = hq_lockbox::installed() {
        let who = hq_tools::lockbox::door::caller(db, Some(&actor))?;
        levels::lower_to(&lockbox, &who, to)?;
    }
    if !db.with_conn(|c| store::set_grant_scope(c, id, was, to))? {
        return Ok(false);
    }
    tracing::warn!(grant = %id, from = was.as_str(), to = to.as_str(), "oauth: the owner changed what a connection may do");
    // A card for a tool it can no longer call would ask the owner for a yes that runs nothing.
    let allowed = crate::mcp_http::grant_allowlist(to);
    let reach = hq_mcp::reach::Reach::of(db, &actor, allowed).with_own_requests();
    let prefix = hq_db::connector_requests::key_prefix(id);
    for card in hq_db::card_withdraw::open(db, &[prefix])? {
        if !reach.has(allowed, &card.tool) {
            hq_db::card_withdraw::withdraw_key(db, &card.dedup_key, ACCESS_CHANGED)?;
        }
    }
    Ok(true)
}

/// A pending request as the consent page shows it.
pub(crate) async fn request(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if state.connector.is_none() {
        return connector_off();
    }
    let now = super::now();
    let binder = binder(&headers);
    let found = state.db.with_conn(|c| {
        let req = store::get_request(c, &id, &binder, now)?;
        let before = match &req {
            Some(req) => store::last_scope_of_client(c, &req.client_id)?,
            None => None,
        };
        Ok((req, store::armed_until(c, now)?, before))
    });
    match found {
        Ok((Some(req), armed_until, before)) => Json(json!({
            "client_name": req.client_name,
            "client_id": req.client_id,
            "redirect_host": host_of(&req.redirect_uri),
            "resource": req.resource,
            "created_at": req.created_at,
            "expires_at": req.expires_at,
            "armed_until": armed_until.filter(|a| *a == req.armed_until),
            "default_scope": state.connector_default_scope().as_str(),
            "previous_scope": before.map(GrantScope::as_str),
        }))
        .into_response(),
        Ok((None, _, _)) => refuse(StatusCode::NOT_FOUND, GONE),
        Err(e) => db_error(e),
    }
}

/// The redirect's host, with its port when it has one, so a loopback callback shows which
/// local port will receive the code.
fn host_of(uri: &str) -> String {
    let Ok(url) = reqwest::Url::parse(uri) else {
        return String::new();
    };
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

#[derive(Deserialize)]
pub(crate) struct ApproveBody {
    scope: String,
    label: Option<String>,
}

/// The owner's approval. One approval per arming: the window closes once it is used.
pub(crate) async fn approve(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<ApproveBody>,
) -> Response {
    if state.connector.is_none() {
        return connector_off();
    }
    let Some(scope) = GrantScope::parse(&body.scope) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "scope must be full, agent, notes, tasks or read_only",
        );
    };
    let now = super::now();
    let binder = binder(&headers);
    let label = match clean_label(body.label.as_deref()) {
        Some(l) => l,
        None => state
            .db
            .with_conn(|c| store::get_request(c, &id, &binder, now))
            .ok()
            .flatten()
            .map_or_else(|| "Claude".to_string(), |r| r.client_name),
    };
    let decided = state
        .db
        .with_conn(|c| store::approve_request(c, &id, &binder, scope, &label, now));
    match decided {
        Ok(store::Approval::Issued { request, code }) => {
            let redirect = callback(&state, &request, &[("code", &code)]);
            Json(json!({ "redirect": redirect })).into_response()
        }
        Ok(store::Approval::NotArmed) => refuse(
            StatusCode::CONFLICT,
            "HQ is no longer accepting connections; allow one again in Settings",
        ),
        Ok(store::Approval::Gone) => refuse(StatusCode::CONFLICT, GONE),
        Err(e) => db_error(e),
    }
}

pub(crate) async fn deny(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let binder = binder(&headers);
    let taken = state
        .db
        .with_conn(|c| store::deny_request(c, &id, &binder, super::now()));
    match taken {
        Ok(Some(req)) => {
            let redirect = callback(&state, &req, &[("error", "access_denied")]);
            Json(json!({ "redirect": redirect })).into_response()
        }
        Ok(None) => refuse(StatusCode::NOT_FOUND, GONE),
        Err(e) => db_error(e),
    }
}

fn clean_label(label: Option<&str>) -> Option<String> {
    let label: String = label
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_LABEL_CHARS)
        .collect();
    let label = label.trim();
    (!label.is_empty()).then(|| label.to_string())
}

/// The client's redirect URI with `params`, the client's own `state` and `iss`, this server's
/// issuer, so a client that talks to several can tell whose answer it got (RFC 9207).
fn callback(state: &WsState, req: &store::AuthRequest, params: &[(&str, &str)]) -> String {
    let Ok(mut url) = reqwest::Url::parse(&req.redirect_uri) else {
        return req.redirect_uri.clone();
    };
    {
        let mut q = url.query_pairs_mut();
        for (k, v) in params {
            q.append_pair(k, v);
        }
        if let Some(s) = &req.state {
            q.append_pair("state", s);
        }
        if let Some(connector) = &state.connector {
            q.append_pair("iss", &connector.public);
        }
    }
    url.into()
}

#[derive(Deserialize)]
pub(crate) struct NewClientBody {
    name: String,
    redirect_uris: Vec<String>,
    #[serde(default)]
    with_secret: bool,
}

/// The owner adds a client. The response is the one time its secret is shown.
pub(crate) async fn add_client(
    State(state): State<Arc<WsState>>,
    Json(body): Json<NewClientBody>,
) -> Response {
    if state.connector.is_none() {
        return connector_off();
    }
    let added = state.db.with_conn(|c| {
        store::clients::add_client(
            c,
            &body.name,
            &body.redirect_uris,
            body.with_secret,
            super::now(),
        )
    });
    match added {
        Ok(client) => {
            tracing::info!(client = %client.client_id, "oauth: the owner added a client");
            let mut res = Json(&client).into_response();
            res.headers_mut().insert(
                header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("no-store"),
            );
            res
        }
        // The store's messages are about the owner's own input, safe to show.
        Err(e) => refuse(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

/// Removes a client and revokes everything it was granted.
pub(crate) async fn remove_client(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
) -> Response {
    if state.connector.is_none() {
        return connector_off();
    }
    match state
        .db
        .with_conn(|c| store::clients::remove_client(c, &id, super::now()))
    {
        Ok(true) => {
            tracing::info!(client = %id, "oauth: the owner removed a client");
            Json(json!({ "removed": true })).into_response()
        }
        Ok(false) => refuse(StatusCode::NOT_FOUND, "no client with that id"),
        Err(e) => db_error(e),
    }
}
