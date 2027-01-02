//! Showing another device's HQ from this device's own server. While an upstream is set, a request
//! for `/api` or `/ws` that asks for the shown HQ is answered by it, so this app's own screens can be
//! that HQ's screens. The upstream is the loopback port the bridge opens to the paired device, with
//! the sign-in that device handed over; both are held in memory only, and nothing is set by default.
//!
//! A screen asks, by a header or a word in the address. Whatever does not ask stays here, so what
//! this device does for itself (its messages, its calendar, its restarts) cannot reach the other HQ
//! because someone forgot to say so.
//!
//! Only the owner of this device is forwarded: a request signed in with this server's own web token
//! that no proxy passed on. A paired browser or a caller through one of the doors keeps getting this
//! device's own HQ, never the other one with the owner's sign-in there.

use crate::WsState;
use crate::auth::{WebCredential, forwarded};
use crate::error::ApiError;
use crate::hello::HELLO_PATH;
use crate::origin::is_loopback_authority;
use axum::Json;
use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest};

pub(crate) const FOLLOW_PATH: &str = "/api/follow-upstream";
/// On every forwarded request. An HQ that is itself showing another never passes it on, so two
/// devices set to each other end in an answer, not a loop.
const FOLLOWED: &str = "x-hq-followed";
/// Set by a screen that means the shown HQ, not this device's.
const SHOWN_HEADER: &str = "x-hq-shown";
/// The same, for a socket opened by a page, which can set no header.
const SHOWN_QUERY: &str = "shown=1";
const CONNECT_WAIT: Duration = Duration::from_secs(10);
const HELLO_BYTES: usize = 64 * 1024;
/// What is this device's even while it shows another: signing in here, and this switch itself.
const OWN_PREFIXES: &[&str] = &["/api/auth/", "/api/ws-ticket", FOLLOW_PATH];
/// The other HQ's words about itself, laid over this one's `hello`. Its identity keys every saved
/// copy, so it is taken once, when the upstream is set, and does not change while it is away.
const HELLO_FROM_UPSTREAM: &[&str] = &["hq_id", "edition", "min_client", "tz", "tz_offset_minutes"];
/// Headers that belong to one hop, or that name this device's own sign-in.
const NOT_PASSED_ON: &[&str] = &[
    "authorization",
    "x-api-key",
    "host",
    "origin",
    "referer",
    "connection",
    "keep-alive",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "content-length",
];

#[derive(Clone)]
struct Upstream {
    port: u16,
    token: String,
    hello: Value,
}

/// The switch, held in [`WsState`].
#[derive(Default)]
pub(crate) struct Follow {
    upstream: RwLock<Option<Upstream>>,
    client: std::sync::OnceLock<reqwest::Client>,
}

impl Follow {
    fn current(&self) -> Option<Upstream> {
        self.upstream.read().unwrap().clone()
    }

    fn client(&self) -> &reqwest::Client {
        self.client.get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(CONNECT_WAIT)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_default()
        })
    }
}

/// Marks a socket opened with a ticket this device's own app asked for: a browser cannot put the
/// token on a socket, so the ticket has to carry who asked.
#[derive(Clone, Copy)]
pub(crate) struct OwnersTicket;

pub(crate) fn owner(request_headers: &HeaderMap, credential: Option<&WebCredential>) -> bool {
    matches!(credential, Some(WebCredential::Configured)) && !forwarded(request_headers)
}

#[derive(Deserialize)]
pub(crate) struct Set {
    port: u16,
    token: String,
}

fn status(upstream: Option<&Upstream>) -> Json<Value> {
    Json(match upstream {
        Some(u) => json!({ "following": true, "port": u.port, "hq_id": u.hello["hq_id"] }),
        None => json!({ "following": false }),
    })
}

fn refuse_others(headers: &HeaderMap, credential: Option<&WebCredential>) -> Result<(), ApiError> {
    if owner(headers, credential) {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "Only the app on this device can choose which HQ it shows.".into(),
    ))
}

