//! One device telling a paired one which apps it has (`docs/plans/host-state-tools.md`, slice S6).
//!
//! The device being asked lists the asker in `bridge.apps_peers`, a separate list from the one that
//! lets a peer see how the device is: an app list says more about a person. The asker sends one line,
//! `recent` or `installed`, and the answer is one JSON reply from the device's own app, which already
//! dropped banks, wallets and password managers. The bridge carries the bytes and does not read
//! them: the asker parses, cleans and bounds them. Nothing is kept on either side.
//!
//! Unlike the facts report this is asked only when someone asks, never on a rhythm.

use crate::{
    Bridge, Services,
    word::{self, WordDoor},
};
use anyhow::{Result, bail};
use iroh::EndpointId;
use std::{collections::BTreeSet, time::Duration};

/// The name the apps are offered under to the named peers.
pub const SERVICE: &str = "device-apps";
/// The longest answer read.
pub const MAX_BYTES: usize = 16 * 1024;
/// What can be asked for.
pub const KINDS: &[&str] = &["recent", "installed"];
/// How long the asker waits: the device's own app has a few seconds of its own.
const ASK_TIMEOUT: Duration = Duration::from_secs(15);

/// Where the device's answer comes from, asked with the kind wanted. Empty bytes mean "could not
/// say".
pub type AppsSource = word::Source;

/// Answers asks from the paired peers it is offered to, in this process and on no port. Dropping it
/// stops the listener.
pub struct AppsListener(WordDoor);

impl AppsListener {
    pub fn serve(source: AppsSource) -> Self {
        Self(WordDoor::serve(KINDS, MAX_BYTES, source))
    }

    /// Adds the service to `services` for exactly `peers`. An empty set adds nothing.
    pub fn offer(&self, services: &mut Services, peers: BTreeSet<EndpointId>) {
        self.0.offer(SERVICE, services, peers);
    }
}

/// Asks the device `peer` for its `kind` of apps. Fails plainly when it does not list this device
/// for apps or does not answer in time; an empty answer is an error too.
pub async fn fetch_apps(bridge: &Bridge, peer: &str, kind: &str) -> Result<Vec<u8>> {
    if !KINDS.contains(&kind) {
        bail!("apps are asked for as recent or installed");
    }
    let ask = word::Ask {
        service: SERVICE,
        word: kind,
        max_bytes: MAX_BYTES,
        timeout: ASK_TIMEOUT,
        not_agreed: "that device has not agreed to share its apps here",
    };
    word::ask(bridge, peer, ask).await
}
