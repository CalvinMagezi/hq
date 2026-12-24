//! What a sign-out ends besides the credential itself. A request is let in once, when its headers
//! arrive, but some outlive that moment: the chat socket, a live view, a body still being sent.
//! Each holds a [`SignOutWatch`] started before its credential was checked.

use crate::WsState;
use axum::body::{Body, Bytes, HttpBody};
use axum::extract::FromRequestParts;
use futures::StreamExt;
use std::sync::Arc;

/// Knows whether anyone was signed out since the request it belongs to arrived.
#[derive(Clone)]
pub(crate) struct SignOutWatch(tokio::sync::watch::Receiver<u64>);

impl SignOutWatch {
    pub(crate) fn starting_now(state: &WsState) -> Self {
        Self(state.auth_epoch.subscribe())
    }

    /// Whether a sign-out landed since the watch started. A handler that hands out something a
    /// credential could be made from looks after making it.
    pub(crate) fn is_over(&self) -> bool {
        self.0.has_changed().unwrap_or(true)
    }

    /// Resolves at the first sign-out since the watch started, at once if there already was one.
    pub(crate) async fn signed_out(mut self) {
        let _ = self.0.changed().await;
    }

    /// `body`, failing at a sign-out: a request held open by sending its body slowly must not act
    /// for a device that is signed out by the time it is complete.
    pub(crate) fn over_body(&self, body: Body) -> Body {
        if body.is_end_stream() {
            return body;
        }
        let start = Some((body.into_data_stream(), self.clone()));
        Body::from_stream(futures::stream::unfold(start, |open| async move {
            let (mut data, watch) = open?;
            let next: Option<Result<Bytes, axum::BoxError>> = tokio::select! {
                biased;
                () = watch.clone().signed_out() => {
                    return Some((Err("signed out while the request was being sent".into()), None));
                }
                next = data.next() => next.map(|chunk| chunk.map_err(Into::into)),
            };
            next.map(|chunk| (chunk, Some((data, watch))))
        }))
    }
}

impl FromRequestParts<Arc<WsState>> for SignOutWatch {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &Arc<WsState>,
    ) -> Result<Self, Self::Rejection> {
        let started = parts.extensions.get::<Self>().cloned();
        Ok(started.unwrap_or_else(|| Self::starting_now(state)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create_router;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    const TOKEN: &str = "example-web-token";

    fn signed_in() -> (tempfile::TempDir, Arc<WsState>) {
        let vault = tempfile::TempDir::new().unwrap();
        let mut state = WsState::new(vault.path().to_path_buf(), None);
        state.web_auth_token = Some(TOKEN.into());
        (vault, Arc::new(state))
    }

    fn post(path: &str, body: Body) -> Request<Body> {
        Request::post(path)
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .header(crate::origin::CLIENT_HEADER, "test")
            .body(body)
            .unwrap()
    }

    fn kept(state: &WsState, id: &str) -> bool {
        let devices = hq_db::web_auth::list(&state.db, 0).unwrap();
        devices.iter().find(|d| d.id == id).unwrap().keep
    }

    #[tokio::test]
    async fn a_request_still_being_sent_at_a_sign_out_does_nothing() {
        let (_vault, state) = signed_in();
        let app = create_router(state.clone());
        for sign_out in [false, true] {
            let device = hq_db::web_auth::mint_sign_in(
                &state.db,
                "Laptop",
                &hq_db::web_auth::SignIn::default(),
                chrono::Utc::now().timestamp(),
            )
            .unwrap();
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Bytes, axum::BoxError>>();
            let body = Body::from_stream(futures::stream::unfold(rx, |mut rx| async move {
                rx.recv().await.map(|chunk| (chunk, rx))
            }));
            tx.send(Ok(Bytes::from_static(b"{\"keep\":"))).unwrap();
            let path = format!("/api/auth/devices/{}/keep", device.id);
            let answer = tokio::spawn(app.clone().oneshot(post(&path, body)));
            // The first half is taken once the request is past the sign-in check.
            while !tx.is_closed() && state.auth_epoch.receiver_count() == 0 {
                tokio::task::yield_now().await;
            }
            if sign_out {
                state.end_web_sessions();
            }
            let _ = tx.send(Ok(Bytes::from_static(b"true}")));
            drop(tx);
            let status = answer.await.unwrap().unwrap().status();
            assert_eq!(status == StatusCode::OK, !sign_out, "{status}");
            assert_eq!(kept(&state, &device.id), !sign_out);
        }
    }

    #[tokio::test]
    async fn a_watch_started_before_a_sign_out_has_seen_it_and_a_later_one_has_not() {
        let (_vault, state) = signed_in();
        let before = SignOutWatch::starting_now(&state);
        assert!(!before.is_over());
        state.end_web_sessions();
        assert!(before.is_over());
        before.signed_out().await;
        assert!(!SignOutWatch::starting_now(&state).is_over());
    }

    #[tokio::test]
    async fn a_sign_out_voids_the_code_a_device_asked_for() {
        let (_vault, state) = signed_in();
        let (code, _) = state.device_codes.issue(1);
        state.end_web_sessions();
        assert_eq!(
            state.device_codes.redeem(&code, "client", 2, |_| false),
            crate::device_auth::Redeemed::Refused
        );
    }
}
