//! The app lock over HTTP (`docs/plans/one-assistant.md`, Phase 1: app lock and private zones).
//!
//! The owner sets one short PIN. Typing it gives the app an unlock: a random value it sends back in
//! the `X-HQ-Unlock` header. Only a request carrying a live unlock sees Private chats in search,
//! on the Shelf, or opened at a message's place; without one they are left out, so a phone that is
//! lost while signed in does not hand over what the owner kept private. An unlock lives in memory
//! only and ends after [`UNLOCK_IDLE`] without use, when the app locks itself, when the PIN changes,
//! or when HQ restarts.
//!
//! The app's lock screen is the app's own; this module is what makes it more than a curtain.

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use hq_db::app_lock::{self, Check};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::WsState;
use crate::error::ApiError;

/// The header an unlocked app sends.
pub(crate) const UNLOCK_HEADER: &str = "x-hq-unlock";
/// An unlock not used for this long ends. The app locks itself sooner (after [`AWAY_MINUTES`]
/// away); this is the floor for a client that never does.
pub(crate) const UNLOCK_IDLE: Duration = Duration::from_secs(30 * 60);
/// Minutes away before the app asks for the PIN again. Sent to clients so web and Android agree.
pub(crate) const AWAY_MINUTES: u64 = 5;
/// Live unlocks kept at most; the oldest goes first. One person has a handful of devices.
const MAX_UNLOCKS: usize = 16;

/// Live unlocks and when each was last used, and the one open reset challenge
/// (`app_lock_reset.rs`).
#[derive(Default)]
pub(crate) struct Unlocks {
    inner: Mutex<HashMap<String, Instant>>,
    pub(crate) challenge: Mutex<Option<(String, Instant)>>,
}

impl Unlocks {
    pub(crate) fn issue(&self, now: Instant) -> String {
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, used| now.duration_since(*used) < UNLOCK_IDLE);
        while map.len() >= MAX_UNLOCKS {
            let Some(oldest) = map.iter().min_by_key(|(_, t)| **t).map(|(k, _)| k.clone()) else {
                break;
            };
            map.remove(&oldest);
        }
        map.insert(token.clone(), now);
        token
    }

    /// True for a live unlock, which this use keeps alive.
    pub(crate) fn touch(&self, token: &str, now: Instant) -> bool {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match map.get_mut(token) {
            Some(used) if now.duration_since(*used) < UNLOCK_IDLE => {
                *used = now;
                true
            }
            Some(_) => {
                map.remove(token);
                false
            }
            None => false,
        }
    }

    fn revoke(&self, token: &str) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(token);
    }

    pub(crate) fn revoke_all(&self) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Whether this request may see Private chats: it carries a live unlock. Unlocks come only from the
/// PIN and all end when it is removed, so with no PIN set the answer is always no: Private chats
/// are never searched until the owner sets one.
pub(crate) fn unlocked(state: &WsState, headers: &HeaderMap) -> bool {
    let Some(token) = headers
        .get(UNLOCK_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|t| !t.is_empty())
    else {
        return false;
    };
    state.unlocks.touch(token, Instant::now())
}

fn json(status: StatusCode, body: serde_json::Value) -> Response {
    (status, Json(body)).into_response()
}

/// What a refused PIN says. Never 401: the web app reads 401 as "signed out" and wipes itself.
fn refused(check: Check) -> Response {
    match check {
        Check::Wrong {
            wait_secs,
            tries_left,
        } => json(
            StatusCode::FORBIDDEN,
            serde_json::json!({ "error": "wrong PIN", "wait_secs": wait_secs, "tries_left": tries_left }),
        ),
        Check::Waiting { wait_secs } => json(
            StatusCode::TOO_MANY_REQUESTS,
            serde_json::json!({ "error": "wait before trying again", "wait_secs": wait_secs }),
        ),
        Check::NotSet => json(
            StatusCode::CONFLICT,
            serde_json::json!({ "error": "no PIN is set" }),
        ),
        Check::Right => ApiError::internal("a right PIN was refused").into_response(),
    }
}

