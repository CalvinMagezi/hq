//! Private chats behind the app lock, wherever they are read (`docs/plans/one-assistant.md`,
//! Phase 1). Search, the Shelf and the message window already leave them out without an unlock
//! (`app_lock_api.rs`). This module covers the rest:
//!
//! - every `/api/threads/{id}/...` route answers 423 for a Private chat when a PIN is set and the
//!   request carries no live unlock, and never lets a Private chat's answer be cached;
//! - the chat socket withholds a Private chat's frames from a socket that has not been unlocked,
//!   and refuses a message sent into one;
//! - the chat list leaves out a Private chat's last-message preview once a PIN is set, since the
//!   list is kept offline.
//!
//! With no PIN set nothing here changes: there is no way to unlock, and the owner still reads
//! their Private chats as before. Only search leaves them out then.

use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header::CACHE_CONTROL},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::WsState;
use crate::app_lock_api::unlocked;

/// How long a socket trusts its last reading of whether a PIN is set.
const LOCK_SET_FRESH: Duration = Duration::from_secs(5);

/// A Private chat opened while the app is locked: 423, so the app asks for the PIN.
pub(crate) fn locked() -> Response {
    (
        StatusCode::LOCKED,
        Json(serde_json::json!({ "error": "this chat is private: unlock HQ to open it" })),
    )
        .into_response()
}

/// The chat id in `/api/threads/{id}` or `/api/threads/{id}/...`, in `/api/chat/threads/{id}/...`
/// (the "I checked this" action) and in `/api/chat-folders/{id}`; not `search`, which has its own
/// rule. Escapes are read as the router reads them: `%61bc` is the chat `abc`.
pub(crate) fn thread_in_path(path: &str) -> Option<String> {
    let rest = ["/api/threads/", "/api/chat/threads/", "/api/chat-folders/"]
        .iter()
        .find_map(|prefix| path.strip_prefix(prefix))?;
    let id = rest.split('/').next()?;
    (!id.is_empty() && id != "search").then(|| hq_core::text::percent_decode(id))
}

/// `(private, pin set)` for one chat. A failed read counts as both, so an error never opens a chat.
pub(crate) fn private_and_set(state: &WsState, thread_id: &str) -> (bool, bool) {
    state
        .db
        .with_conn(|c| {
            Ok((
                hq_db::chat::thread_is_private(c, thread_id),
                hq_db::app_lock::is_set(c)?,
            ))
        })
        .unwrap_or((true, true))
}

/// Middleware on every route: a Private chat's routes need a live unlock when a PIN is set, and
/// their answers carry `Cache-Control: no-store` so the service worker keeps no offline copy.
pub(crate) async fn private_gate(
    State(state): State<Arc<WsState>>,
    req: Request,
    next: Next,
) -> Response {
    let Some(id) = thread_in_path(req.uri().path()) else {
        return next.run(req).await;
    };
    let (private, set) = private_and_set(&state, &id);
    if !private {
        return next.run(req).await;
    }
    if set && !unlocked(&state, req.headers()) {
        return locked();
    }
    let mut res = next.run(req).await;
    res.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// Whether the chat list must leave out Private chats' previews: always once a PIN is set. The
/// list is kept offline by the service worker, so a preview shown while unlocked would still be
/// on the phone after it locks.
pub(crate) fn hide_private_previews(state: &WsState) -> bool {
    state.db.with_conn(hq_db::app_lock::is_set).unwrap_or(true)
}

/// The parts of a frame the lock goes by. Each is read on its own, so one part of an unexpected
/// type never hides which chat the frame is about.
struct FrameRef {
    kind: Option<String>,
    thread_id: Option<String>,
    private: Option<bool>,
    token: Option<String>,
    client_id: Option<String>,
}

impl FrameRef {
    fn read(frame: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(frame).ok()?;
        let text = |key: &str| v.get(key).and_then(|x| x.as_str()).map(str::to_owned);
        Some(Self {
            kind: text("type"),
            thread_id: text("thread_id"),
            private: v.get("private").and_then(serde_json::Value::as_bool),
            token: text("token"),
            client_id: text("client_id"),
        })
    }
}

/// What to do with a frame a client sent.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Inbound {
    /// Handle it as usual.
    Pass,
    /// It was the socket's unlock (or a lock, with no token); nothing else to do.
    Unlocked,
    /// It acts on a Private chat while this socket is locked.
    Refuse {
        thread_id: String,
        client_id: Option<String>,
    },
}

/// One chat socket's view of the lock: the unlock it was given, which chats it has seen are
/// Private, and whether a PIN is set (read again every few seconds).
#[derive(Default)]
pub(crate) struct SocketLock {
    token: Mutex<Option<String>>,
    private: Mutex<HashMap<String, bool>>,
    set: Mutex<Option<(bool, Instant)>>,
}

