//! The sign-in the window uses on a paired hub, remembered so this computer can say what waits
//! there while the window is closed. A paired hub's web token is not on this machine's disk: the
//! person typed it (or a sign-in code) into the window, and the window sends it with every request.
//! The loopback proxy passes those requests on, so it notes the token in memory when the hub
//! accepted it. It is never written to disk and never logged, and it goes only to the hub's own
//! forward. See `docs/security/DESKTOP.md`, section "Reading HQ from the window".

use axum::http::{HeaderMap, StatusCode, header};
use std::sync::{Arc, Mutex};

/// Shared between the proxy, which learns the token, and the reads that use it.
#[derive(Clone, Default)]
pub struct HubSession(Arc<Mutex<Option<String>>>);

impl std::fmt::Debug for HubSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HubSession(..)")
    }
}

impl HubSession {
    pub fn token(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }

    /// Drops `token` if it is still the one held: the hub refused it.
    pub fn forget(&self, token: &str) {
        let mut held = self.0.lock().unwrap();
        if held.as_deref() == Some(token) {
            *held = None;
        }
    }

    /// The proxy passed on a request to `path` with the headers `sent`, and the hub answered
    /// `answered`. A token is taken only from a request the hub refuses without one, so an
    /// accepted answer shows the token is good. A refusal of the held token, or of a request with
    /// none (the window signed out), forgets it. A refused other token changes nothing.
    pub(crate) fn saw(&self, path: &str, sent: &HeaderMap, answered: StatusCode) {
        if !path.starts_with("/api/") {
            return;
        }
        let token = bearer(sent);
        if answered == StatusCode::UNAUTHORIZED {
            match token {
                Some(token) => self.forget(token),
                None if needs_a_token(path) => *self.0.lock().unwrap() = None,
                None => {}
            }
        } else if answered.is_success()
            && needs_a_token(path)
            && let Some(token) = token
        {
            *self.0.lock().unwrap() = Some(token.to_string());
        }
    }
}

/// Routes HQ never answers without the web token.
fn needs_a_token(path: &str) -> bool {
    path == "/api/ws-ticket"
        || path == "/api/notifications"
        || path.starts_with("/api/notifications/")
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(token: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        h
    }

    #[test]
    fn only_an_accepted_guarded_request_teaches_the_token() {
        let s = HubSession::default();
        s.saw("/api/health", &with("a"), StatusCode::OK);
        s.saw("/assets/x.js", &with("a"), StatusCode::OK);
        s.saw("/api/notifications", &with("a"), StatusCode::UNAUTHORIZED);
        s.saw("/api/notifications", &HeaderMap::new(), StatusCode::OK);
        assert_eq!(s.token(), None);
        s.saw("/api/notifications", &with("a"), StatusCode::OK);
        assert_eq!(s.token().as_deref(), Some("a"));
        s.saw("/api/ws-ticket", &with("b"), StatusCode::OK);
        assert_eq!(s.token().as_deref(), Some("b"));
    }

    #[test]
    fn signing_out_forgets_it_and_a_wrong_token_does_not() {
        let s = HubSession::default();
        s.saw("/api/notifications", &with("a"), StatusCode::OK);
        s.saw("/api/tasks", &with("wrong"), StatusCode::UNAUTHORIZED);
        s.saw(
            "/api/device-exchange",
            &HeaderMap::new(),
            StatusCode::UNAUTHORIZED,
        );
        assert_eq!(s.token().as_deref(), Some("a"));
        s.saw("/api/tasks", &with("a"), StatusCode::UNAUTHORIZED);
        assert_eq!(s.token(), None);
        s.saw("/api/notifications", &with("a"), StatusCode::OK);
        s.saw(
            "/api/notifications",
            &HeaderMap::new(),
            StatusCode::UNAUTHORIZED,
        );
        assert_eq!(s.token(), None);
    }

    #[test]
    fn it_never_prints_the_token() {
        let s = HubSession::default();
        s.saw("/api/notifications", &with("sekrit"), StatusCode::OK);
        assert!(!format!("{s:?}").contains("sekrit"));
    }
}