/// `GET /api/lock`: whether a PIN is set, how long a wait after wrong PINs still runs, whether this
/// app is unlocked, and how many minutes away lock the app again.
pub(crate) async fn lock_status_handler(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
) -> Response {
    let open = unlocked(&state, &headers);
    match state
        .db_blocking(|conn| {
            Ok((
                app_lock::status(conn, chrono::Utc::now())?,
                app_lock::reset_key(conn)?.is_some(),
            ))
        })
        .await
    {
        Ok((s, reset)) => Json(serde_json::json!({
            "set": s.set,
            "wait_secs": s.wait_secs,
            "unlocked": s.set && open,
            "away_minutes": AWAY_MINUTES,
            // A phone holds a key behind its own screen lock that can set a new PIN.
            "reset": s.set && reset,
        }))
        .into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct PinBody {
    #[serde(default)]
    pin: String,
    /// The PIN in use now, to change or remove it.
    #[serde(default)]
    current: String,
    /// With a new PIN: the public half (base64 X.509 `SubjectPublicKeyInfo`, P-256) of a key the
    /// phone keeps behind its own screen lock, so a forgotten PIN can be reset there.
    #[serde(default)]
    reset_key: Option<String>,
}

/// Checks `pin` on a blocking thread (the hash takes a moment on a slow phone).
async fn check(state: &WsState, pin: String) -> anyhow::Result<Check> {
    state
        .db_blocking(move |conn| app_lock::check(conn, &pin, chrono::Utc::now()))
        .await
}

/// `POST /api/lock/unlock` with `{ "pin": "2580" }`: the right PIN returns `{ "unlock": ... }`.
pub(crate) async fn unlock_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<PinBody>,
) -> Response {
    match check(&state, body.pin).await {
        Ok(Check::Right) => Json(serde_json::json!({
            "unlock": state.unlocks.issue(Instant::now()),
            "idle_secs": UNLOCK_IDLE.as_secs(),
        }))
        .into_response(),
        Ok(other) => refused(other),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// `POST /api/lock/lock`: ends this app's unlock (the app locked itself).
pub(crate) async fn lock_handler(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
) -> Response {
    if let Some(token) = headers.get(UNLOCK_HEADER).and_then(|v| v.to_str().ok()) {
        state.unlocks.revoke(token);
    }
    StatusCode::NO_CONTENT.into_response()
}

/// `POST /api/lock/pin` with `{ "pin": "...", "current": "..." }`: sets the PIN, or changes it
/// when `current` is the PIN in use. Every unlock ends, and the caller gets a fresh one.
pub(crate) async fn set_pin_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<PinBody>,
) -> Response {
    if !app_lock::valid_pin(&body.pin) {
        return ApiError::bad_request(format!(
            "a PIN is {} to {} digits",
            app_lock::MIN_PIN_DIGITS,
            app_lock::MAX_PIN_DIGITS
        ))
        .into_response();
    }
    let reset_key = match body.reset_key.as_deref().filter(|k| !k.is_empty()) {
        None => None,
        Some(k) => match crate::app_lock_reset::parse_reset_key(k) {
            Some(der) => Some(der),
            None => {
                return ApiError::bad_request("reset_key must be a base64 P-256 public key")
                    .into_response();
            }
        },
    };
    match state.db_blocking(app_lock::is_set).await {
        Ok(true) => match check(&state, body.current).await {
            Ok(Check::Right) => {}
            Ok(other) => return refused(other),
            Err(e) => return ApiError::internal(e).into_response(),
        },
        Ok(false) => {}
        Err(e) => return ApiError::internal(e).into_response(),
    }
    let pin = body.pin;
    match state
        .db_blocking(move |conn| {
            app_lock::set_pin(conn, &pin, chrono::Utc::now())?;
            if let Some(key) = reset_key {
                app_lock::set_reset_key(conn, &key)?;
            }
            Ok(())
        })
        .await
    {
        Ok(()) => {
            state.unlocks.revoke_all();
            Json(serde_json::json!({
                "unlock": state.unlocks.issue(Instant::now()),
                "idle_secs": UNLOCK_IDLE.as_secs(),
            }))
            .into_response()
        }
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// `POST /api/lock/remove` with `{ "current": "..." }`: turns the lock off. Private chats then
/// leave search entirely, since nothing can unlock them.
pub(crate) async fn remove_pin_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<PinBody>,
) -> Response {
    match check(&state, body.current).await {
        Ok(Check::Right) => {}
        Ok(other) => return refused(other),
        Err(e) => return ApiError::internal(e).into_response(),
    }
    match state.db_blocking(app_lock::clear).await {
        Ok(_) => {
            state.unlocks.revoke_all();
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Arc<WsState> {
        let dir = tempfile::tempdir().unwrap();
        Arc::new(WsState::new(dir.keep(), None))
    }

    async fn body(res: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    fn pin(p: &str) -> Json<PinBody> {
        Json(PinBody {
            pin: p.into(),
            current: String::new(),
            reset_key: None,
        })
    }

    fn with_unlock(token: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(UNLOCK_HEADER, token.parse().unwrap());
        h
    }

    #[test]
    fn an_unlock_ends_after_idle_and_use_keeps_it_alive() {
        let u = Unlocks::default();
        let t0 = Instant::now();
        let token = u.issue(t0);
        assert!(u.touch(&token, t0 + UNLOCK_IDLE / 2));
        assert!(
            u.touch(&token, t0 + UNLOCK_IDLE),
            "the last use moved the clock"
        );
        assert!(!u.touch(&token, t0 + UNLOCK_IDLE * 3));
        assert!(!u.touch("made-up", t0));
        let again = u.issue(t0);
        u.revoke(&again);
        assert!(!u.touch(&again, t0));
    }

    #[test]
    fn old_unlocks_make_room_for_new_ones() {
        let u = Unlocks::default();
        let t0 = Instant::now();
        let first = u.issue(t0);
        for i in 1..=MAX_UNLOCKS as u64 {
            u.issue(t0 + Duration::from_secs(i));
        }
        assert!(!u.touch(&first, t0 + Duration::from_secs(20)));
    }

    #[tokio::test]
    async fn the_pin_unlocks_and_a_wrong_one_is_403_never_401() {
        let state = state();
        let res = unlock_handler(State(state.clone()), pin("2580")).await;
        assert_eq!(res.status(), StatusCode::CONFLICT, "no PIN set yet");

        let res = set_pin_handler(State(state.clone()), pin("2580")).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(body(res).await["unlock"].is_string());

        let res = unlock_handler(State(state.clone()), pin("1111")).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_eq!(body(res).await["tries_left"], 4);

        let res = unlock_handler(State(state.clone()), pin("2580")).await;
        assert_eq!(res.status(), StatusCode::OK);
        let token = body(res).await["unlock"].as_str().unwrap().to_string();
        assert!(unlocked(&state, &with_unlock(&token)));
        assert!(!unlocked(&state, &HeaderMap::new()));

        let json = body(lock_status_handler(State(state.clone()), with_unlock(&token)).await).await;
        assert_eq!(json["set"], true);
        assert_eq!(json["unlocked"], true);

        lock_handler(State(state.clone()), with_unlock(&token)).await;
        assert!(!unlocked(&state, &with_unlock(&token)));
    }

    #[tokio::test]
    async fn changing_or_removing_the_pin_needs_the_current_one_and_ends_every_unlock() {
        let state = state();
        let first = body(set_pin_handler(State(state.clone()), pin("2580")).await).await["unlock"]
            .as_str()
            .unwrap()
            .to_string();
        // Without the current PIN a new one is refused.
        let res = set_pin_handler(State(state.clone()), pin("1357")).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let res = set_pin_handler(
            State(state.clone()),
            Json(PinBody {
                pin: "1357".into(),
                current: "2580".into(),
                reset_key: None,
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            !unlocked(&state, &with_unlock(&first)),
            "a new PIN ends old unlocks"
        );

        let res = remove_pin_handler(
            State(state.clone()),
            Json(PinBody {
                pin: String::new(),
                current: "0000".into(),
                reset_key: None,
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let res = remove_pin_handler(
            State(state.clone()),
            Json(PinBody {
                pin: String::new(),
                current: "1357".into(),
                reset_key: None,
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        let json = body(lock_status_handler(State(state), HeaderMap::new()).await).await;
        assert_eq!(json["set"], false);
    }

    #[tokio::test]
    async fn a_short_pin_is_a_400() {
        let res = set_pin_handler(State(state()), pin("12")).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}
