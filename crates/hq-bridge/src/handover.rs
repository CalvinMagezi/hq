//! A planned move of HQ from one phone to the other (`docs/plans/hub-follow-and-failover.md`,
//! slice 8). The phone that wants HQ asks the phone that holds it to let go: the holder turns its
//! HQ down, takes a last backup and answers. Only then does the asker fetch that backup and run HQ,
//! so no note written before the move is missing and two phones never run HQ at once.
//!
//! The holder offers [`SERVICE`] to the phones in `bridge.followers`. The ask is one connection
//! that stays open while the holder's app does its part (up to [`ANSWER_TIMEOUT`]) and ends with
//! one line of JSON, a [`Reply`]. What the holder does is not decided here: [`Responder`] is called
//! once per ask, and only one ask runs at a time.

use crate::{Bridge, DoorTarget, Services, open_service};
use anyhow::{Context, Result, bail};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet, future::Future, net::SocketAddr, pin::Pin, sync::Arc, time::Duration,
};
use tokio::{io::AsyncWriteExt, net::TcpListener, sync::Semaphore, task::JoinHandle};

/// The name the handover is offered under to the named peers.
pub const SERVICE: &str = "hub-handover";
/// The wire version of [`Reply`].
pub const VERSION: u16 = 1;
/// The longest the holder takes to answer: a last backup of a big vault is not quick.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(150);
/// The asker gives up a little after the holder would have.
const ASK_TIMEOUT: Duration = Duration::from_secs(165);
const MAX_REPLY_BYTES: usize = 1_024;
const MAX_REASON_CHARS: usize = 200;

/// What the holder says: let go, or not and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub v: u16,
    pub ok: bool,
    /// Plain words for the person, empty when `ok`.
    pub reason: String,
}

impl Reply {
    pub fn done() -> Self {
        Self {
            v: VERSION,
            ok: true,
            reason: String::new(),
        }
    }

    pub fn refused(reason: impl Into<String>) -> Self {
        Self {
            v: VERSION,
            ok: false,
            reason: reason.into().chars().take(MAX_REASON_CHARS).collect(),
        }
    }
}

/// What the holder does when asked. Called once per ask.
pub type Responder = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Reply> + Send>> + Send + Sync>;

/// Answers handover asks on a loopback port. Dropping it stops the listener.
pub struct HandoverListener {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl HandoverListener {
    pub async fn serve(responder: Responder) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let one_at_a_time = Arc::new(Semaphore::new(1));
        let task = tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                let responder = responder.clone();
                let slot = one_at_a_time.clone().try_acquire_owned();
                tokio::spawn(async move {
                    let reply = match slot {
                        Err(_) => Reply::refused("a move is already under way"),
                        Ok(_slot) => tokio::time::timeout(ANSWER_TIMEOUT, responder())
                            .await
                            .unwrap_or_else(|_| Reply::refused("the phone did not finish in time")),
                    };
                    let line = serde_json::to_vec(&reply).unwrap_or_default();
                    let _ = tcp.write_all(&line).await;
                    let _ = tcp.shutdown().await;
                });
            }
        });
        Ok(Self { addr, task })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Adds the service to `services` for exactly `peers`. An empty set adds nothing.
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

impl Drop for HandoverListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Asks the phone `peer` to let go of HQ and waits for its answer.
pub async fn ask(bridge: &Bridge, peer: &str) -> Result<Reply> {
    let ask = async {
        let conn = bridge.connect_service(peer).await?;
        let (_send, mut recv) = open_service(&conn, SERVICE).await.map_err(|e| {
            if e.to_string().contains("no service called") {
                anyhow::anyhow!("that phone has not agreed to hand its HQ over")
            } else {
                e
            }
        })?;
        let body = recv
            .read_to_end(MAX_REPLY_BYTES)
            .await
            .context("reading the answer")?;
        parse(&body)
    };
    tokio::time::timeout(ASK_TIMEOUT, ask)
        .await
        .context("that phone did not answer in time")?
}

/// An answer as the asker accepts it.
pub fn parse(body: &[u8]) -> Result<Reply> {
    let r: Reply = serde_json::from_slice(body).context("not a handover answer")?;
    if r.v != VERSION {
        bail!("handover version {} is not spoken here", r.v);
    }
    if r.reason.chars().count() > MAX_REASON_CHARS || r.reason.chars().any(char::is_control) {
        bail!("the reason is not plain text");
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read_strictly() {
        assert!(parse(br#"{"v":1,"ok":true,"reason":""}"#).is_ok());
        assert!(parse(br#"{"v":1,"ok":false,"reason":"no backup key"}"#).is_ok());
        assert!(parse(br#"{"v":2,"ok":true,"reason":""}"#).is_err());
        assert!(parse(br#"{"v":1,"ok":true,"reason":"","x":1}"#).is_err());
        assert!(parse(b"{\"v\":1,\"ok\":false,\"reason\":\"a\\nb\"}").is_err());
    }

    #[test]
    fn a_long_refusal_is_cut() {
        assert_eq!(Reply::refused("x".repeat(500)).reason.chars().count(), 200);
        assert!(Reply::done().ok);
    }
}
