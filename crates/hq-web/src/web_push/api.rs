//! `/api/notifications/push/*`: a browser turns push on or off, and can ask for a test push.
//! Behind the web token like every `/api` route.

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, header},
};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

use super::encrypt::ReceiverKeys;
use crate::WsState;
use crate::error::ApiError;

const MAX_ENDPOINT_CHARS: usize = 2048;

/// `PushSubscription.toJSON()`, as the browser hands it over.
#[derive(Debug, Deserialize)]
pub(crate) struct SubscribeRequest {
    endpoint: String,
    keys: SubscriptionKeys,
    /// Which pushes this browser wants; absent keeps what is stored (an older client).
    #[serde(default)]
    kinds: Option<Vec<String>>,
    /// Whether a push may carry an item's first line; absent keeps what is stored.
    #[serde(default)]
    details: Option<bool>,
}

/// The kinds a browser may ask for, checked so the stored list holds nothing else.
fn chosen_kinds(kinds: &[String]) -> Result<String, ApiError> {
    use super::PushKind;
    let known = [PushKind::Needs.name(), PushKind::Updates.name()];
    if let Some(bad) = kinds.iter().find(|k| !known.contains(&k.as_str())) {
        return Err(ApiError::bad_request(format!(
            "unknown push kind '{bad}'; use needs or updates"
        )));
    }
    Ok(known
        .into_iter()
        .filter(|k| kinds.iter().any(|c| c == k))
        .collect::<Vec<_>>()
        .join(","))
}

/// The kinds `now` has that `before` did not; all of them for a new subscription.
fn gained_kinds(before: Option<&str>, now: &str) -> Vec<super::PushKind> {
    use super::PushKind;
    let has = |list: &str, k: PushKind| list.split(',').any(|x| x.trim() == k.name());
    [PushKind::Needs, PushKind::Updates]
        .into_iter()
        .filter(|k| has(now, *k) && !before.is_some_and(|b| has(b, *k)))
        .collect()
}

#[derive(Debug, Deserialize)]
struct SubscriptionKeys {
    p256dh: String,
    auth: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct EndpointRequest {
    #[serde(default)]
    endpoint: Option<String>,
}

fn push_on(state: &WsState) -> Result<&super::WebPush, ApiError> {
    state.web_push.as_deref().ok_or_else(|| {
        ApiError::Conflict("push notifications are off on this server (web_push.enabled)".into())
    })
}

/// `GET /api/notifications/push`: whether push is on, and the key a browser subscribes with.
pub(crate) async fn status_handler(
    State(state): State<Arc<WsState>>,
) -> Result<Json<Value>, ApiError> {
    let Some(push) = state.web_push.as_deref() else {
        return Ok(Json(json!({ "enabled": false })));
    };
    let subscriptions = hq_db::push_subscriptions::list(&state.db)
        .map_err(ApiError::internal)?
        .len();
    Ok(Json(json!({
        "enabled": true,
        "public_key": push.public_key(),
        "subscriptions": subscriptions,
    })))
}

/// The signed-in device a request came from, so its subscriptions go when it is signed out.
fn device_id(credential: Option<&axum::Extension<crate::auth::WebCredential>>) -> Option<&str> {
    match credential.map(|axum::Extension(c)| c) {
        Some(crate::auth::WebCredential::Device(id)) => Some(id),
        _ => None,
    }
}

/// `POST /api/notifications/push/subscribe`: saves this browser's subscription.
pub(crate) async fn subscribe_handler(
    State(state): State<Arc<WsState>>,
    credential: Option<axum::Extension<crate::auth::WebCredential>>,
    headers: HeaderMap,
    Json(req): Json<SubscribeRequest>,
) -> Result<Json<Value>, ApiError> {
    let push = push_on(&state)?;
    let endpoint = check_endpoint(&req.endpoint, push)?;
    let p256dh = decode_key(&req.keys.p256dh, "p256dh")?;
    let auth = decode_key(&req.keys.auth, "auth")?;
    ReceiverKeys::new(&p256dh, &auth).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|ua| ua.chars().take(200).collect::<String>());
    let kinds = req.kinds.as_deref().map(chosen_kinds).transpose()?;
    let choice = hq_db::push_subscriptions::Choice {
        kinds: kinds.as_deref(),
        details: req.details,
    };
    let before = hq_db::push_subscriptions::upsert_with(
        &state.db,
        &endpoint,
        &B64.encode(&p256dh),
        &B64.encode(&auth),
        user_agent.as_deref(),
        device_id(credential.as_ref()),
        &choice,
    )
    .map_err(ApiError::internal)?;
    let now = hq_db::push_subscriptions::get(&state.db, &endpoint)
        .map_err(ApiError::internal)?
        .map(|s| s.kinds)
        .unwrap_or_default();
    let gained = gained_kinds(before.as_deref(), &now);
    if !gained.is_empty() {
        // What still waits reaches a browser that turned a kind back on, once.
        let state = state.clone();
        tokio::spawn(async move {
            let Some(push) = state.web_push.as_deref() else {
                return;
            };
            if let Err(e) = push.replay(&state.db, &endpoint, &gained).await {
                tracing::warn!("web push: replay failed: {e:#}");
            }
        });
    }
    Ok(Json(json!({ "subscribed": true, "kinds": now })))
}

