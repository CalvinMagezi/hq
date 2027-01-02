//! The phone door (`edge_apps.hq`): a loopback listener the bridge's app door points at, so the
//! owner's signed-in phone reaches HQ's web app from anywhere, through the forwarder.
//!
//! Unlike every other listener, strangers on the internet reach this one. So it lets in less than
//! the main port: only the web app's files and a one-time-code sign-in without a credential, only a
//! device sign-in (never the configured web token, never an API key) with one, and nothing of
//! `/mcp`, OAuth, webhooks, backups or setup at all. Threat model: `docs/security/PHONE_WEB_APP.md`.

use crate::WsState;
use crate::auth::{WebCredential, web_path_is_guarded};
use crate::tls::{STRIPPED_HEADERS, not_found};
use axum::http::header::{AUTHORIZATION, FORWARDED};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::IntoResponse;
use axum::{Router, body::Body, extract::Request, middleware::Next};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

/// Marks every request as forwarded: nothing here is ever "a caller on this machine".
const FORWARDED_VALUE: &str = "by=hq-phone-door;proto=https";
const API_KEY_HEADER: &str = "x-api-key";
const BEARER: &str = "Bearer ";
/// Where nothing on this door ever answers, with the whole subtree.
const CLOSED: [&str; 11] = [
    "/mcp",
    "/oauth",
    "/.well-known",
    "/hooks",
    "/health",
    "/api/setup",
    // Whole-vault backups, and the sign-in pages meant for a browser on this computer.
    "/backup",
    "/github/connect",
    "/google",
    "/connect/return",
    // Notes keys are for the owner's own devices, which reach HQ over their bridge.
    crate::app_notes::BASE,
];
const SOCKET_PATH: &str = "/ws";

fn under(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// What the request line and headers say on their own.
enum Verdict {
    Open,
    /// Answered as if nothing were there.
    Hidden,
    /// 401, the answer the web app reads as "sign in", and on which it drops a revoked token.
    SignIn,
    /// Open when this secret is a device sign-in.
    Device(String),
}

/// Wraps `router` for the phone door.
pub(crate) fn guard(router: Router, state: Arc<WsState>) -> Router {
    router.layer(axum::middleware::from_fn(
        move |mut req: Request<Body>, next: Next| {
            let state = state.clone();
            async move {
                match verdict(&req) {
                    Verdict::Open => {}
                    Verdict::Hidden => return not_found(),
                    Verdict::SignIn => return StatusCode::UNAUTHORIZED.into_response(),
                    Verdict::Device(secret) => {
                        if !is_device(state, secret).await {
                            return StatusCode::UNAUTHORIZED.into_response();
                        }
                    }
                }
                let headers = req.headers_mut();
                for name in STRIPPED_HEADERS {
                    headers.remove(name);
                }
                headers.remove(API_KEY_HEADER);
                headers.insert(FORWARDED, HeaderValue::from_static(FORWARDED_VALUE));
                next.run(req).await
            }
        },
    ))
}

fn verdict(req: &Request<Body>) -> Verdict {
    let path = req.uri().path();
    if CLOSED.iter().any(|prefix| under(path, prefix)) {
        return Verdict::Hidden;
    }
    // The hello's proof is keyed by the configured token: nothing here may test guesses at it.
    if path == crate::hello::HELLO_PATH && req.uri().query().is_some() {
        return Verdict::Hidden;
    }
    if let Some(value) = req.headers().get(AUTHORIZATION) {
        return match value.to_str().ok().and_then(|v| v.strip_prefix(BEARER)) {
            Some(secret) => Verdict::Device(secret.to_string()),
            None => Verdict::SignIn,
        };
    }
    // Without a credential: the app's own files, the two open `/api` routes and the chat
    // socket, which the auth middleware opens only for a single-use ticket.
    if path == SOCKET_PATH
        || path == crate::device_auth::EXCHANGE_PATH
        || path == crate::hello::HELLO_PATH
    {
        return Verdict::Open;
    }
    if web_path_is_guarded(path) {
        return Verdict::SignIn;
    }
    match *req.method() {
        Method::GET | Method::HEAD => Verdict::Open,
        _ => Verdict::Hidden,
    }
}

async fn is_device(state: Arc<WsState>, secret: String) -> bool {
    tokio::task::spawn_blocking(move || {
        matches!(
            state.web_credential(&secret),
            Some(WebCredential::Device(_))
        )
    })
    .await
    .unwrap_or(false)
}

/// Why the door stays shut, if it must. The configured web token is required, not only a device
/// token: with neither, sign-in is off.
fn refusal(state: &WsState) -> Option<&'static str> {
    if state.profile().is_lite() {
        return Some("not available under profile: lite");
    }
    state
        .configured_web_token()
        .is_none()
        .then_some("set web_auth_token first: without it HQ asks nobody to sign in")
}

/// Opens the door when `edge_apps.hq` is on. Called once from `create_router`.
pub(crate) fn spawn(state: &Arc<WsState>, router: Router) {
    let Some(port) = state
        .hq_config
        .as_ref()
        .filter(|c| c.edge_apps.hq)
        .map(|c| c.edge_apps.phone_door_port())
    else {
        return;
    };
    let state = state.clone();
    tokio::spawn(async move {
        if let Some(why) = refusal(&state) {
            return refuse(why);
        }
        let listen = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        match tokio::net::TcpListener::bind(listen).await {
            Ok(listener) => {
                tracing::info!(%listen, "phone door: listening");
                crate::listen::serve(listener, guard(router, state)).await;
            }
            Err(e) => refuse(&format!("could not listen on {listen}: {e}")),
        }
    });
}

fn refuse(why: &str) {
    tracing::error!("phone door stays shut: {why}");
    eprintln!("phone door not opened: {why}");
}

#[cfg(test)]
mod tests;
