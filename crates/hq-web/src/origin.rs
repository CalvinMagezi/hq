//! Cross-origin protection for the web API, the chat socket and `/mcp`.
//!
//! A page on another site can make a victim's browser send requests to a local
//! instance. CORS alone does not stop that: it only hides responses, never
//! blocks a state-changing request or a WebSocket. So a browser request that
//! carries a foreign `Origin` (anything but this server's own origin or one in
//! `web_allowed_origins`, a page on another loopback port included) is refused
//! before it reaches a handler, and an
//! instance without a web token also checks `Host` against the names it is
//! reachable under, because a rebound DNS name makes the attacker same-origin.

use axum::http::{Method, StatusCode, header};
use axum::response::IntoResponse;
use std::net::IpAddr;

const LOCALHOST: &str = "localhost";

/// The host part of `host[:port]`, lowercased, with IPv6 brackets removed.
fn hostname(authority: &str) -> String {
    let authority = authority.trim().to_ascii_lowercase();
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("").to_string();
    }
    authority.split(':').next().unwrap_or("").to_string()
}

fn is_loopback_name(host: &str) -> bool {
    host == LOCALHOST
        || host.ends_with(".localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// `scheme://authority` of an origin, lowercased and without a trailing slash.
fn normalize_origin(origin: &str) -> String {
    origin.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn origin_authority(origin: &str) -> Option<&str> {
    origin.split_once("://").map(|(_, rest)| rest)
}

/// `authority` without the default port of `scheme`, so `Host: hq.example:443` and
/// `Origin: https://hq.example` name the same server.
fn without_default_port<'a>(scheme: &str, authority: &'a str) -> &'a str {
    let default = match scheme {
        "http" => ":80",
        "https" => ":443",
        _ => return authority,
    };
    authority.strip_suffix(default).unwrap_or(authority)
}

/// Whether a browser `Origin` may call this server: one of the configured origins, or the
/// page this server itself served (an `http` or `https` origin whose authority is `Host`).
///
/// Being on loopback earns nothing. A dev server, a notebook or `python -m http.server` on
/// another local port is a different origin, and with sign-in off it could otherwise read the
/// chat socket and type into it as the owner. A page HQ serves, directly or through a proxy
/// that keeps `Host` (the Vite dev server, the desktop app's proxy), is same-origin.
pub(crate) fn origin_allowed(origin: &str, host_header: Option<&str>, allowed: &[String]) -> bool {
    let origin = normalize_origin(origin);
    let Some((scheme, authority)) = origin.split_once("://") else {
        return false;
    };
    if allowed.iter().any(|a| normalize_origin(a) == origin) {
        return true;
    }
    if !matches!(scheme, "http" | "https") {
        return false;
    }
    host_header.is_some_and(|h| {
        let host = h.trim().to_ascii_lowercase();
        without_default_port(scheme, &host) == without_default_port(scheme, authority)
    })
}

/// Whether `Host` names this server: loopback, or the host of a configured
/// origin. Only enforced when no web token is set; with a token, a rebound
/// name still cannot authenticate.
pub(crate) fn host_allowed(host_header: &str, allowed: &[String]) -> bool {
    let host = hostname(host_header);
    is_loopback_name(&host)
        || allowed.iter().any(|a| {
            origin_authority(&normalize_origin(a)).is_some_and(|auth| hostname(auth) == host)
        })
}

/// Paths a hostile page must not reach: everything the web token guards, the token-free
/// device-code exchange, and `/mcp`, whose key a browser would never hold but whose dev
/// mode is open.
fn is_protected_path(path: &str) -> bool {
    crate::auth::web_path_is_guarded(path)
        || path == crate::device_auth::EXCHANGE_PATH
        || path == "/mcp"
        || path.starts_with("/mcp/")
}

/// Why a request is refused, if it is. `host` is the `Host` header, or the URI
/// authority on HTTP/2. A request with neither did not come from a browser.
pub(crate) fn rejection(
    method: &Method,
    path: &str,
    host: Option<&str>,
    origin: Option<&str>,
    allowed: &[String],
    has_web_token: bool,
) -> Option<&'static str> {
    if !is_protected_path(path) || method == Method::OPTIONS {
        return None;
    }
    if !has_web_token && host.is_some_and(|h| !host_allowed(h, allowed)) {
        return Some("unrecognised Host header");
    }
    match origin {
        Some(origin) if !origin_allowed(origin, host, allowed) => {
            Some("cross-origin request refused")
        }
        _ => None,
    }
}