/// `POST /api/notifications/push/unsubscribe`: forgets one browser's subscription.
pub(crate) async fn unsubscribe_handler(
    State(state): State<Arc<WsState>>,
    Json(req): Json<EndpointRequest>,
) -> Result<Json<Value>, ApiError> {
    let Some(endpoint) = req.endpoint else {
        return Err(ApiError::bad_request("endpoint is required"));
    };
    let removed =
        hq_db::push_subscriptions::delete(&state.db, &endpoint).map_err(ApiError::internal)?;
    Ok(Json(json!({ "removed": removed })))
}

/// `POST /api/notifications/push/test`: a test push to one subscription, or to all of them.
pub(crate) async fn test_handler(
    State(state): State<Arc<WsState>>,
    Json(req): Json<EndpointRequest>,
) -> Result<Json<Value>, ApiError> {
    let push = push_on(&state)?;
    let payload = serde_json::to_vec(&json!({
        "title": "HQ",
        "body": "Notifications from HQ are on in this browser.",
        "url": "/inbox",
        "tag": "hq-push-test",
    }))
    .map_err(ApiError::internal)?;
    let subs = hq_db::push_subscriptions::list(&state.db).map_err(ApiError::internal)?;
    let targets: Vec<_> = match &req.endpoint {
        Some(ep) => subs.into_iter().filter(|s| &s.endpoint == ep).collect(),
        None => subs,
    };
    if targets.is_empty() {
        return Err(ApiError::NotFound("no matching push subscription".into()));
    }
    let mut results = Vec::new();
    for sub in &targets {
        let outcome = push.send(&state.db, sub, &payload, false).await;
        results.push(match outcome {
            super::PushOutcome::Sent => json!({ "sent": true }),
            super::PushOutcome::Removed => {
                json!({ "sent": false, "error": "the push service no longer knows this subscription; it was removed" })
            }
            super::PushOutcome::Failed(e) | super::PushOutcome::Unreached(e) => json!({ "sent": false, "error": e }),
        });
    }
    let sent = results.iter().filter(|r| r["sent"] == true).count();
    Ok(Json(json!({ "sent": sent, "results": results })))
}

/// The endpoint must be an https URL on a known push service: the server posts to it, so a
/// made-up address would turn this route into a way to reach other machines.
fn check_endpoint(raw: &str, push: &super::WebPush) -> Result<String, ApiError> {
    let raw = raw.trim();
    if raw.chars().count() > MAX_ENDPOINT_CHARS {
        return Err(ApiError::bad_request("endpoint is too long"));
    }
    let url =
        reqwest::Url::parse(raw).map_err(|_| ApiError::bad_request("endpoint is not a URL"))?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err(ApiError::bad_request("endpoint must be a plain https URL"));
    }
    let host = url.host_str().unwrap_or_default();
    if !push.config.push_host_allowed(host) {
        return Err(ApiError::bad_request(format!(
            "{host} is not a known push service; add it to web_push.extra_push_hosts if your browser uses it"
        )));
    }
    Ok(url.to_string())
}

