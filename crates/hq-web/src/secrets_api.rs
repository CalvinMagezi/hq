//! Owner-only HTTP routes for zero-knowledge secret intake:
//! - `GET /api/secrets/pending`
//! - `POST /api/secrets/fulfill/{id}`
//! - `POST /api/secrets/cancel/{id}`
//!
//! Raw secret values are never logged, never persisted to SQLite (`messages`, `messages_fts`,
//! `value_items`, or audit tables), and are zeroized immediately after host RPC delivery.

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use hq_tools::agent_host::{SecretDeliverAsk, SecretDeliverOutcome, SecretDeliverVar};
use hq_tools::secret_intake::{
    PendingSecretView, SecretResolution, SecretStoreError, dedup_key, target_summary,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use zeroize::Zeroize;

use crate::WsState;
use crate::auth::WebCredential;
use crate::error::ApiError;

impl WsState {
    /// This server's pending-secret store and how it tells the owner's open apps about a new card.
    /// A tool that files a card for somebody outside HQ's chat (`lockbox_request`) is given this one,
    /// so the owner's route here is the only way the card is ever fulfilled.
    pub fn secret_intake(&self) -> hq_tools::secret_intake::SecretIntake {
        let tx = self.tx.clone();
        hq_tools::secret_intake::SecretIntake {
            store: self.secret_requests.clone(),
            on_created: Some(Arc::new(move |view| broadcast_created(&tx, view))),
        }
    }
}

/// Seam for delivering secrets to a target host (`hq-host` over encrypted RPC in production,
/// injectable in tests).
pub trait SecretDeliverer: Send + Sync {
    fn deliver(&self, host: &str, ask: &SecretDeliverAsk)
    -> Result<SecretDeliverOutcome, ApiError>;
}

/// Default deliverer: resolves the target host and sends `secret.deliver` over encrypted host RPC.
pub struct HostSecretDeliverer;

impl SecretDeliverer for HostSecretDeliverer {
    fn deliver(
        &self,
        host: &str,
        ask: &SecretDeliverAsk,
    ) -> Result<SecretDeliverOutcome, ApiError> {
        let target = hq_tools::agent_host::host(Some(host))
            .map_err(|e| ApiError::Unavailable(format!("host {host:?} is not available: {e}")))?;
        target.deliver_secrets(ask).map_err(|e| match &e {
            hq_tools::agent_host::AgentHostError::Api { code, message }
                if matches!(
                    code.as_str(),
                    "invalid_cwd"
                        | "invalid_env_file"
                        | "env_file_tracked"
                        | "env_file_not_ignored"
                        | "not_a_git_repo"
                        | "invalid_vars"
                        | "invalid_var_name"
                        | "duplicate_var"
                        | "invalid_var_value"
                        | "unsupported_target"
                        | "invalid_target"
                        | "invalid_environment"
                        | "cli_missing"
                        | "target_cli_failed"
                        | "helper_running"
                        | "too_many_staged"
                ) =>
            {
                ApiError::Unprocessable(message.clone())
            }
            _ => ApiError::Unavailable(format!("host delivery failed: {e}")),
        })
    }
}

/// Puts what the owner typed into this machine's Lockbox.
struct LockboxDeliverer(hq_tools::secret_intake::LockboxTarget);

impl SecretDeliverer for LockboxDeliverer {
    fn deliver(&self, _: &str, ask: &SecretDeliverAsk) -> Result<SecretDeliverOutcome, ApiError> {
        let lockbox = hq_lockbox::installed().map_err(crate::lockbox_api::api_error)?;
        let values: Vec<(&str, &str)> = ask
            .vars
            .iter()
            // A paste often brings a space or a line end with it.
            .map(|v| (v.name.as_str(), v.value.trim()))
            .collect();
        let kept = self
            .0
            .store(&lockbox, &values)
            .map_err(crate::lockbox_api::api_error)?;
        Ok(SecretDeliverOutcome {
            vars_delivered: kept,
            target_summary: ask.env_file.clone(),
        })
    }
}

/// Request payload for `POST /api/secrets/fulfill/{id}`. Zeroizes all values on drop.
#[derive(Deserialize)]
pub(crate) struct FulfillRequest {
    #[serde(default)]
    values: HashMap<String, String>,
}

impl Drop for FulfillRequest {
    fn drop(&mut self) {
        for v in self.values.values_mut() {
            v.zeroize();
        }
        self.values.clear();
    }
}

const NO_WEB_TOKEN: &str = "This requires web authentication (set web_auth_token or sign in a device) so only the owner can use it.";

/// Ensures secret values in `SecretDeliverAsk` are zeroized on drop, including on unwind/panic.
struct ZeroizingAsk(SecretDeliverAsk);

impl Drop for ZeroizingAsk {
    fn drop(&mut self) {
        for v in &mut self.0.vars {
            v.value.zeroize();
        }
    }
}

/// Reverts a `Delivering` secret request back to `Pending` (or `Expired`) if delivery does not
/// reach `complete_fulfill` (e.g., RPC error, panic, or task cancellation).
struct DeliveringGuard {
    store: Arc<hq_tools::secret_intake::SecretRequestStore>,
    request_id: String,
    armed: bool,
}

impl DeliveringGuard {
    fn new(store: Arc<hq_tools::secret_intake::SecretRequestStore>, request_id: String) -> Self {
        Self {
            store,
            request_id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for DeliveringGuard {
    fn drop(&mut self) {
        if self.armed {
            self.store.abort_fulfill(&self.request_id);
        }
    }
}

/// Defense-in-depth owner-only guard:
/// - Rejects MCP/API key callers (`x-api-key`) even on loopback.
/// - Refuses secret intake when web auth is off (fail closed, matching `provider_keys` and
///   `setup_api`, so an unauthenticated loopback caller cannot read, fulfill, or cancel requests).
/// - Requires a verified `WebCredential` extension from `web_auth_middleware`.
pub(crate) async fn require_owner(
    state: &Arc<WsState>,
    headers: &HeaderMap,
    credential: Option<&WebCredential>,
) -> Option<Response> {
    if headers.contains_key("x-api-key") {
        return Some(
            ApiError::Forbidden("owner-only; API keys are not permitted".into()).into_response(),
        );
    }
    if !state.web_auth_enabled_async().await {
        return Some(ApiError::Forbidden(NO_WEB_TOKEN.into()).into_response());
    }
    if credential.is_none() {
        return Some(StatusCode::UNAUTHORIZED.into_response());
    }
    None
}

fn map_store_error(err: SecretStoreError) -> ApiError {
    match err {
        SecretStoreError::NotFound => ApiError::NotFound("secret request not found".into()),
        SecretStoreError::Gone(why) => {
            ApiError::Gone(format!("secret request is no longer active ({why})"))
        }
        SecretStoreError::Invalid(msg) => ApiError::BadRequest(msg),
    }
}

/// Broadcasts a metadata-only event when a secret request is created.
pub(crate) fn broadcast_created(
    tx: &tokio::sync::broadcast::Sender<String>,
    view: &PendingSecretView,
) {
    let payload = json!({
        "type": "secret_request_created",
        "request": view,
    });
    let _ = tx.send(payload.to_string());
}

fn broadcast_resolved(tx: &tokio::sync::broadcast::Sender<String>, res: &SecretResolution) {
    let payload = json!({
        "type": "secret_request_resolved",
        "resolution": res,
    });
    let _ = tx.send(payload.to_string());
}

/// Settles the paired Inbox `ValueItem` (metadata only — never writes secret values).
fn settle_inbox_item(
    db: &hq_db::Database,
    thread_id: Option<&str>,
    request_id: &str,
    approve: bool,
) {
    let key = dedup_key(thread_id, request_id);
    if let Ok(Some(item)) =
        hq_db::value_items::find_active_by_dedup(db, hq_core::types::ValueKind::ActionNeeded, &key)
    {
        let _ = if approve {
            hq_db::value_items::approve_by_id(db, &item.id)
        } else {
            hq_db::value_items::dismiss_by_id(db, &item.id)
        };
    }
}

/// `GET /api/secrets/pending` — returns metadata-only pending secret requests.
pub(crate) async fn list_pending_handler(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    credential: Option<axum::Extension<WebCredential>>,
) -> Response {
    if let Some(resp) = require_owner(&state, &headers, credential.as_ref().map(|e| &e.0)).await {
        return resp;
    }
    let requests = state.secret_requests.list_pending();
    Json(json!({ "requests": requests })).into_response()
}

/// `POST /api/secrets/fulfill/{id}` — single-use zero-knowledge delivery to the target host.
pub(crate) async fn fulfill_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    credential: Option<axum::Extension<WebCredential>>,
    Json(mut body): Json<FulfillRequest>,
) -> Response {
    if let Some(resp) = require_owner(&state, &headers, credential.as_ref().map(|e| &e.0)).await {
        return resp;
    }

    // Collect non-empty submitted variable names (never values).
    let provided_names: Vec<String> = body
        .values
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, _)| k.clone())
        .collect();

    let view = match state.secret_requests.begin_fulfill(&id, &provided_names) {
        Ok(v) => v,
        Err(e) => return map_store_error(e).into_response(),
    };

    // Preserve requested variable ordering when building the RPC payload.
    let mut vars: Vec<SecretDeliverVar> = Vec::new();
    for spec in &view.vars {
        if let Some(mut val) = body.values.remove(&spec.name) {
            if !val.is_empty() {
                vars.push(SecretDeliverVar {
                    name: spec.name.clone(),
                    value: std::mem::take(&mut val),
                });
            }
            val.zeroize();
        }
    }
    // Zeroize any remaining unused entries immediately.
    for v in body.values.values_mut() {
        v.zeroize();
    }
    body.values.clear();

    let ask = SecretDeliverAsk {
        target_kind: view.target_kind.clone(),
        cwd: view.cwd.clone(),
        env_file: view.env_file.clone(),
        vars,
        environment: view.environment.clone(),
        session_id: view.session_id.clone(),
        service_name: view.service_name.clone(),
    };

    let deliverer: Arc<dyn SecretDeliverer> = match &view.lockbox {
        // The Lockbox is on the machine HQ runs on: nothing is sent anywhere.
        Some(target) => Arc::new(LockboxDeliverer(target.clone())),
        None => state
            .secret_deliverer
            .clone()
            .unwrap_or_else(|| Arc::new(HostSecretDeliverer)),
    };
    let host_name = view.host.clone();

    // Run delivery + state transition in a spawned task with a drop guard so a client disconnect
    // mid-RPC can never leave the request permanently stuck in `Phase::Delivering`.
    let mut guard = DeliveringGuard::new(state.secret_requests.clone(), id.clone());
    let state_task = state.clone();
    let id_task = id.clone();
    let deliver_task = tokio::spawn(async move {
        let deliver_result = tokio::task::spawn_blocking(move || {
            let ask = ZeroizingAsk(ask);
            deliverer.deliver(&host_name, &ask.0)
        })
        .await;

        let outcome = match deliver_result {
            Ok(Ok(o)) => o,
            Ok(Err(api_err)) => return Err(api_err),
            Err(join_err) => return Err(ApiError::internal(join_err)),
        };

        let summary = target_summary(&view.host, &view.cwd, &view.env_file);
        let resolution = state_task.secret_requests.complete_fulfill(
            &id_task,
            outcome.vars_delivered.clone(),
            summary,
        );
        guard.disarm();

        // Log metadata ONLY (never values).
        tracing::info!(
            request_id = %resolution.request_id,
            host = %view.host,
            vars = ?resolution.vars_delivered,
            target = %resolution.target_summary,
            "secret request delivered"
        );

        let db = state_task.db.clone();
        let tid = view.thread_id.clone();
        let req_id = resolution.request_id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            settle_inbox_item(&db, tid.as_deref(), &req_id, true);
        })
        .await;

        broadcast_resolved(&state_task.tx, &resolution);
        Ok(resolution)
    });

    match deliver_task.await {
        Ok(Ok(resolution)) => Json(resolution).into_response(),
        Ok(Err(api_err)) => api_err.into_response(),
        Err(join_err) => ApiError::internal(join_err).into_response(),
    }
}

/// `POST /api/secrets/cancel/{id}` — cancels a pending secret request.
pub(crate) async fn cancel_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    credential: Option<axum::Extension<WebCredential>>,
) -> Response {
    if let Some(resp) = require_owner(&state, &headers, credential.as_ref().map(|e| &e.0)).await {
        return resp;
    }

    // Snapshot thread_id before cancelling so we can settle the inbox item.
    let thread_id = state
        .secret_requests
        .list_pending()
        .into_iter()
        .find(|r| r.request_id == id)
        .and_then(|r| r.thread_id);

    let resolution = match state.secret_requests.cancel(&id) {
        Ok(r) => r,
        Err(e) => return map_store_error(e).into_response(),
    };

    tracing::info!(
        request_id = %resolution.request_id,
        "secret request cancelled"
    );

    let db = state.db.clone();
    let req_id = resolution.request_id.clone();
    let _ = tokio::task::spawn_blocking(move || {
        settle_inbox_item(&db, thread_id.as_deref(), &req_id, false);
    })
    .await;

    broadcast_resolved(&state.tx, &resolution);
    Json(resolution).into_response()
}

#[cfg(all(test, unix))]
mod tests;
