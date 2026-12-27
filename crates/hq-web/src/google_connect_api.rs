//! Signing in to Google from the Lockbox screen (`docs/security/LOCKBOX.md`). The owner begins it
//! here and Google sends the browser back to `/google/return`. That page carries no credential: the
//! random `state` is the only capability, and without a sign-in the owner began it does nothing. A
//! browser on another device cannot reach this machine's loopback address, so the owner may paste
//! the address it stopped at instead.

use std::sync::{Arc, LazyLock};

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hq_core::config::HqConfig;
use hq_lockbox::Lockbox;
use hq_tools::agent_host::google_client::{self, Place};
use hq_tools::github::app::{finished_page, message_page};
use hq_tools::google::sign_in::{Client, DEFAULT_ITEM, Flows, RETURN_PATH, Reach, is_google};
use serde::Deserialize;
use serde_json::json;
use zeroize::{Zeroize, Zeroizing};

use crate::WsState;
use crate::error::ApiError;
use crate::github_connect_api::page;
use crate::lockbox_api::{Chosen, Owner, add_callers, api_error, checked, picture};
use crate::lockbox_picks::PICKS;
use crate::secrets_api::require_owner;

static FLOWS: LazyLock<Flows> = LazyLock::new(Flows::default);

/// The phone app itself; Settings is where the person left it.
const BACK_TO_APP: &str = "hq://settings/lockbox";

pub(crate) fn routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/api/lockbox/google/connect", post(connect))
        .route("/api/lockbox/google/found", get(on_computers))
        .route("/api/lockbox/google/finish", post(finish))
        .route(RETURN_PATH, get(returned))
}

#[derive(Deserialize)]
struct ConnectBody {
    /// The sign-in to renew. Empty for a new one.
    #[serde(default)]
    again: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
    /// The owner's client on one of their computers, instead of one typed here.
    #[serde(default)]
    from: Option<Place>,
    reach: Reach,
    /// How far each caller may go with it once it is connected.
    #[serde(default)]
    agents: Vec<Chosen>,
}

/// The client may come as one pasted file, so both are wiped.
impl Drop for ConnectBody {
    fn drop(&mut self) {
        self.client_id.zeroize();
        self.client_secret.zeroize();
    }
}

/// Which item a sign-in goes to and the client it uses: the one the owner picked on a computer or
/// typed, else the one of a sign-in that is already there.
fn begin(lockbox: &Lockbox, body: &ConnectBody, base: &str) -> anyhow::Result<String> {
    let there: Vec<String> = lockbox
        .list()
        .into_iter()
        .filter(is_google)
        .map(|m| m.name)
        .collect();
    let item = if body.again.is_empty() {
        (1..)
            .map(|n| match n {
                1 => DEFAULT_ITEM.to_string(),
                n => format!("{DEFAULT_ITEM}-{n}"),
            })
            .find(|name| lockbox.meta(name).is_err())
            .unwrap_or_default()
    } else {
        body.again.clone()
    };
    let client = if let Some(place) = &body.from {
        google_client::fetch(place)?
    } else if !body.client_id.trim().is_empty() {
        Client::from_typed(&body.client_id, &body.client_secret)?
    } else if there.contains(&item) {
        Client::of_item(lockbox, &item)?
    } else if let Some(first) = there.first() {
        Client::of_item(lockbox, first)?
    } else {
        anyhow::bail!("the client ID is empty");
    };
    let url = FLOWS.begin(client, &item, body.reach, base)?;
    PICKS.wait(&item, &body.agents);
    Ok(url)
}

/// The port of a request that came straight to this machine, whatever the settings say it is.
fn local_port(headers: &HeaderMap) -> Option<u16> {
    let host = headers.get(axum::http::header::HOST)?.to_str().ok()?;
    let (name, port) = host.rsplit_once(':')?;
    matches!(name, "127.0.0.1" | "localhost" | "[::1]")
        .then(|| port.parse().ok())
        .flatten()
}

