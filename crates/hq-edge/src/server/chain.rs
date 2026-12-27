//! A name of the owner's own that lists several devices (`edge.domains`): the visitor goes to the
//! first one that answers, in the order they are listed.
//!
//! A device is passed over when it cannot be reached within `limits.failover_secs`, when it
//! already has all the connections it may have, or when it closes the stream without a byte (it
//! has no certificate for the name yet, no certificate order pending, or no app to serve). The
//! last rule is also what lets each device get its own certificate: the CA's validation is passed
//! along until it reaches the device that asked.

use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use iroh::{EndpointId, endpoint::Connection};
use tokio::{io::AsyncWriteExt, net::TcpStream};

use super::{DeviceState, LOG_PREFIX, Reached, Shared, inc};
use crate::registry::{Registered, device_label};

/// A device that did not answer is dialed again this many `failover_secs` apart, off to the side
/// of visitors.
const PROBE_AFTER_FAILOVERS: u32 = 4;

impl DeviceState {
    /// The device did not answer: it goes after the others until it does. The connection held to
    /// it is put aside, so that the next word from it is a real handshake and not a path that
    /// only looks alive.
    fn mark_down(&self, now: Instant, probe_every: Duration) {
        // A dial in progress holds the lock; it will find out for itself.
        let held: Option<Connection> = self.conn.try_lock().ok().and_then(|mut c| c.take());
        if let Some(held) = held {
            let mut retired = self.retired.lock().unwrap_or_else(|e| e.into_inner());
            retired.push((held, now));
        }
        let mut down = self.down.lock().unwrap_or_else(|e| e.into_inner());
        down.get_or_insert(now + probe_every);
    }

    pub(super) fn mark_up(&self) {
        *self.down.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn is_down(&self) -> bool {
        self.down
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// Whether it is time to dial a device that is down again. Answers yes once per period.
    fn take_probe(&self, now: Instant, probe_every: Duration) -> bool {
        let mut down = self.down.lock().unwrap_or_else(|e| e.into_inner());
        match down.as_mut() {
            Some(due) if *due <= now => {
                *due = now + probe_every;
                true
            }
            _ => false,
        }
    }
}

impl Shared {
    pub(super) async fn forward_to_chain(
        self: &Arc<Self>,
        mut tcp: TcpStream,
        peer: SocketAddr,
        hello: Vec<u8>,
        devices: Vec<Registered>,
    ) {
        let preferred: Option<EndpointId> = devices.first().map(|d| d.id);
        let mut order: Vec<(Registered, Arc<DeviceState>)> = devices
            .into_iter()
            .map(|d| {
                let state = self.device_state(&d.id);
                (d, state)
            })
            .collect();
        let probe_every = self.limits.failover() * PROBE_AFTER_FAILOVERS;
        for (device, state) in &order {
            if state.take_probe(Instant::now(), probe_every) {
                self.probe(device.clone(), state.clone());
            }
        }
        // Stable, so the listed order holds among those that answer and among those that do not.
        order.sort_by_cached_key(|(_, state)| state.is_down());

        for (at, (device, state)) in order.iter().enumerate() {
            let Some(_slot) = state.public.connections.try_enter(peer.ip()) else {
                inc(&self.stats.device_busy);
                continue;
            };
            // Hurry only when somebody else may still answer: a slow link is better than none.
            let others = &order[at + 1..];
            let another_up = others.iter().any(|(_, s)| !s.is_down());
            let hurry = !others.is_empty() && (state.is_down() || another_up);
            let budget = if hurry {
                self.limits.failover()
            } else {
                self.limits.dial_timeout()
            };
            let label = device_label(&device.id);
            let answer = tokio::time::timeout(
                budget,
                self.reach_device(state, &state.public, device, &hello),
            )
            .await;
            let Ok(Ok(reached)) = answer else {
                inc(&self.stats.dial_failed);
                state.mark_down(Instant::now(), probe_every);
                state.note_unreachable(&label);
                continue;
            };
            state.mark_up();
            state.note_reached(&label);
            if reached.first.is_empty() {
                tracing::debug!(device = &label[..LOG_PREFIX], "it closed without an answer");
                continue;
            }
            // Counted before the visitor gets a byte, so whoever reads the figures after an
            // answer sees it.
            if Some(device.id) != preferred {
                inc(&self.stats.failed_over);
            }
            let written =
                tokio::time::timeout(self.limits.dial_timeout(), tcp.write_all(&reached.first))
                    .await;
            if !matches!(written, Ok(Ok(()))) {
                return;
            }
            let Reached { send, recv, .. } = reached;
            self.carry(tcp, send, recv, &state.public, &label, None)
                .await;
            return;
        }
    }

    /// Dials a device that is down, beside whatever visitors are doing, so it gets its place back.
    fn probe(self: &Arc<Self>, device: Registered, state: Arc<DeviceState>) {
        let shared = self.clone();
        tokio::spawn(async move {
            let dialed =
                tokio::time::timeout(shared.limits.dial_timeout(), shared.dial(&state, &device))
                    .await;
            if matches!(dialed, Ok(Ok(_))) && shared.registry.is_registered(&device.id) {
                state.mark_up();
                state.note_reached(&device_label(&device.id));
            }
        });
    }
}
