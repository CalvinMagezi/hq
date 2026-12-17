//! Registering this phone with an `hq edge` (`edge_register` on the `hq bridge run` loop): the
//! same registration as `hq bridge register`, driven by the app's pairing screen.
//!
//! The six digits are shown here and typed on the edge machine, so the person at the edge holds
//! the comparison, exactly as in `bridge_control::join`. Nothing is recorded unless the edge
//! accepts them. The protocol: `docs/HQ_MOBILE.md`.

use super::{Control, SHOWN_CHARS, SHOWN_ERROR_CHARS};
use hq_bridge::{JoinResult, Ticket, Tuning, code::printable};
use hq_db::bridge as peers;
use serde_json::{Value, json};
use std::sync::Arc;

impl Control {
    pub(super) fn edge_register(self: &Arc<Self>, link: String, replace: bool) {
        let mut slots = self.slots.lock().unwrap();
        if slots.edge.as_ref().is_some_and(|t| !t.is_finished()) {
            drop(slots);
            return self.emit_now(json!({
                "event": "error", "cmd": "edge_register",
                "message": "a registration is already in progress",
            }));
        }
        slots.edge = Some(tokio::spawn(self.clone().run_edge_register(link, replace)));
    }

    async fn run_edge_register(self: Arc<Self>, link: String, replace: bool) {
        let ticket = match Ticket::parse(&link) {
            Ok(ticket) => ticket,
            Err(e) => return self.edge_failed(format!("{e:#}")).await,
        };
        match peers::edge_get(self.bridge.db()) {
            // A pasted link must not swap the real edge for another one by accident.
            Ok(Some(_)) if !replace => {
                return self
                    .edge_failed("this phone is already registered with an edge".into())
                    .await;
            }
            Ok(_) => {}
            Err(e) => return self.edge_failed(format!("{e:#}")).await,
        }
        let result = self
            .bridge
            .register(&ticket, &Tuning::default(), |sas| {
                // Queued with a wait: without the digits the person at the edge has nothing to
                // compare and the registration times out.
                let events = self.events.clone();
                let digits = json!({"event": "edge_digits", "value": sas});
                tokio::spawn(async move {
                    let _ = events.send(digits).await;
                });
            })
            .await;
        match result {
            Ok(JoinResult::Paired(_)) => self.edge_registered().await,
            Ok(JoinResult::Refused(why)) => self.edge_failed(why).await,
            Ok(JoinResult::Declined { .. }) => {
                self.edge_failed("the edge did not accept the digits".into())
                    .await
            }
            Err(e) => self.edge_failed(format!("{e:#}")).await,
        }
    }

    async fn edge_registered(&self) {
        match peers::edge_get(self.bridge.db()) {
            Ok(Some(edge)) => self.emit(edge_event("edge_registered", &edge)).await,
            Ok(None) => {
                self.edge_failed("the edge accepted but the registration is not recorded".into())
                    .await
            }
            Err(e) => self.edge_failed(format!("{e:#}")).await,
        }
    }

    async fn edge_failed(&self, why: String) {
        self.emit(json!({
            "event": "edge_failed", "why": printable(&why, SHOWN_ERROR_CHARS),
        }))
        .await;
    }

    pub(super) async fn edge_status(&self) {
        match peers::edge_get(self.bridge.db()) {
            Ok(Some(edge)) => self.emit(edge_event("edge_status", &edge)).await,
            Ok(None) => {
                self.emit(json!({"event": "edge_status", "registered": false}))
                    .await
            }
            Err(e) => self.fail("edge_status", format!("{e:#}")).await,
        }
    }

    pub(super) async fn edge_forget(&self) {
        match peers::edge_clear(self.bridge.db()) {
            Ok(changed) => {
                self.emit(json!({"event": "edge_forgotten", "changed": changed}))
                    .await
            }
            Err(e) => self.fail("edge_forget", format!("{e:#}")).await,
        }
    }
}

fn edge_event(name: &str, edge: &peers::EdgeRecord) -> Value {
    json!({
        "event": name, "registered": true, "id": edge.id, "relay": edge.relay,
        "domain": printable(&edge.domain, SHOWN_CHARS),
        "hostname": printable(&edge.hostname, SHOWN_CHARS),
    })
}