impl SocketLock {
    fn is_private(&self, state: &WsState, thread_id: &str) -> bool {
        let mut seen = self.private.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = seen.get(thread_id) {
            return *p;
        }
        let p = state
            .db
            .with_conn(|c| Ok(hq_db::chat::thread_is_private(c, thread_id)))
            .unwrap_or(true);
        seen.insert(thread_id.to_string(), p);
        p
    }

    fn pin_set(&self, state: &WsState, now: Instant) -> bool {
        let mut slot = self.set.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((set, at)) = *slot
            && now.duration_since(at) < LOCK_SET_FRESH
        {
            return set;
        }
        let set = state.db.with_conn(hq_db::app_lock::is_set).unwrap_or(true);
        *slot = Some((set, now));
        set
    }

    fn open(&self, state: &WsState, now: Instant) -> bool {
        let token = self.token.lock().unwrap_or_else(|e| e.into_inner()).clone();
        token.is_some_and(|t| state.unlocks.touch(&t, now))
    }

    /// Whether this socket may see or act on `thread_id` now.
    fn allows(&self, state: &WsState, thread_id: &str, now: Instant) -> bool {
        !self.is_private(state, thread_id) || !self.pin_set(state, now) || self.open(state, now)
    }

    /// Whether `frame` may go to this client. Frames that name no chat always go. A frame saying
    /// a chat turned Private (or not) updates what this socket knows, and goes too.
    pub(crate) fn may_send(&self, state: &WsState, frame: &str) -> bool {
        if !frame.contains("\"thread_id\"") {
            return true;
        }
        let Some(f) = FrameRef::read(frame) else {
            return true;
        };
        let Some(tid) = f.thread_id.filter(|t| !t.is_empty()) else {
            return true;
        };
        if f.kind.as_deref() == Some("thread_private") {
            if let Some(p) = f.private {
                self.private
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(tid, p);
            }
            return true;
        }
        self.allows(state, &tid, Instant::now())
    }

