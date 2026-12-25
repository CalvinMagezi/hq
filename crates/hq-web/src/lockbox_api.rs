//! The owner's screen of the Lockbox (`docs/security/LOCKBOX.md`): what is in it, what used it,
//! putting an item in, taking one out, switching one off, and opening it again after Stop
//! everything.
//!
//! Owner-only, like `secrets_api`: every route refuses an API key and an instance with no web
//! sign-in. No answer carries a value. Nothing in the tools, the agent or the MCP gateway names
//! these routes or what they call to open, allow or switch on
//! (`tests/lockbox_stays_with_the_owner.rs`).

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use hq_lockbox::{Lockbox, LockboxError, Who};
use hq_tools::secret_intake::LockboxTarget;
use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

use crate::WsState;
use crate::auth::WebCredential;
use crate::error::ApiError;
use crate::secrets_api::require_owner;

const USES_SHOWN: usize = 100;

pub(crate) fn routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/api/lockbox", get(show))
        .route("/api/lockbox/items", post(put))
        .route("/api/lockbox/logins/import", post(import))
        .route("/api/lockbox/items/{name}", delete(remove))
        .route("/api/lockbox/items/{name}/on", post(set_on))
        .route("/api/lockbox/shut", post(set_shut))
        .route("/api/lockbox/permissions/remove", post(disallow))
}

pub(crate) fn api_error(e: LockboxError) -> ApiError {
    let text = e.to_string();
    match e {
        LockboxError::NotFound(_) => ApiError::NotFound(text),
        LockboxError::Exists(_) | LockboxError::Frozen => ApiError::Conflict(text),
        LockboxError::Invalid(_) => ApiError::Unprocessable(text),
        LockboxError::NotHere | LockboxError::NoKey(_) => ApiError::Unavailable(text),
        _ => ApiError::Internal(text),
    }
}

pub(crate) type Owner = Option<axum::Extension<WebCredential>>;

/// Runs `f` on the Lockbox for the owner, off the async runtime: it reads files, and on a Mac the
/// first use reads the Keychain.
async fn owner(
    state: &Arc<WsState>,
    headers: &HeaderMap,
    credential: Owner,
    f: impl FnOnce(&Lockbox) -> hq_lockbox::Result<Value> + Send + 'static,
) -> Response {
    if let Some(refused) = require_owner(state, headers, credential.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    let done = tokio::task::spawn_blocking(move || f(&*hq_lockbox::installed()?)).await;
    match done {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => api_error(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

pub(crate) fn picture(b: &Lockbox) -> Value {
    json!({
        "items": b.list(),
        // Whose each website login is: two for one site look alike without it.
        "accounts": b.accounts_for_owner().unwrap_or_default(),
        "shut": b.is_frozen(),
        "trouble": b.trouble(),
        "permissions": b.grants().unwrap_or_default(),
        "uses": b.uses(USES_SHOWN),
        "known_tools": crate::tool_connect_api::known_tools(),
    })
}

async fn show(State(state): State<Arc<WsState>>, headers: HeaderMap, who: Owner) -> Response {
    owner(&state, &headers, who, |b| Ok(picture(b))).await
}

#[derive(Deserialize)]
struct PutBody {
    name: String,
    #[serde(default)]
    label: String,
    sites: Vec<String>,
    #[serde(default)]
    send_as: String,
    values: Values,
    #[serde(default)]
    replace: bool,
}

/// What the owner typed, wiped when the request is over.
#[derive(Deserialize)]
#[serde(transparent)]
struct Values(HashMap<String, String>);

impl Drop for Values {
    fn drop(&mut self) {
        self.0.values_mut().for_each(Zeroize::zeroize);
    }
}

async fn put(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    // Text and not `Json`, whose error could quote a piece of what was typed into a log.
    body: String,
) -> Response {
    let body = Zeroizing::new(body);
    owner(&state, &headers, who, move |b| {
        let bad = |m: &str| LockboxError::Invalid(m.into());
        let body: PutBody =
            serde_json::from_str(&body).map_err(|_| bad("this form was not understood"))?;
        let send_as = hq_lockbox::SendAs::parse(&body.send_as)?;
        let mut values = Vec::new();
        for (field, label) in send_as.fields() {
            match body.values.0.get(*field).map(|v| v.trim()) {
                Some(v) if !v.is_empty() => values.push((*field, v)),
                _ => return Err(bad(&format!("{label} is empty"))),
            }
        }
        LockboxTarget {
            name: body.name.trim().to_string(),
            label: body.label.clone(),
            sites: body.sites.clone(),
            send_as,
            replaces: body.replace,
            account: None,
            more: Vec::new(),
        }
        .store(b, &values)?;
        Ok(picture(b))
    })
    .await
}

/// The file a password manager exported, as it is. Answers with the Lockbox and what became of the file.
async fn import(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    body: String,
) -> Response {
    let body = Zeroizing::new(body);
    owner(&state, &headers, who, move |b| {
        let file = hq_lockbox::read_export(&body)?;
        let done = b.import(&file.logins)?;
        let mut out = picture(b);
        out["imported"] = json!(done);
        out["imported"]["left_out"] = json!(file.left_out.len());
        Ok(out)
    })
    .await
}

async fn remove(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Path(name): Path<String>,
) -> Response {
    owner(&state, &headers, who, move |b| {
        let was = b.meta(&name).ok();
        b.remove(&name)?;
        if was.is_some_and(|m| m.kind == hq_lockbox::Kind::SignIn) {
            crate::tool_connect_api::forget(&name);
        }
        Ok(picture(b))
    })
    .await
}

#[derive(Deserialize)]
struct OnBody {
    on: bool,
}

async fn set_on(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Path(name): Path<String>,
    Json(body): Json<OnBody>,
) -> Response {
    owner(&state, &headers, who, move |b| {
        b.set_on(&name, body.on)?;
        Ok(picture(b))
    })
    .await
}

#[derive(Deserialize)]
struct ShutBody {
    shut: bool,
}

async fn set_shut(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Json(body): Json<ShutBody>,
) -> Response {
    owner(&state, &headers, who, move |b| {
        if body.shut {
            b.freeze()?;
        } else {
            b.unfreeze()?;
        }
        Ok(picture(b))
    })
    .await
}

#[derive(Deserialize)]
struct PermissionBody {
    who: Who,
    item: String,
}

async fn disallow(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Json(body): Json<PermissionBody>,
) -> Response {
    owner(&state, &headers, who, move |b| {
        b.disallow(&body.who, &body.item)?;
        Ok(picture(b))
    })
    .await
}

#[cfg(all(test, unix))]
mod request_tests;
#[cfg(all(test, unix))]
mod tests;
