//! The browser's side of connecting GitHub (`docs/security/LOCKBOX.md`). A Custom Tab cannot send
//! the web token, so the browser's routes carry no credential: the random `state` is the only
//! capability, and without a flow an owner started they do nothing.
//!
//! GitHub makes the owner's App (`/return`), the owner installs it (`/installed`) and signs in
//! (`/signed-in`). The sign-in goes into the Lockbox. Signing in again is one press.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Extension, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hq_core::config::HqConfig;
use hq_tools::github::app::{
    AppClient, Flows, INSTALLED_PATH, PAGE_HEADERS, Page, RETURN_PATH, SIGNED_IN_PATH, START_PATH,
    Standing, TokenRefused, finished_page, message_page, standing, start_page,
};
use hq_tools::github::connect::{NextStep, SignIns};
use hq_tools::github_user::account;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::WsState;
use crate::error::ApiError;
use crate::lockbox_api::{Chosen, Owner, api_error, checked};
use crate::lockbox_picks::PICKS;
use crate::secrets_api::require_owner;

/// The phone app's own link to the Lockbox.
const BACK_TO_APP: &str = "hq://settings/lockbox";
/// How long after the owner began a browser coming back from installing is sent on to sign in.
const WANTED_FOR: Duration = Duration::from_secs(20 * 60);

/// One server's connection attempts and the address GitHub sends the browser back to.
pub struct BrowserFlow {
    pub flows: Flows,
    pub sign_ins: SignIns,
    pub client: AppClient,
    pub base: String,
    /// Woken once the owner has signed in, for `hq github connect`.
    pub connected: Notify,
    begun: Mutex<Option<Instant>>,
}

impl BrowserFlow {
    pub fn new(client: AppClient, base: String) -> Self {
        Self {
            flows: Flows::default(),
            sign_ins: SignIns::default(),
            client,
            base,
            connected: Notify::new(),
            begun: Mutex::new(None),
        }
    }

    /// Starts a flow and returns the address to open. Owner paths only.
    pub fn begin(&self) -> String {
        *self.begun.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        format!("{}{START_PATH}?state={}", self.base, self.flows.begin())
    }

    fn wanted(&self) -> bool {
        let begun = self.begun.lock().unwrap_or_else(|e| e.into_inner());
        begun.is_some_and(|at| at.elapsed() < WANTED_FOR)
    }
}

#[derive(Deserialize)]
struct StartQuery {
    #[serde(default)]
    state: String,
}

#[derive(Deserialize)]
struct ReturnQuery {
    #[serde(default)]
    state: String,
    #[serde(default)]
    code: String,
}

pub fn browser_routes<S>(flow: Arc<BrowserFlow>) -> Router<S> {
    Router::new()
        .route(START_PATH, get(start))
        .route(RETURN_PATH, get(returned))
        .route(INSTALLED_PATH, get(installed))
        .route(SIGNED_IN_PATH, get(signed_in))
        .with_state(flow)
}