/// `GET /api/follow-upstream`
pub(crate) async fn status_handler(
    State(state): State<Arc<WsState>>,
    credential: Option<axum::Extension<WebCredential>>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    refuse_others(&headers, credential.as_deref())?;
    Ok(status(state.follow.current().as_ref()))
}

/// `PUT /api/follow-upstream {port, token}`: show the HQ behind that loopback port from now on. It
/// is asked who it is first, and nothing changes unless it answers.
pub(crate) async fn set_handler(
    State(state): State<Arc<WsState>>,
    credential: Option<axum::Extension<WebCredential>>,
    headers: HeaderMap,
    Json(set): Json<Set>,
) -> Result<Json<Value>, ApiError> {
    refuse_others(&headers, credential.as_deref())?;
    // Whoever may show this HQ signs in as its owner, so would be shown the other one too.
    let shares = state
        .hq_config
        .as_ref()
        .is_some_and(|c| !c.bridge.followers.is_empty());
    if shares {
        return Err(ApiError::BadRequest(
            "This device lets others show its HQ. Take that back first.".into(),
        ));
    }
    if set.port < 1024 || HeaderValue::from_str(&set.token).is_err() || set.token.is_empty() {
        return Err(ApiError::BadRequest("port or token is not usable".into()));
    }
    let hello = ask_hello(&state.follow, set.port).await.ok_or_else(|| {
        ApiError::BadRequest("That HQ did not answer, so nothing changed.".into())
    })?;
    if hello["hq_id"]
        == crate::hello::hq_id(&state.vault_path)
            .ok()
            .as_deref()
            .unwrap_or("")
    {
        return Err(ApiError::BadRequest("That is this HQ.".into()));
    }
    let upstream = Upstream {
        port: set.port,
        token: set.token,
        hello,
    };
    *state.follow.upstream.write().unwrap() = Some(upstream.clone());
    Ok(status(Some(&upstream)))
}

/// `DELETE /api/follow-upstream`: this device's own HQ again.
pub(crate) async fn clear_handler(
    State(state): State<Arc<WsState>>,
    credential: Option<axum::Extension<WebCredential>>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    refuse_others(&headers, credential.as_deref())?;
    *state.follow.upstream.write().unwrap() = None;
    Ok(status(None))
}

async fn ask_hello(follow: &Follow, port: u16) -> Option<Value> {
    let url = format!("http://127.0.0.1:{port}{HELLO_PATH}");
    let res = follow
        .client()
        .get(url)
        .timeout(CONNECT_WAIT)
        .send()
        .await
        .ok()?;
    let body = res.error_for_status().ok()?.bytes().await.ok()?;
    let hello: Value = serde_json::from_slice(body.get(..HELLO_BYTES.min(body.len()))?).ok()?;
    hello["hq_id"].as_str().filter(|id| !id.is_empty())?;
    Some(hello)
}

fn is_own(path: &str) -> bool {
    OWN_PREFIXES.iter().any(|p| path.starts_with(p))
}

/// Whether the request means the shown HQ.
fn asks_for_the_shown(request: &Request) -> bool {
    request
        .headers()
        .get(SHOWN_HEADER)
        .is_some_and(|v| v.as_bytes() == b"1")
        || request
            .uri()
            .query()
            .is_some_and(|q| q.split('&').any(|p| p == SHOWN_QUERY))
}