/// Header every browser request that changes a harness session must carry. A
/// hostile page on another origin cannot set it without a CORS preflight, and
/// the CORS layer does not list it, so the preflight fails. It is a second wall
/// behind [`origin_allowed`].
pub(crate) const CLIENT_HEADER: &str = "x-hq-client";

const SESSION_API_PREFIX: &str = "/api/harness-sessions/";
/// First-run setup writes a credential, so its POSTs need the header too.
const SETUP_API_PREFIX: &str = "/api/setup/";
/// Approving a claude.ai connection, arming and revoking grant or end remote access.
const OAUTH_API_PREFIX: &str = "/api/oauth/";
/// Issuing a sign-in code and trading one for the web token hand out a credential.
const AUTH_API_PREFIX: &str = "/api/auth/";
/// Replacing a model key from Settings writes a credential, like setup.
const PROVIDER_KEY_PATH: &str = "/api/settings/provider-key";

/// Endpoints that type into, take over or answer for a session. A cached PWA older than the
/// header loses `drive`, `goal` and `unwatch` until its worker updates the shell, which is a
/// smaller risk than any page on the internet driving a session.
const HEADER_GUARDED_ACTIONS: [&str; 10] = [
    "send", "adopt", "stop", "resume", "rename", "archive", "drive", "goal", "unwatch", "answer",
];

/// Answering an Inbox item approves or declines on the owner's behalf.
const NOTIFICATIONS_API_PREFIX: &str = "/api/notifications/";
const NOTIFICATION_GUARDED_ACTIONS: [&str; 2] = ["answer", "action"];

/// The owner's "I checked this, it is safe" on a chat clears what taints its next turn, which is as
/// much an answer on the owner's behalf as approving an item: `/api/chat/threads/{id}/reviewed`.
const CHAT_THREADS_PREFIX: &str = "/api/chat/threads/";
const REVIEWED_ACTION: &str = "/reviewed";

/// Starting an agent and creating its folders are new endpoints, so they are guarded from the start.
const SPAWN_API_PATH: &str = "/api/harness-sessions";
const WORKBENCH_API_PREFIX: &str = "/api/workbench/";

/// Whether the request types into or adopts a harness session without the client header.
pub(crate) fn missing_client_header(method: &Method, path: &str, has_header: bool) -> bool {
    let guarded = path.strip_prefix(SESSION_API_PREFIX).is_some_and(|rest| {
        rest.rsplit('/')
            .next()
            .is_some_and(|action| HEADER_GUARDED_ACTIONS.contains(&action))
    });
    let answers_item = path
        .strip_prefix(NOTIFICATIONS_API_PREFIX)
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_, action)| NOTIFICATION_GUARDED_ACTIONS.contains(&action));
    let marks_reviewed = path.starts_with(CHAT_THREADS_PREFIX) && path.ends_with(REVIEWED_ACTION);
    let guarded = guarded
        || answers_item
        || marks_reviewed
        || path == SPAWN_API_PATH
        || path.starts_with(WORKBENCH_API_PREFIX)
        || path.starts_with(SETUP_API_PREFIX)
        || path.starts_with(OAUTH_API_PREFIX)
        || path.starts_with(AUTH_API_PREFIX)
        || path == PROVIDER_KEY_PATH;
    guarded && !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) && !has_header
}

fn request_host(request: &axum::extract::Request) -> Option<String> {
    request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| request.uri().authority().map(|a| a.to_string()))
}

