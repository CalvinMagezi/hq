//! A paired device switching this phone's hotspot (`docs/POWER_CUTS.md`).
//!
//! The phone being asked lists the asker in `bridge.hotspot_peers`, a list of its own: this one
//! changes something on the phone. The asker sends one line, `on`, `off` or `status`, the phone's
//! own app does it, and the answer is one JSON reply saying how the hotspot stands. Nothing else
//! can be asked.

use crate::{
    Bridge, Services,
    word::{self, WordDoor},
};
use anyhow::{Result, bail};
use iroh::EndpointId;
use std::{collections::BTreeSet, time::Duration};

/// The name the switch is offered under to the named peers.
pub const SERVICE: &str = "hotspot";
/// The longest answer read.
pub const MAX_BYTES: usize = 1024;
/// What can be asked.
pub const VERBS: &[&str] = &["on", "off", "status"];
/// How long the asker waits: Android is given up to twenty seconds to switch.
const ASK_TIMEOUT: Duration = Duration::from_secs(40);

/// Where the phone's answer comes from, asked with the verb.
pub type HotspotSource = word::Source;

/// Answers asks from the paired peers it is offered to. Dropping it stops the listener.
pub struct HotspotListener(WordDoor);

impl HotspotListener {
    pub fn serve(source: HotspotSource) -> Self {
        Self(WordDoor::serve(VERBS, MAX_BYTES, source))
    }

    /// Adds the service to `services` for exactly `peers`. An empty set adds nothing.
    pub fn offer(&self, services: &mut Services, peers: BTreeSet<EndpointId>) {
        self.0.offer(SERVICE, services, peers);
    }
}

/// Asks the phone `peer` to switch its hotspot, or how it stands.
pub async fn ask_hotspot(bridge: &Bridge, peer: &str, verb: &str) -> Result<Vec<u8>> {
    if !VERBS.contains(&verb) {
        bail!("the hotspot is asked for on, off or status");
    }
    let ask = word::Ask {
        service: SERVICE,
        word: verb,
        max_bytes: MAX_BYTES,
        timeout: ASK_TIMEOUT,
        not_agreed: "that device has not agreed to let this one switch its hotspot",
    };
    word::ask(bridge, peer, ask).await
}