/// Runs inside the web auth check, so what reaches it is already signed in here.
pub(crate) async fn layer(
    State(state): State<Arc<WsState>>,
    request: Request,
    next: Next,
) -> Response {
    let upstream = asks_for_the_shown(&request)
        .then(|| state.follow.current())
        .flatten();
    let Some(upstream) = upstream else {
        return next.run(request).await;
    };
    let path = request.uri().path().to_string();
    if path == HELLO_PATH {
        // Only a page or app on this device: a visitor through a door keeps this HQ's own name.
        let here = !forwarded(request.headers())
            && request
                .headers()
                .get(header::HOST)
                .and_then(|h| h.to_str().ok())
                .is_some_and(is_loopback_authority);
        let response = next.run(request).await;
        return if here {
            hello(upstream, response).await
        } else {
            response
        };
    }
    let guarded = path == "/ws" || path.starts_with("/api/");
    let credential = request.extensions().get::<WebCredential>();
    let owners = owner(request.headers(), credential)
        || (request.extensions().get::<OwnersTicket>().is_some() && !forwarded(request.headers()));
    if !guarded || is_own(&path) || !owners {
        return next.run(request).await;
    }
    if request.headers().contains_key(FOLLOWED) {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": "That HQ is itself showing another one." })),
        )
            .into_response();
    }
    if is_upgrade(request.headers()) {
        socket(state, upstream, request).await
    } else {
        pass_on(&state.follow, &upstream, request).await
    }
}

/// This server's `hello`, kept for its proof of holding the local token, under the other HQ's name.
async fn hello(upstream: Upstream, local: Response) -> Response {
    let (mut parts, body) = local.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, HELLO_BYTES).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    for key in HELLO_FROM_UPSTREAM {
        if let Some(theirs) = upstream.hello.get(key) {
            value[*key] = theirs.clone();
        }
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(value.to_string()))
}

fn headers_for_upstream(mine: &HeaderMap, token: &str) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (name, value) in mine {
        let name_str = name.as_str();
        if !NOT_PASSED_ON.contains(&name_str)
            && name_str != SHOWN_HEADER
            && !name_str.starts_with("sec-websocket-")
        {
            out.append(name.clone(), value.clone());
        }
    }
    if let Ok(bearer) = HeaderValue::from_str(&format!("Bearer {token}")) {
        out.insert(header::AUTHORIZATION, bearer);
    }
    out.insert(
        HeaderName::from_static(FOLLOWED),
        HeaderValue::from_static("1"),
    );
    out
}

fn away(why: &str) -> Response {
    (
        StatusCode::BAD_GATEWAY,
        Json(json!({ "error": why, "upstream": true })),
    )
        .into_response()
}

const NOT_ANSWERING: &str = "The other HQ is not answering.";
const NOT_ACCEPTED: &str = "The other HQ no longer accepts this device.";

async fn pass_on(follow: &Follow, upstream: &Upstream, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    let url = format!("http://127.0.0.1:{}{path}", upstream.port);
    let mut out = follow
        .client()
        .request(parts.method.clone(), url)
        .headers(headers_for_upstream(&parts.headers, &upstream.token));
    // A body is sent only where there is one: a GET with a chunked body is refused by some servers.
    if parts.headers.contains_key(header::CONTENT_LENGTH)
        || parts.headers.contains_key(header::TRANSFER_ENCODING)
    {
        if let Some(length) = parts.headers.get(header::CONTENT_LENGTH) {
            out = out.header(header::CONTENT_LENGTH, length);
        }
        out = out.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }
    let Ok(res) = out.send().await else {
        return away(NOT_ANSWERING);
    };
    // The app would read a 401 as its own sign-in having ended, and drop it.
    if res.status() == StatusCode::UNAUTHORIZED {
        return away(NOT_ACCEPTED);
    }
    let status = res.status();
    let mut headers = res.headers().clone();
    for hop in ["connection", "keep-alive", "transfer-encoding", "upgrade"] {
        headers.remove(hop);
    }
    let mut response = Response::new(Body::from_stream(res.bytes_stream()));
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}

fn is_upgrade(headers: &HeaderMap) -> bool {
    headers
        .get(header::UPGRADE)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"))
}