/// Axum middleware applying [`rejection`] with the server's configured origins.
pub(crate) async fn origin_guard(
    axum::extract::State(state): axum::extract::State<std::sync::Arc<crate::WsState>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    // Only protected paths read it, and it costs a database read when no token is configured.
    let has_token = is_protected_path(request.uri().path()) && state.web_auth_enabled_async().await;
    let host = request_host(&request);
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok());
    let refused = rejection(
        request.method(),
        request.uri().path(),
        host.as_deref(),
        origin,
        &state.allowed_origins,
        has_token,
    );
    let has_client_header = request.headers().contains_key(CLIENT_HEADER);
    let refused = refused.or_else(|| {
        missing_client_header(request.method(), request.uri().path(), has_client_header)
            .then_some("missing X-HQ-Client header")
    });
    if let Some(reason) = refused {
        tracing::warn!(path = %request.uri().path(), reason, "web: request refused by origin guard");
        return (StatusCode::FORBIDDEN, reason).into_response();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: Option<&str> = Some("127.0.0.1:5678");
    const EVIL: Option<&str> = Some("https://evil.example");

    fn tailnet() -> Vec<String> {
        vec!["https://hq.example.ts.net:8443/".to_string()]
    }

    #[test]
    fn configured_and_same_origin_are_allowed() {
        let allowed = tailnet();
        assert!(origin_allowed(
            "http://127.0.0.1:5678",
            Some("127.0.0.1:5678"),
            &[]
        ));
        assert!(origin_allowed("http://[::1]:5678", Some("[::1]:5678"), &[]));
        assert!(origin_allowed(
            "http://localhost:4747",
            Some("LOCALHOST:4747"),
            &[]
        ));
        assert!(origin_allowed(
            "https://hq.example.ts.net",
            Some("hq.example.ts.net:443"),
            &[]
        ));
        assert!(origin_allowed(
            "http://localhost:3000",
            Some("127.0.0.1:5678"),
            &["http://localhost:3000".to_string()]
        ));
        assert!(origin_allowed(
            "https://HQ.example.ts.net:8443",
            None,
            &allowed
        ));
        assert!(origin_allowed(
            "https://box.lan:5678",
            Some("box.lan:5678"),
            &[]
        ));
    }

    #[test]
    fn hostile_and_opaque_origins_are_refused() {
        let allowed = tailnet();
        assert!(!origin_allowed(
            "https://evil.example",
            Some("127.0.0.1:5678"),
            &allowed
        ));
        assert!(!origin_allowed("null", Some("127.0.0.1:5678"), &allowed));
        assert!(!origin_allowed(
            "https://hq.example.ts.net:9999",
            None,
            &allowed
        ));
        assert!(!origin_allowed(
            "https://localhost.evil.example",
            None,
            &allowed
        ));
    }

    /// A dev server, a notebook or a downloaded HTML file served on another local port is
    /// another origin: loopback is not a credential.
    #[test]
    fn another_local_port_is_another_origin() {
        let host = Some("127.0.0.1:5678");
        for origin in [
            "http://localhost:3000",
            "http://127.0.0.1:8000",
            "http://127.0.0.1:5679",
            "http://[::1]:8888",
            "http://app.localhost:5678",
            "http://localhost:5678",
        ] {
            assert!(!origin_allowed(origin, host, &[]), "{origin}");
        }
        assert!(!origin_allowed("http://localhost:5173", None, &[]));
        assert!(!origin_allowed("file://127.0.0.1:5678", host, &[]));
        for path in ["/ws", "/api/tasks", "/mcp"] {
            for has_token in [false, true] {
                assert!(
                    rejection(
                        &Method::GET,
                        path,
                        host,
                        Some("http://localhost:3000"),
                        &[],
                        has_token
                    )
                    .is_some(),
                    "{path}"
                );
            }
        }
    }

    #[test]
    fn host_check_stops_dns_rebinding() {
        let allowed = tailnet();
        assert!(host_allowed("127.0.0.1:5678", &allowed));
        assert!(host_allowed("localhost", &allowed));
        assert!(host_allowed("[::1]:5678", &allowed));
        assert!(host_allowed("hq.example.ts.net:8443", &allowed));
        assert!(host_allowed("hq.example.ts.net", &allowed));
        assert!(!host_allowed("rebind.evil.example:5678", &allowed));
    }

    #[test]
    fn state_changing_request_from_hostile_page_is_refused() {
        for path in ["/api/tasks", "/api/note/create", "/ws", "/mcp"] {
            assert!(
                rejection(&Method::POST, path, LOCAL, EVIL, &[], false).is_some(),
                "{path}"
            );
            assert!(
                rejection(&Method::POST, path, LOCAL, EVIL, &[], true).is_some(),
                "{path}"
            );
        }
        assert!(rejection(&Method::GET, "/ws", LOCAL, EVIL, &[], false).is_some());
        assert!(rejection(&Method::GET, "/api/tasks", LOCAL, EVIL, &[], false).is_some());
    }

    #[test]
    fn non_browser_clients_and_own_pages_pass() {
        assert_eq!(
            rejection(&Method::POST, "/mcp", LOCAL, None, &[], false),
            None
        );
        assert_eq!(
            rejection(&Method::POST, "/mcp", None, None, &[], false),
            None
        );
        let (host, origin) = (
            Some("hq.example.ts.net:8443"),
            Some("https://hq.example.ts.net:8443"),
        );
        assert_eq!(
            rejection(&Method::POST, "/api/tasks", host, origin, &tailnet(), false),
            None
        );
        assert_eq!(
            rejection(&Method::GET, "/ws", host, origin, &tailnet(), false),
            None
        );
    }

    #[test]
    fn rebound_host_is_refused_only_without_a_token() {
        let rebound = Some("rebind.evil.example:5678");
        assert!(rejection(&Method::GET, "/api/tasks", rebound, None, &[], false).is_some());
        assert_eq!(
            rejection(&Method::GET, "/api/tasks", rebound, None, &[], true),
            None
        );
        assert_eq!(
            rejection(&Method::GET, "/health", rebound, None, &[], false),
            None
        );
        assert_eq!(
            rejection(&Method::GET, "/", rebound, None, &[], false),
            None
        );
    }

    #[test]
    fn session_posts_need_the_client_header() {
        let post = |path: &str, header: bool| missing_client_header(&Method::POST, path, header);
        for path in ["send", "adopt", "drive", "goal", "unwatch", "answer"] {
            let full = format!("/api/harness-sessions/hs-1/{path}");
            assert!(post(&full, false), "{path} without the header");
            assert!(!post(&full, true), "{path} with the header");
        }
        for path in [
            "/api/notifications/v1/answer",
            "/api/notifications/v1/action",
            "/api/chat/threads/t-1/reviewed",
        ] {
            assert!(post(path, false), "{path} without the header");
            assert!(!post(path, true), "{path} with the header");
        }
        assert!(
            !post("/api/notifications/v1/read", false),
            "only answering an item is guarded"
        );
        assert!(!missing_client_header(
            &Method::GET,
            "/api/harness-sessions/hs-1",
            false
        ));
        assert!(
            post("/api/setup/provider", false),
            "setup writes a credential"
        );
        assert!(!post("/api/setup/provider", true));
        assert!(
            post("/api/settings/provider-key", false),
            "replacing a model key writes a credential"
        );
        assert!(!post("/api/settings/provider-key", true));
        assert!(!missing_client_header(
            &Method::GET,
            "/api/setup/status",
            false
        ));
        for path in [
            "/api/oauth/requests/r1/approve",
            "/api/oauth/connector/arm",
            "/api/oauth/connector/off",
            "/api/oauth/grants/g1/revoke",
        ] {
            assert!(post(path, false), "{path} without the header");
            assert!(!post(path, true), "{path} with the header");
        }
        assert!(!missing_client_header(
            &Method::GET,
            "/api/oauth/requests/r1",
            false
        ));
        for path in ["/api/auth/device-code", "/api/auth/exchange"] {
            assert!(post(path, false), "{path} without the header");
            assert!(!post(path, true), "{path} with the header");
        }
        assert!(!post("/api/tasks", false), "other routes are unchanged");
    }

    #[test]
    fn the_token_free_exchange_is_still_origin_checked() {
        let path = "/api/auth/exchange";
        assert!(rejection(&Method::POST, path, LOCAL, EVIL, &[], true).is_some());
        let (host, origin) = (
            Some("hq.example.ts.net:8443"),
            Some("https://hq.example.ts.net:8443"),
        );
        assert_eq!(
            rejection(&Method::POST, path, host, origin, &tailnet(), true),
            None
        );
    }

    #[test]
    fn preflight_is_left_to_the_cors_layer() {
        assert_eq!(
            rejection(&Method::OPTIONS, "/api/tasks", LOCAL, EVIL, &[], false),
            None
        );
    }
}