/// Where the browser comes back to. Google takes any port on the loopback address.
pub(crate) fn base(state: &WsState, headers: &HeaderMap) -> String {
    let port = local_port(headers).unwrap_or_else(|| {
        state
            .hq_config
            .as_deref()
            .map_or_else(|| HqConfig::default().ws_port, |c| c.ws_port)
    });
    format!("http://127.0.0.1:{port}")
}

/// On which computers the owner has a client already. Says nothing of the client.
async fn on_computers(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
) -> Response {
    if let Some(refused) = require_owner(&state, &headers, who.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    match tokio::task::spawn_blocking(google_client::everywhere).await {
        Ok(found) => Json(json!({ "found": found })).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

async fn connect(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    // Text and not `Json`, whose error could quote a piece of what was typed into a log.
    body: String,
) -> Response {
    let body = Zeroizing::new(body);
    if let Some(refused) = require_owner(&state, &headers, who.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    let Ok(body) = serde_json::from_str::<ConnectBody>(&body) else {
        return ApiError::Unprocessable("this form was not understood".into()).into_response();
    };
    if let Err(e) = checked(&state.db, &body.agents) {
        return api_error(e).into_response();
    }
    let base = base(&state, &headers);
    let done = tokio::task::spawn_blocking(move || {
        let lockbox = hq_lockbox::installed().map_err(api_error)?;
        begin(&lockbox, &body, &base).map_err(|e| ApiError::Unprocessable(e.to_string()))
    })
    .await;
    match done {
        Ok(Ok(url)) => Json(json!({"url": url})).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[derive(Deserialize)]
struct FinishBody {
    address: String,
}

async fn finish(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Json(body): Json<FinishBody>,
) -> Response {
    if let Some(refused) = require_owner(&state, &headers, who.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    let lockbox = match hq_lockbox::installed() {
        Ok(b) => b,
        Err(e) => return api_error(e).into_response(),
    };
    match FLOWS.finish_pasted(&lockbox, &body.address).await {
        Ok(done) => {
            if let Err(e) = PICKS.give(&lockbox, &done.item) {
                return api_error(e).into_response();
            }
            let mut now = picture(&lockbox);
            add_callers(&state.db, &lockbox, &mut now);
            Json(now).into_response()
        }
        Err(e) => ApiError::Unprocessable(e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ReturnQuery {
    #[serde(default)]
    state: String,
    #[serde(default)]
    code: String,
}

/// The page a browser ends on, with a way back into the phone app where there is one.
pub(crate) fn finished(headers: &HeaderMap, title: &str, words: &str) -> Response {
    let on_phone = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ua| ua.contains("Android"));
    let back = on_phone.then_some(("Back to HQ", BACK_TO_APP));
    page(StatusCode::OK, finished_page(title, words, back))
}

async fn returned(headers: HeaderMap, Query(q): Query<ReturnQuery>) -> Response {
    let done = match hq_lockbox::installed() {
        Ok(lockbox) => match FLOWS.finish(&lockbox, &q.state, &q.code).await {
            Ok(done) => PICKS
                .give(&lockbox, &done.item)
                .map(|()| done.account)
                .map_err(Into::into),
            Err(e) => Err(e),
        },
        Err(e) => Err(e.into()),
    };
    match done {
        Ok(account) => {
            let words = format!("{account} is in your Lockbox. Go back to HQ.");
            finished(&headers, "Google is connected", &words)
        }
        Err(e) => page(
            StatusCode::FORBIDDEN,
            message_page("Google is not connected", &e.to_string()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_comes_back_to_the_port_it_was_on() {
        let port = |host: &str| {
            let mut h = HeaderMap::new();
            h.insert("host", host.parse().unwrap());
            local_port(&h)
        };
        assert_eq!(port("127.0.0.1:5699"), Some(5699));
        assert_eq!(port("localhost:5699"), Some(5699));
        assert_eq!(port("hq.example.com:5699"), None);
        assert_eq!(port("127.0.0.1"), None);
    }
}
