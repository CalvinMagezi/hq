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

use axum::http::{HeaderMap, Method, StatusCode, header};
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

/// Whether a `Host` header names this machine itself.
pub(crate) fn is_loopback_authority(authority: &str) -> bool {
    is_loopback_name(&hostname(authority))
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
    fetch: FetchSite,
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
        None if fetch.is_foreign_embed() => Some("cross-origin request refused"),
        _ => None,
    }
}

/// What the browser itself says about where a request came from. Only a browser sends these, and a
/// page cannot set or remove them.
#[derive(Default, Clone, Copy)]
pub(crate) struct FetchSite<'a> {
    /// `Sec-Fetch-Site`: `same-origin`, `same-site`, `cross-site`, or `none` for an address the
    /// person typed.
    site: Option<&'a str>,
    /// `Sec-Fetch-Dest`: `document` is a page the person opened.
    dest: Option<&'a str>,
}

impl<'a> FetchSite<'a> {
    fn of(headers: &'a HeaderMap) -> Self {
        let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
        Self {
            site: text("sec-fetch-site"),
            dest: text("sec-fetch-dest"),
        }
    }

    /// Another site's page asked for this without an `Origin`, as an `<img>` or a script tag does.
    /// Another local port is `same-site` to a browser and is no more this server than any other
    /// page. A link the person followed is their own act, and opens nothing a token guards.
    fn is_foreign_embed(self) -> bool {
        matches!(self.site, Some("cross-site" | "same-site")) && self.dest != Some("document")
    }
}

/// Header every browser request that changes something must carry. A hostile page on another
/// origin cannot set it without a CORS preflight, and the CORS layer does not list it, so the
/// preflight fails. It is a second wall behind [`origin_allowed`].
pub(crate) const CLIENT_HEADER: &str = "x-hq-client";

/// Routes where the header is asked of every caller, a script included: they start or type into an
/// agent, answer for the owner, or hand out a credential. `*` is one path segment and a trailing
/// `/` is everything below.
const ALWAYS_NEEDS_HEADER: &[&str] = &[
    "/api/harness-sessions",
    "/api/harness-sessions/*/send",
    "/api/harness-sessions/*/adopt",
    "/api/harness-sessions/*/stop",
    "/api/harness-sessions/*/resume",
    "/api/harness-sessions/*/rename",
    "/api/harness-sessions/*/archive",
    "/api/harness-sessions/*/goal",
    "/api/harness-sessions/*/unwatch",
    "/api/harness-sessions/*/answer",
    "/api/workbench/",
    "/api/screen/",
    "/api/terminals/",
    "/api/notifications/*/answer",
    "/api/notifications/*/action",
    "/api/talk/*/answer",
    "/api/talk/*/pick",
    "/api/talk/settings",
    "/api/setup/",
    "/api/settings/provider-key",
    "/api/oauth/",
    "/api/auth/",
    "/api/app-keys",
    "/api/app-keys/*",
];

fn matches_route(route: &str, path: &str) -> bool {
    if route.ends_with('/') {
        return path.starts_with(route);
    }
    let (mut want, mut got) = (route.split('/'), path.split('/'));
    loop {
        match (want.next(), got.next()) {
            (None, None) => return true,
            (Some(w), Some(g)) if w == g || (w == "*" && !g.is_empty()) => {}
            _ => return false,
        }
    }
}

/// Whether a request that changes something lacks the client header it needs: any one a browser
/// sent, and any caller's on the routes above.
pub(crate) fn missing_client_header(
    method: &Method,
    path: &str,
    from_browser: bool,
    has_header: bool,
) -> bool {
    let reads = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    if has_header || reads {
        return false;
    }
    (from_browser && path.starts_with("/api/"))
        || ALWAYS_NEEDS_HEADER
            .iter()
            .any(|route| matches_route(route, path))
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
    let fetch = FetchSite::of(request.headers());
    let refused = rejection(
        request.method(),
        request.uri().path(),
        host.as_deref(),
        origin,
        fetch,
        &state.allowed_origins,
        has_token,
    );
    let from_browser = origin.is_some() || fetch.site.is_some();
    let has_client_header = request.headers().contains_key(CLIENT_HEADER);
    let refused = refused.or_else(|| {
        missing_client_header(
            request.method(),
            request.uri().path(),
            from_browser,
            has_client_header,
        )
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

    /// The guard's answer to a request that carries no `Sec-Fetch` headers.
    fn rejection(
        method: &Method,
        path: &str,
        host: Option<&str>,
        origin: Option<&str>,
        allowed: &[String],
        has_web_token: bool,
    ) -> Option<&'static str> {
        let fetch = FetchSite::default();
        super::rejection(method, path, host, origin, fetch, allowed, has_web_token)
    }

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
        let post =
            |path: &str, header: bool| missing_client_header(&Method::POST, path, false, header);
        for path in ["send", "adopt", "goal", "unwatch", "answer"] {
            let full = format!("/api/harness-sessions/hs-1/{path}");
            assert!(post(&full, false), "{path} without the header");
            assert!(!post(&full, true), "{path} with the header");
        }
        for path in [
            "/api/notifications/v1/answer",
            "/api/notifications/v1/action",
            "/api/talk/t1/answer",
            "/api/talk/t1/pick",
            "/api/talk/settings",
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
            true,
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
            true,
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
            true,
            false
        ));
        for path in ["/api/auth/device-code", "/api/auth/exchange"] {
            assert!(post(path, false), "{path} without the header");
            assert!(!post(path, true), "{path} with the header");
        }
        assert!(!post("/api/tasks", false), "a script may call other routes");
        assert!(
            !post("/api/harness-sessions/hs-1/drive/send", false),
            "a pattern matches whole paths"
        );
    }

    /// Every route that changes something, without a list to keep up: a browser's request needs the
    /// header, a script's does not.
    #[test]
    fn a_browser_needs_the_client_header_on_every_change() {
        for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
            for path in [
                "/api/tasks",
                "/api/approvals/approve-low-risk",
                "/api/anything-added-later",
            ] {
                assert!(missing_client_header(&method, path, true, false), "{path}");
                assert!(!missing_client_header(&method, path, true, true), "{path}");
                assert!(
                    !missing_client_header(&method, path, false, false),
                    "{path}"
                );
            }
        }
        assert!(!missing_client_header(
            &Method::GET,
            "/api/tasks",
            true,
            false
        ));
        assert!(
            !missing_client_header(&Method::POST, "/mcp", true, false),
            "/mcp has its own key"
        );
    }

    /// An `<img>` on another page sends no `Origin`, but the browser says where it came from.
    #[test]
    fn another_pages_embed_is_refused_and_the_owners_own_requests_pass() {
        let get = |site: &str, dest: &str| {
            let fetch = FetchSite {
                site: Some(site),
                dest: Some(dest),
            };
            super::rejection(&Method::GET, "/api/tasks", LOCAL, None, fetch, &[], false)
        };
        for site in ["cross-site", "same-site"] {
            for dest in ["image", "script", "iframe", "empty"] {
                assert!(get(site, dest).is_some(), "{site} {dest}");
            }
            assert_eq!(get(site, "document"), None, "a link the owner followed");
        }
        assert_eq!(get("same-origin", "image"), None);
        assert_eq!(get("none", "document"), None);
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