fn decode_key(value: &str, name: &str) -> Result<Vec<u8>, ApiError> {
    // Browsers send base64url without padding; accept padded and standard base64 too.
    let cleaned: String = value
        .trim()
        .trim_end_matches('=')
        .chars()
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            c => c,
        })
        .collect();
    B64.decode(cleaned)
        .map_err(|_| ApiError::bad_request(format!("keys.{name} is not base64url")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    fn app(enabled: bool) -> (axum::Router, Arc<WsState>, tempfile::TempDir) {
        let vault = tempfile::TempDir::new().unwrap();
        let mut state = WsState::new(vault.path().to_path_buf(), None);
        let cfg = hq_core::config::WebPushConfig {
            enabled,
            ..Default::default()
        };
        state.configure_web_push(&cfg).unwrap();
        let state = Arc::new(state);
        (crate::create_router(state.clone()), state, vault)
    }

    fn browser_keys() -> Value {
        let rng = ring::rand::SystemRandom::new();
        let key = ring::agreement::EphemeralPrivateKey::generate(&ring::agreement::ECDH_P256, &rng)
            .unwrap();
        json!({
            "p256dh": B64.encode(key.compute_public_key().unwrap().as_ref()),
            "auth": B64.encode([1u8; 16]),
        })
    }

    async fn call(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[test]
    fn kinds_are_checked_and_a_gain_is_only_what_is_new() {
        use super::super::PushKind;
        assert_eq!(
            chosen_kinds(&["updates".into(), "needs".into()]).unwrap(),
            "needs,updates"
        );
        assert!(chosen_kinds(&["all".into()]).is_err());
        assert_eq!(
            gained_kinds(None, "needs,updates").len(),
            2,
            "a new subscription"
        );
        assert_eq!(
            gained_kinds(Some("updates"), "needs,updates"),
            [PushKind::Needs]
        );
        assert!(gained_kinds(Some("needs,updates"), "needs").is_empty());
    }

    #[tokio::test]
    async fn status_reports_off_and_subscribing_is_refused() {
        let (app, _, _v) = app(false);
        let (status, body) = call(&app, "GET", "/api/notifications/push", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["enabled"], false);
        let sub =
            json!({"endpoint": "https://fcm.googleapis.com/fcm/send/x", "keys": browser_keys()});
        let (status, _) = call(&app, "POST", "/api/notifications/push/subscribe", Some(sub)).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn a_subscription_remembers_the_device_that_saved_it() {
        let vault = tempfile::TempDir::new().unwrap();
        let mut state = WsState::new(vault.path().to_path_buf(), None);
        state.web_auth_token = Some("operator-env-token".into());
        let cfg = hq_core::config::WebPushConfig {
            enabled: true,
            ..Default::default()
        };
        state.configure_web_push(&cfg).unwrap();
        let state = Arc::new(state);
        let app = crate::create_router(state.clone());
        let device = hq_db::web_auth::mint(&state.db, "Signed in with a code", 1, None).unwrap();
        let sub =
            |endpoint: &str| json!({"endpoint": endpoint, "keys": browser_keys()}).to_string();
        for (bearer, endpoint) in [
            (
                device.token.as_str(),
                "https://fcm.googleapis.com/fcm/send/phone",
            ),
            (
                "operator-env-token",
                "https://fcm.googleapis.com/fcm/send/laptop",
            ),
        ] {
            let req = Request::post("/api/notifications/push/subscribe")
                .header("host", "127.0.0.1:5678")
                .header("authorization", format!("Bearer {bearer}"))
                .header("x-hq-client", "web")
                .header("content-type", "application/json")
                .body(Body::from(sub(endpoint)))
                .unwrap();
            assert_eq!(
                app.clone().oneshot(req).await.unwrap().status(),
                StatusCode::OK
            );
        }
        let stored: Vec<(String, Option<String>)> = state
            .db
            .with_conn(|c| {
                let mut s = c.prepare(
                    "SELECT endpoint, device_id FROM push_subscriptions ORDER BY endpoint",
                )?;
                let rows = s
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .unwrap();
        assert_eq!(
            stored,
            vec![
                (
                    "https://fcm.googleapis.com/fcm/send/laptop".to_string(),
                    None
                ),
                (
                    "https://fcm.googleapis.com/fcm/send/phone".to_string(),
                    Some(device.id.clone())
                ),
            ]
        );
    }

    #[tokio::test]
    async fn a_browser_subscribes_and_unsubscribes() {
        let (app, state, _v) = app(true);
        let (_, body) = call(&app, "GET", "/api/notifications/push", None).await;
        assert_eq!(body["enabled"], true);
        assert_eq!(
            B64.decode(body["public_key"].as_str().unwrap())
                .unwrap()
                .len(),
            65
        );

        let endpoint = "https://fcm.googleapis.com/fcm/send/device-1";
        let sub = json!({"endpoint": endpoint, "keys": browser_keys()});
        let (status, _) = call(&app, "POST", "/api/notifications/push/subscribe", Some(sub)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(hq_db::push_subscriptions::list(&state.db).unwrap().len(), 1);
        let (_, body) = call(&app, "GET", "/api/notifications/push", None).await;
        assert_eq!(body["subscriptions"], 1);

        let (status, body) = call(
            &app,
            "POST",
            "/api/notifications/push/unsubscribe",
            Some(json!({"endpoint": endpoint})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["removed"], true);
        assert!(
            hq_db::push_subscriptions::list(&state.db)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn refuses_endpoints_off_known_push_services_and_bad_keys() {
        let (app, state, _v) = app(true);
        for endpoint in [
            "http://fcm.googleapis.com/fcm/send/x",
            "https://127.0.0.1/x",
            "https://metadata.google.internal/computeMetadata",
            "https://user@fcm.googleapis.com/x",
            "not a url",
        ] {
            let sub = json!({"endpoint": endpoint, "keys": browser_keys()});
            let (status, _) =
                call(&app, "POST", "/api/notifications/push/subscribe", Some(sub)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{endpoint}");
        }
        let sub = json!({
            "endpoint": "https://fcm.googleapis.com/fcm/send/x",
            "keys": {"p256dh": B64.encode([4u8; 10]), "auth": B64.encode([1u8; 16])},
        });
        let (status, _) = call(&app, "POST", "/api/notifications/push/subscribe", Some(sub)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            hq_db::push_subscriptions::list(&state.db)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_test_push_needs_a_subscription() {
        let (app, _, _v) = app(true);
        let (status, _) = call(
            &app,
            "POST",
            "/api/notifications/push/test",
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
