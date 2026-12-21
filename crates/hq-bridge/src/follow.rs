//! Letting a second phone show this phone's HQ (`docs/plans/hub-follow-and-failover.md`).
//!
//! The hub already offers its web app to paired devices as the `web` service. What a follower is
//! missing is the sign-in: the web token. This module hands it over, and only to the peers the
//! owner named. The hub runs a loopback listener that answers every connection with one line of
//! JSON and closes, offers it as the service [`SERVICE`] to exactly those peers (any other paired
//! device is told there is no such service, the same answer as for a service that is not offered),
//! and the follower asks with [`fetch_grant`].
//!
//! The token is read each time it is asked for, so a rotated token reaches the follower on its
//! next ask. It travels only inside the bridge's own encrypted stream and is never written to a
//! log or shown by `Debug`. A follower the owner removes keeps the token it already holds: removing
//! it from the list stops new asks, and turning the token over is what ends the access.

use crate::{Bridge, DoorTarget, Services, open_service};
use anyhow::{Context, Result, bail};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{io::AsyncWriteExt, net::TcpListener, sync::Semaphore, task::JoinHandle};

/// The name the grant is offered under to the named peers.
pub const SERVICE: &str = "hub-follow";
/// The wire version of [`Grant`].
pub const VERSION: u16 = 1;
/// The longest grant a follower reads.
const MAX_GRANT_BYTES: usize = 2_048;
/// Asks answered at once.
const MAX_STREAMS: usize = 4;
/// How long the follower waits for the hub's one line.
const ASK_TIMEOUT: Duration = Duration::from_secs(15);

/// What the hub gives a follower.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub v: u16,
    pub web_token: String,
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grant")
            .field("v", &self.v)
            .field("web_token", &"<hidden>")
            .finish()
    }
}

/// Where the hub's current web token comes from, asked at every request. `None` means the hub has
/// no token to give, and the ask is closed with nothing said.
pub type TokenSource = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// Answers follow asks on a loopback port. Dropping it stops the listener.
pub struct FollowListener {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl FollowListener {
    pub async fn serve(source: TokenSource) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let slots = Arc::new(Semaphore::new(MAX_STREAMS));
        let task = tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                let Ok(slot) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let source = source.clone();
                tokio::spawn(async move {
                    if let Some(token) = source().filter(|t| !t.trim().is_empty()) {
                        let line = serde_json::to_vec(&Grant {
                            v: VERSION,
                            web_token: token,
                        })
                        .unwrap_or_default();
                        let _ = tcp.write_all(&line).await;
                    }
                    let _ = tcp.shutdown().await;
                    drop(slot);
                });
            }
        });
        Ok(Self { addr, task })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Adds the grant to `services` for exactly `peers`. An empty set offers it to nobody, and
    /// nothing is added.
    pub fn offer(&self, services: &mut Services, peers: BTreeSet<EndpointId>) {
        if peers.is_empty() {
            return;
        }
        services
            .targets
            .insert(SERVICE.into(), DoorTarget::Tcp(self.addr));
        services.peers.insert(SERVICE.into(), peers);
    }
}

impl Drop for FollowListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Asks the hub `peer` for the web token. Fails plainly when the hub does not list this device as
/// a follower, has no token, or does not answer.
pub async fn fetch_grant(bridge: &Bridge, peer: &str) -> Result<Grant> {
    let ask = async {
        let conn = bridge.connect_service(peer).await?;
        let (_send, mut recv) = open_service(&conn, SERVICE).await.map_err(|e| {
            if e.to_string().contains("no service called") {
                anyhow::anyhow!("that device has not agreed to show its HQ here yet")
            } else {
                e
            }
        })?;
        let body = recv
            .read_to_end(MAX_GRANT_BYTES)
            .await
            .context("reading the hub's answer")?;
        if body.is_empty() {
            bail!("that device has no sign-in to give");
        }
        parse(&body)
    };
    tokio::time::timeout(ASK_TIMEOUT, ask)
        .await
        .context("the hub did not answer in time")?
}

/// A grant as a follower accepts it: strict, and with a token that is only printable text.
pub fn parse(body: &[u8]) -> Result<Grant> {
    let grant: Grant = serde_json::from_slice(body).context("not a follow answer")?;
    if grant.v != VERSION {
        bail!("follow version {} is not spoken here", grant.v);
    }
    let t = &grant.web_token;
    if t.is_empty() || t.len() > 512 || t.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("the hub's sign-in is not a usable token");
    }
    Ok(grant)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grant_prints_without_its_token() {
        let g = Grant {
            v: 1,
            web_token: "secret-token".into(),
        };
        assert!(!format!("{g:?}").contains("secret-token"));
    }

    #[test]
    fn parse_is_strict() {
        assert!(parse(br#"{"v":1,"web_token":"abc"}"#).is_ok());
        assert!(parse(br#"{"v":2,"web_token":"abc"}"#).is_err());
        assert!(parse(br#"{"v":1,"web_token":""}"#).is_err());
        assert!(parse(br#"{"v":1,"web_token":"a b"}"#).is_err());
        assert!(parse(br#"{"v":1,"web_token":"abc","extra":1}"#).is_err());
        assert!(parse(b"nope").is_err());
        let long = format!(r#"{{"v":1,"web_token":"{}"}}"#, "x".repeat(513));
        assert!(parse(long.as_bytes()).is_err());
    }
}