    /// Reads a frame from the client before it is handled: `{"type":"unlock","token":...}` sets
    /// this socket's unlock (no token locks it), and a message, stop, send now or resume for a
    /// Private chat is refused while locked.
    pub(crate) fn inbound(&self, state: &WsState, text: &str) -> Inbound {
        let Some(f) = FrameRef::read(text) else {
            return Inbound::Pass;
        };
        match f.kind.as_deref() {
            Some("unlock") => {
                *self.token.lock().unwrap_or_else(|e| e.into_inner()) =
                    f.token.filter(|t| !t.is_empty());
                Inbound::Unlocked
            }
            Some("chat" | "stop" | "send_now" | "resume") => {
                match f.thread_id.filter(|t| !t.is_empty()) {
                    Some(tid) if !self.allows(state, &tid, Instant::now()) => Inbound::Refuse {
                        thread_id: tid,
                        client_id: f.client_id,
                    },
                    _ => Inbound::Pass,
                }
            }
            _ => Inbound::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_lock_api::UNLOCK_HEADER;

    fn state_with_private() -> (Arc<WsState>, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(WsState::new(dir.keep(), None));
        let (open, secret) = state
            .db
            .with_conn(|c| {
                let open = hq_db::chat::create_thread(c, "Fees", "user", "web")?.thread_id;
                let secret = hq_db::chat::create_thread(c, "Clinic", "user", "web")?.thread_id;
                hq_db::chat::set_thread_private(c, &secret, true)?;
                Ok((open, secret))
            })
            .unwrap();
        (state, open, secret)
    }

    fn set_pin(state: &WsState) {
        state
            .db
            .with_conn(|c| hq_db::app_lock::set_pin(c, "2580", chrono::Utc::now()))
            .unwrap();
    }

    #[test]
    fn the_chat_id_is_read_from_thread_paths_only() {
        for path in [
            "/api/threads/abc/messages",
            "/api/threads/abc",
            "/api/threads/%61bc/messages",
            "/api/chat/threads/abc/reviewed",
            "/api/chat-folders/abc",
            "/api/chat-folders/abc/f1",
        ] {
            assert_eq!(thread_in_path(path).as_deref(), Some("abc"), "{path}");
        }
        assert_eq!(thread_in_path("/api/threads/search"), None);
        assert_eq!(thread_in_path("/api/threads"), None);
        assert_eq!(thread_in_path("/api/threads/"), None);
        assert_eq!(thread_in_path("/api/shelf"), None);
    }

    #[tokio::test]
    async fn a_private_chats_routes_need_an_unlock_once_a_pin_is_set() {
        use tower::ServiceExt;
        let (state, open, secret) = state_with_private();
        let app = crate::router::create_router(state.clone());
        let get = |path: String, unlock: Option<String>| {
            let mut b = axum::http::Request::get(path);
            if let Some(t) = unlock {
                b = b.header(UNLOCK_HEADER, t);
            }
            b.body(axum::body::Body::empty()).unwrap()
        };
        // No PIN: the owner reads a Private chat as before, but no copy is kept.
        let res = app
            .clone()
            .oneshot(get(format!("/api/threads/{secret}/messages"), None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[CACHE_CONTROL], "no-store");

        set_pin(&state);
        let res = app
            .clone()
            .oneshot(get(format!("/api/threads/{secret}/messages"), None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::LOCKED);
        let first = secret.as_bytes()[0];
        let respelled = format!("/api/threads/%{first:02x}{}/messages", &secret[1..]);
        let res = app.clone().oneshot(get(respelled, None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::LOCKED, "the same chat, escaped");
        let res = app
            .clone()
            .oneshot(get(format!("/api/threads/{open}/messages"), None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "other chats are not locked");

        let token = state.unlocks.issue(Instant::now());
        let res = app
            .oneshot(get(format!("/api/threads/{secret}/messages"), Some(token)))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn the_chat_list_leaves_out_a_private_chats_preview_once_a_pin_is_set() {
        use tower::ServiceExt;
        let (state, open, secret) = state_with_private();
        state
            .db
            .with_conn(|c| {
                hq_db::chat::add_message(c, &open, "user", "school fees")?;
                hq_db::chat::add_message(c, &secret, "user", "clinic visit")?;
                Ok(())
            })
            .unwrap();
        let app = crate::router::create_router(state.clone());
        let previews = |app: axum::Router| async move {
            let res = app
                .oneshot(
                    axum::http::Request::get("/api/threads")
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap();
            let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            v["threads"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["last_message_preview"].as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        let before = previews(app.clone()).await;
        assert!(before.iter().any(|p| p.as_deref() == Some("clinic visit")));
        set_pin(&state);
        let after = previews(app).await;
        assert!(after.iter().all(|p| p.as_deref() != Some("clinic visit")));
        assert!(after.iter().any(|p| p.as_deref() == Some("school fees")));
    }

    #[test]
    fn a_locked_socket_gets_no_frames_of_a_private_chat_and_cannot_write_to_one() {
        let (state, open, secret) = state_with_private();
        let sock = SocketLock::default();
        let delta = |t: &str| format!(r#"{{"type":"delta","thread_id":"{t}","text":"x"}}"#);
        // No PIN: everything flows.
        assert!(sock.may_send(&state, &delta(&secret)));

        set_pin(&state);
        let sock = SocketLock::default();
        assert!(sock.may_send(&state, r#"{"type":"tasks:sync"}"#));
        assert!(sock.may_send(&state, &delta(&open)));
        assert!(!sock.may_send(&state, &delta(&secret)));
        let chat =
            format!(r#"{{"type":"chat","thread_id":"{secret}","content":"hi","client_id":"c1"}}"#);
        assert_eq!(
            sock.inbound(&state, &chat),
            Inbound::Refuse {
                thread_id: secret.clone(),
                client_id: Some("c1".into())
            }
        );
        for odd in [r#""private":1"#, r#""token":{}"#, r#""client_id":7"#] {
            let frame = format!(r#"{{"type":"chat","thread_id":"{secret}",{odd}}}"#);
            assert!(
                matches!(sock.inbound(&state, &frame), Inbound::Refuse { .. }),
                "{odd}"
            );
        }
        for kind in ["stop", "send_now", "resume"] {
            let frame = format!(r#"{{"type":"{kind}","thread_id":"{secret}"}}"#);
            assert!(
                matches!(sock.inbound(&state, &frame), Inbound::Refuse { .. }),
                "{kind}"
            );
        }

        let token = state.unlocks.issue(Instant::now());
        assert_eq!(
            sock.inbound(&state, &format!(r#"{{"type":"unlock","token":"{token}"}}"#)),
            Inbound::Unlocked
        );
        assert!(sock.may_send(&state, &delta(&secret)));
        assert_eq!(sock.inbound(&state, &chat), Inbound::Pass);

        // A chat that turns Private while the socket is locked stops flowing at once.
        sock.inbound(&state, r#"{"type":"unlock"}"#);
        assert!(sock.may_send(
            &state,
            &format!(r#"{{"type":"thread_private","thread_id":"{open}","private":true}}"#)
        ));
        assert!(!sock.may_send(&state, &delta(&open)));
    }
}