/// The address the socket goes to: the same path and words, without those meant for this server.
fn socket_url(port: u16, uri: &Uri) -> String {
    let query: Vec<&str> = uri
        .query()
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty() && !p.starts_with("ticket=") && *p != SHOWN_QUERY)
        .collect();
    let mut url = format!("ws://127.0.0.1:{port}{}", uri.path());
    if !query.is_empty() {
        url.push('?');
        url.push_str(&query.join("&"));
    }
    url
}

/// Opens the other HQ's socket first, so a refusal is an ordinary answer here, then joins the two.
async fn socket(state: Arc<WsState>, upstream: Upstream, request: Request) -> Response {
    let (mut parts, _) = request.into_parts();
    let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &state).await {
        Ok(upgrade) => upgrade,
        Err(refused) => return refused.into_response(),
    };
    let Ok(mut ask) = socket_url(upstream.port, &parts.uri).into_client_request() else {
        return away(NOT_ANSWERING);
    };
    ask.headers_mut()
        .extend(headers_for_upstream(&parts.headers, &upstream.token));
    let theirs =
        match tokio::time::timeout(CONNECT_WAIT, tokio_tungstenite::connect_async(ask)).await {
            Ok(Ok((theirs, _))) => theirs,
            Ok(Err(tungstenite::Error::Http(res))) if res.status() == StatusCode::UNAUTHORIZED => {
                return away(NOT_ACCEPTED);
            }
            _ => return away(NOT_ANSWERING),
        };
    // A sign-out here ends the socket, as it does for this HQ's own.
    let signed_out = state.auth_epoch.subscribe();
    upgrade.on_upgrade(move |mine| join(mine, theirs, signed_out))
}

type TheirSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn join(
    mine: WebSocket,
    theirs: TheirSocket,
    mut signed_out: tokio::sync::watch::Receiver<u64>,
) {
    let (mut to_me, mut from_me) = mine.split();
    let (mut to_them, mut from_them) = theirs.split();
    let up = async {
        while let Some(Ok(message)) = from_me.next().await {
            if to_them.send(to_theirs(message)).await.is_err() {
                break;
            }
        }
        let _ = to_them.close().await;
    };
    let down = async {
        while let Some(Ok(message)) = from_them.next().await {
            let Some(message) = to_mine(message) else {
                continue;
            };
            if to_me.send(message).await.is_err() {
                break;
            }
        }
        let _ = to_me.close().await;
    };
    tokio::select! {
        _ = up => {}
        _ = down => {}
        _ = signed_out.changed() => {}
    }
}

fn to_theirs(message: Message) -> tungstenite::Message {
    use tungstenite::protocol::{CloseFrame as Frame, frame::coding::CloseCode};
    match message {
        Message::Text(text) => tungstenite::Message::text(text.as_str()),
        Message::Binary(bytes) => tungstenite::Message::Binary(bytes),
        Message::Ping(bytes) => tungstenite::Message::Ping(bytes),
        Message::Pong(bytes) => tungstenite::Message::Pong(bytes),
        Message::Close(close) => tungstenite::Message::Close(close.map(|c| Frame {
            code: CloseCode::from(c.code),
            reason: c.reason.as_str().into(),
        })),
    }
}

fn to_mine(message: tungstenite::Message) -> Option<Message> {
    Some(match message {
        tungstenite::Message::Text(text) => Message::Text(text.as_str().into()),
        tungstenite::Message::Binary(bytes) => Message::Binary(bytes),
        tungstenite::Message::Ping(bytes) => Message::Ping(bytes),
        tungstenite::Message::Pong(bytes) => Message::Pong(bytes),
        tungstenite::Message::Close(close) => Message::Close(close.map(|c| CloseFrame {
            code: c.code.into(),
            reason: c.reason.as_str().into(),
        })),
        tungstenite::Message::Frame(_) => return None,
    })
}

#[cfg(test)]
#[path = "follow_upstream_tests.rs"]
mod tests;