pub(crate) fn page(status: StatusCode, page: Page) -> Response {
    let mut response = (status, axum::response::Html(page.html)).into_response();
    let headers = response.headers_mut();
    for (name, value) in PAGE_HEADERS {
        headers.insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    if let Ok(csp) = HeaderValue::from_str(&page.csp) {
        headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    }
    response
}

fn not_connected(why: &str) -> Response {
    page(
        StatusCode::FORBIDDEN,
        message_page("GitHub is not connected", why),
    )
}

/// The first page of a flow: GitHub's page to make the App, or, when there is one already, straight
/// on to installing it or signing in.
async fn start(State(flow): State<Arc<BrowserFlow>>, Query(q): Query<StartQuery>) -> Response {
    if !flow.flows.is_pending(&q.state) {
        let refused = message_page(
            "Start again",
            "This link was not started here, or has expired.",
        );
        return page(StatusCode::FORBIDDEN, refused);
    }
    match flow.client.next_step(&flow.sign_ins, &flow.base).await {
        Ok(NextStep::Create) => page(StatusCode::OK, start_page(&q.state, &flow.base)),
        Ok(NextStep::Install(url) | NextStep::Authorize(url)) => Redirect::to(&url).into_response(),
        Err(e) => not_connected(&e.to_string()),
    }
}

async fn returned(State(flow): State<Arc<BrowserFlow>>, Query(q): Query<ReturnQuery>) -> Response {
    match flow.client.finish(&flow.flows, &q.state, &q.code).await {
        Ok(record) => Redirect::to(&record.install_url()).into_response(),
        Err(e) => not_connected(&e.to_string()),
    }
}

/// Anyone can open this address, so it changes nothing. While the owner is connecting, it sends
/// the browser on to sign in; GitHub's answer there is checked against the App's owner.
async fn installed(State(flow): State<Arc<BrowserFlow>>) -> Response {
    let next = match flow.wanted() {
        true => flow.client.next_step(&flow.sign_ins, &flow.base).await,
        false => Ok(NextStep::Create),
    };
    match next {
        Ok(NextStep::Authorize(url)) => Redirect::to(&url).into_response(),
        Ok(_) => page(
            StatusCode::OK,
            message_page("One more step", "Go back to HQ and press GitHub again."),
        ),
        Err(e) => not_connected(&e.to_string()),
    }
}

async fn signed_in(
    State(flow): State<Arc<BrowserFlow>>,
    headers: HeaderMap,
    Query(q): Query<ReturnQuery>,
) -> Response {
    let done = flow
        .client
        .sign_in(&flow.sign_ins, &flow.base, &q.state, &q.code)
        .await;
    let connected = match done {
        Ok(connected) => connected,
        Err(e) => return not_connected(&e.to_string()),
    };
    if let Some(lockbox) = flow.client.store().lockbox()
        && let Err(e) = PICKS.give(lockbox, account::ITEM)
    {
        tracing::warn!(error = %e, "github: who may use it was not written");
    }
    flow.connected.notify_waiters();
    let on_phone = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ua| ua.contains("Android"));
    let back = on_phone.then_some(("Back to HQ", BACK_TO_APP));
    let body = format!(
        "HQ can now work on GitHub as {}. It is in the Lockbox, where you choose who else may use \
         it. An older \"HQ Coder\" App, if you made one, can be deleted on GitHub.",
        connected.login
    );
    page(
        StatusCode::OK,
        finished_page("GitHub is connected", &body, back),
    )
}

#[derive(Deserialize)]
struct LockboxConnect {
    /// How far each caller may go with it once it is connected.
    #[serde(default)]
    agents: Vec<Chosen>,
}

