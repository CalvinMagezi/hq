//! Connecting a Copilot seat on the phone (`copilot_signin` on the `hq bridge run` loop): the
//! same one-tap sign-in as `hq copilot signin`, driven by the app's first-run and Settings screens.
//!
//! The phone keeps secrets sealed in its key store, never in a file, so this side signs in and
//! checks the seat, then hands the token to the app on the private pipe (`copilot_given`). The app
//! seals it as `COPILOT_GITHUB_TOKEN` and answers `copilot_saved`; only then is the model written
//! to the config file. A token the app could not seal therefore leaves nothing behind.
//! The protocol: `docs/HQ_MOBILE.md`.

use super::{Control, SHOWN_CHARS};
use hq_bridge::code::printable;
use hq_core::config::HqConfig;
use hq_llm::copilot_signin::{self, Endpoints, Event, Failure, POLL_FLOOR};
use hq_tools::model_control::{
    COPILOT_TOKEN_ENV, LinkPrepared, commit_copilot_link, prepare_copilot_link,
};
use serde_json::json;
use std::{sync::Arc, time::Duration};

/// The longest failure sentence shown: the longest next step is under 300 characters.
const SHOWN_WORDS: usize = 400;

/// The model and address chosen for a seat, until the app says the token is sealed.
pub(super) struct Pending {
    prepared: LinkPrepared,
}

/// Where the sign-in goes and how fast it asks. Real defaults; tests stand in for GitHub.
#[derive(Clone)]
pub struct CopilotSetup {
    /// Replaces the address derived from the `host` the app sent.
    pub endpoints: Option<Endpoints>,
    pub poll_floor: Duration,
}

impl Default for CopilotSetup {
    fn default() -> Self {
        Self {
            endpoints: None,
            poll_floor: POLL_FLOOR,
        }
    }
}

impl Control {
    pub(super) fn copilot_signin(self: &Arc<Self>, host: Option<String>) {
        let mut slots = self.slots.lock().unwrap();
        if slots.copilot.as_ref().is_some_and(|t| !t.is_finished()) {
            drop(slots);
            return self.emit_now(json!({
                "event": "error", "cmd": "copilot_signin",
                "message": "a Copilot sign-in is already in progress",
            }));
        }
        *self.copilot_pending.lock().unwrap() = None;
        slots.copilot = Some(tokio::spawn(self.clone().run_copilot(host)));
    }

    pub(super) fn copilot_cancel(&self) {
        let mut slots = self.slots.lock().unwrap();
        if let Some(task) = slots.copilot.take() {
            task.abort();
        }
        *self.copilot_pending.lock().unwrap() = None;
    }

    async fn run_copilot(self: Arc<Self>, host: Option<String>) {
        let setup = self.provision.copilot.clone();
        let ep = match setup.endpoints.clone() {
            Some(ep) => ep,
            None => match Endpoints::for_host(host.as_deref()) {
                Ok(ep) => ep,
                Err(f) => return self.copilot_failed(f).await,
            },
        };
        let events = self.events.clone();
        let linked = copilot_signin::sign_in(&ep, setup.poll_floor, move |e| {
            let event = match e {
                Event::Code {
                    user_code,
                    verification_uri,
                    expires_in,
                } => json!({
                    "event": "copilot_code", "user_code": user_code,
                    "verification_uri": verification_uri, "expires_in": expires_in,
                }),
                Event::Checking => json!({"event": "copilot_checking"}),
            };
            // Queued with a wait: without the code the person has nothing to type.
            let events = events.clone();
            tokio::spawn(async move {
                let _ = events.send(event).await;
            });
        })
        .await;
        let linked = match linked {
            Ok(linked) => linked,
            Err(f) => return self.copilot_failed(f).await,
        };
        let config = self.provision.config.clone();
        let preference = tokio::task::spawn_blocking(move || {
            HqConfig::load_from_path(&config)
                .map(|c| c.github_copilot.model_preference)
                .unwrap_or_else(|_| hq_core::config::default_copilot_model_preference())
        })
        .await
        .unwrap_or_default();
        let prepared = match prepare_copilot_link(&linked, &preference).await {
            Ok(p) => p,
            Err(f) => return self.copilot_failed(f).await,
        };
        let model = prepared.model.id.clone();
        let host = prepared.host.clone();
        *self.copilot_pending.lock().unwrap() = Some(Pending { prepared });
        // The only event that carries the token. The pipe reaches the app and nothing else, and
        // the app seals it at once without logging it.
        self.emit(json!({
            "event": "copilot_given",
            "credential": COPILOT_TOKEN_ENV,
            "token": linked.token,
            "host": host,
            "model": model,
            "line": printable(&linked.seat.line(), SHOWN_CHARS),
            "plan": linked.seat.plan.word(),
        }))
        .await;
    }

    /// The app sealed the token: the model and address are written to the config file.
    pub(super) async fn copilot_saved(&self) {
        let Some(pending) = self.copilot_pending.lock().unwrap().take() else {
            return self
                .fail("copilot_saved", "no Copilot sign-in is waiting to be saved")
                .await;
        };
        let config = self.provision.config.clone();
        let done =
            tokio::task::spawn_blocking(move || commit_copilot_link(&config, &pending.prepared))
                .await;
        match done {
            Ok(Ok(done)) => {
                self.emit(json!({
                    "event": "copilot_done", "model": done.model,
                    "changed_model": done.changed_model,
                }))
                .await
            }
            Ok(Err(f)) => self.copilot_failed(f).await,
            Err(e) => self.fail("copilot_saved", e).await,
        }
    }

    async fn copilot_failed(&self, f: Failure) {
        self.emit(json!({
            "event": "copilot_failed", "reason": f.word(),
            "message": printable(&f.message(), SHOWN_WORDS),
            "next": printable(&f.next(), SHOWN_WORDS),
        }))
        .await;
    }
}
