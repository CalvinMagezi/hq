//! A planned move of HQ between two phones, as `hq bridge run` sees it
//! (`docs/plans/hub-follow-and-failover.md`, slice 8; the service is `hq_bridge::handover`).
//!
//! On the phone that holds HQ, a paired follower's ask becomes the event `handover_asked`. The app
//! turns its HQ down, takes a last backup and answers with the command `handover_ready`; the bridge
//! passes that answer back over the open ask. On the phone that wants HQ, `handover_request`
//! makes the ask and answers `handover_result`.

use super::Control;
use anyhow::{Result, anyhow, bail};
use hq_bridge::{EndpointId, handover};
use hq_db::bridge as peers;
use serde_json::json;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::oneshot;

/// Where the hub's listener (made before the bridge starts) finds the control loop (made after).
/// The bridge carries it: `Bridge::share` when it starts, `Bridge::shared` in the loop.
#[derive(Default)]
pub(crate) struct Hook(Mutex<Option<Weak<Control>>>);

impl Hook {
    fn set(&self, control: Option<&Arc<Control>>) {
        *self.0.lock().unwrap() = control.map(Arc::downgrade);
    }

    fn control(&self) -> Option<Arc<Control>> {
        self.0.lock().unwrap().as_ref().and_then(Weak::upgrade)
    }
}

pub(super) fn register(control: &Arc<Control>) {
    if let Some(hook) = control.bridge.shared::<Hook>() {
        hook.set(Some(control));
    }
}

pub(super) fn unregister(control: &Arc<Control>) {
    if let Some(hook) = control.bridge.shared::<Hook>() {
        hook.set(None);
    }
}

/// What the hub's listener calls for each ask: hand it to the app, or refuse when no app is there.
pub(crate) fn responder(hook: Arc<Hook>) -> handover::Responder {
    Arc::new(move || {
        let hook = hook.clone();
        Box::pin(async move {
            match hook.control() {
                Some(c) => c.handover_asked().await,
                None => handover::Reply::refused("the app on that phone is not listening"),
            }
        })
    })
}

impl Control {
    /// Tells the app it is asked to let go, and waits for its answer.
    async fn handover_asked(&self) -> handover::Reply {
        let (tx, rx) = oneshot::channel();
        if self.slots.lock().unwrap().handover.replace(tx).is_some() {
            // The one before it lost its asker; its answer goes nowhere and this one starts clean.
        }
        self.emit(json!({"event": "handover_asked"})).await;
        match rx.await {
            Ok(reply) => reply,
            Err(_) => handover::Reply::refused("the app on that phone did not answer"),
        }
    }

    /// The app's answer to `handover_asked`.
    pub(super) async fn handover_ready(&self, ok: bool, reason: String) {
        let waiting = self.slots.lock().unwrap().handover.take();
        match waiting {
            Some(tx) => {
                let reply = if ok {
                    handover::Reply::done()
                } else {
                    handover::Reply::refused(reason)
                };
                let _ = tx.send(reply);
            }
            None => {
                self.fail("handover_ready", "nothing is waiting for that")
                    .await
            }
        }
    }

    /// Asks the paired phone `id` to let go of HQ, and says what it answered.
    pub(super) async fn handover_request(&self, id: String) {
        match self.ask_handover(id.trim()).await {
            Ok(reply) => {
                self.emit(json!({
                    "event": "handover_result", "ok": reply.ok, "reason": reply.reason,
                }))
                .await
            }
            Err(e) => self.fail("handover_request", format!("{e:#}")).await,
        }
    }

    async fn ask_handover(&self, id: &str) -> Result<handover::Reply> {
        let peer: EndpointId = id.parse().map_err(|_| anyhow!("that is not a device id"))?;
        let peer = peer.to_string();
        if !peers::is_paired(self.bridge.db(), &peer)? {
            bail!("that device is not paired with this phone");
        }
        handover::ask(&self.bridge, &peer).await
    }
}