async fn lockbox_connect(
    State(state): State<Arc<WsState>>,
    Extension(flow): Extension<Arc<BrowserFlow>>,
    headers: HeaderMap,
    who: Owner,
    Json(body): Json<LockboxConnect>,
) -> Response {
    if let Some(refused) = require_owner(&state, &headers, who.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    if let Err(e) = checked(&state.db, &body.agents) {
        return api_error(e).into_response();
    }
    PICKS.wait(account::ITEM, &body.agents);
    Json(json!({"url": flow.begin()})).into_response()
}

/// The Lockbox's own press on GitHub.
pub(crate) fn lockbox_routes(flow: Arc<BrowserFlow>) -> Router<Arc<WsState>> {
    Router::new()
        .route("/api/lockbox/github/connect", post(lockbox_connect))
        .layer(Extension(flow))
}

/// The flow for this server, or `None` when no HTTP client could be built. The address is
/// always loopback: on a phone that is HQ's own server, reached by the browser beside it.
pub(crate) fn flow_for(state: &WsState) -> Option<Arc<BrowserFlow>> {
    let port = state
        .hq_config
        .as_deref()
        .map_or_else(|| HqConfig::default().ws_port, |c| c.ws_port);
    let client = AppClient::standard().ok()?;
    Some(Arc::new(BrowserFlow::new(
        client,
        format!("http://127.0.0.1:{port}"),
    )))
}

/// With sign-in off, `/api` answers anything local, including a model's shell, so nothing that
/// changes the connection runs without it. `hq github` is the way in on such an install.
pub(crate) async fn require_sign_in(
    State(state): State<Arc<WsState>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if request.method() == axum::http::Method::GET || state.web_auth_enabled_async().await {
        return next.run(request).await;
    }
    let refused =
        json!({"error": "Turn on sign-in for this HQ, or use `hq github` on this machine."});
    (StatusCode::FORBIDDEN, Json(refused)).into_response()
}

/// Behind the web credential, which is the owner's: `/mcp` and its keys never reach these.
pub(crate) fn owner_routes<S>(flow: Arc<BrowserFlow>) -> Router<S> {
    Router::new()
        .route("/api/github", get(status))
        .route("/api/github/connect", post(connect))
        .route("/api/github/disconnect", post(disconnect))
        .route("/api/github/repos/scan", post(scan))
        .route("/api/github/repos/confirm", post(confirm))
        .with_state(flow)
}

fn not_a_refusal(error: anyhow::Error) -> Result<(), ApiError> {
    if error.downcast_ref::<TokenRefused>().is_some() {
        return Ok(());
    }
    Err(ApiError::internal(format!("GitHub check failed: {error}")))
}

/// Where the connection stands. Finds the installation after the person pressed Install, and
/// reads the repositories the first time there are any, so the phone only has to ask.
async fn status(State(flow): State<Arc<BrowserFlow>>) -> Result<Json<Value>, ApiError> {
    let client = &flow.client;
    let waiting = client
        .store()
        .load()
        .is_some_and(|r| r.installation_id.is_none() && !r.needs_reconnect);
    if waiting && let Err(e) = client.refresh_installation().await {
        not_a_refusal(e)?;
    }
    let installed = standing(client.store().load().as_ref()) == Standing::Connected;
    if installed
        && client.repositories().is_empty()
        && let Err(e) = client.scan_repositories().await
    {
        not_a_refusal(e)?;
    }
    Ok(Json(status_body(client)))
}

fn status_body(client: &AppClient) -> Value {
    let record = client.store().load();
    json!({
        "standing": standing(record.as_ref()),
        "owner": record.as_ref().map(|r| r.owner_login.clone()),
        "slug": record.as_ref().map(|r| r.slug.clone()),
        "repository_selection": record.as_ref().and_then(|r| r.repository_selection.clone()),
        "install_url": record.as_ref().map(|r| r.install_url()),
        "settings_url": record.as_ref().map(|r| r.settings_url()),
        "first_task_confirmed": record.as_ref().is_some_and(|r| r.first_task_confirmed),
        "in_lockbox": client.store().signed_in().is_some(),
        "waiting_for_sign_in": client.waiting_for_sign_in(),
        "repos": repo_rows(client),
    })
}

fn repo_rows(client: &AppClient) -> Vec<Value> {
    client
        .repositories()
        .iter()
        .map(|r| json!({"flagged": r.flagged(), "picked": r.picked(), "report": r}))
        .collect()
}

async fn connect(State(flow): State<Arc<BrowserFlow>>) -> Json<Value> {
    Json(json!({"url": flow.begin()}))
}

async fn disconnect(State(flow): State<Arc<BrowserFlow>>) -> Result<Json<Value>, ApiError> {
    let settings_url = flow
        .client
        .disconnect()
        .map_err(|e| ApiError::internal(format!("could not remove the key: {e}")))?;
    Ok(Json(json!({"settings_url": settings_url})))
}

async fn scan(State(flow): State<Arc<BrowserFlow>>) -> Result<Json<Value>, ApiError> {
    if let Err(e) = flow.client.scan_repositories().await {
        not_a_refusal(e)?;
    }
    Ok(Json(status_body(&flow.client)))
}

#[derive(Deserialize)]
struct ConfirmBody {
    repo: String,
}

async fn confirm(
    State(flow): State<Arc<BrowserFlow>>,
    Json(body): Json<ConfirmBody>,
) -> Result<Json<Value>, ApiError> {
    let known = flow
        .client
        .confirm_repository(&body.repo)
        .map_err(|e| ApiError::internal(format!("could not save that: {e}")))?;
    Ok(Json(json!({"confirmed": known})))
}

#[cfg(test)]
#[path = "github_connect_api_tests.rs"]
mod tests;
