//! One device telling a paired one which apps it has (`docs/plans/host-state-tools.md`, slice S6).
//!
//! The device being asked lists the asker in `bridge.apps_peers`, a separate list from the one that
//! lets a peer see how the device is: an app list says more about a person. The asker sends one line,
//! `recent` or `installed`, and the answer is one JSON reply from the device's own app, which already
//! dropped banks, wallets and password managers. The bridge carries the bytes and does not read
//! them: the asker parses, cleans and bounds them. Nothing is kept on either side.
//!
//! Unlike the facts report this is asked only when someone asks, never on a rhythm.

use crate::{Bridge, DoorTarget, Services, open_service};
use anyhow::{Context, Result, bail};
use iroh::EndpointId;
use std::{collections::BTreeSet, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Semaphore,
    task::JoinHandle,
};

/// The name the apps are offered under to the named peers.
pub const SERVICE: &str = "device-apps";
/// The longest answer read.
pub const MAX_BYTES: usize = 16 * 1024;
/// What can be asked for.
pub const KINDS: &[&str] = &["recent", "installed"];
/// Asks answered at once.
const MAX_STREAMS: usize = 2;
/// How long the listener waits for the asker's line.
const LINE_TIMEOUT: Duration = Duration::from_secs(3);
/// How long the asker waits: the device's own app has a few seconds of its own.
const ASK_TIMEOUT: Duration = Duration::from_secs(15);

/// Where the device's answer comes from, asked with the kind wanted. Empty bytes mean "could not
/// say".
pub type AppsSource = Arc<dyn Fn(&str) -> Vec<u8> + Send + Sync>;

/// Answers asks on a loopback port. Dropping it stops the listener.
pub struct AppsListener {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

async fn read_kind(tcp: &mut tokio::net::TcpStream) -> Option<&'static str> {
    let mut line = Vec::new();
    let read = async {
        let mut byte = [0u8; 1];
        while line.len() < 16 {
            if tcp.read(&mut byte).await.ok()? == 0 || byte[0] == b'\n' {
                break;
            }
            line.push(byte[0]);
        }
        Some(())
    };
    tokio::time::timeout(LINE_TIMEOUT, read).await.ok()??;
    let want = String::from_utf8(line).ok()?;
    KINDS.iter().find(|k| **k == want.trim()).copied()
}

impl AppsListener {
    pub async fn serve(source: AppsSource) -> std::io::Result<Self> {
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
                    if let Some(kind) = read_kind(&mut tcp).await {
                        let mut body = tokio::task::spawn_blocking(move || source(kind))
                            .await
                            .unwrap_or_default();
                        body.truncate(MAX_BYTES);
                        let _ = tcp.write_all(&body).await;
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

impl Drop for AppsListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Asks the device `peer` for its `kind` of apps. Fails plainly when it does not list this device
/// for apps or does not answer in time; an empty answer is an error too.
pub async fn fetch_apps(bridge: &Bridge, peer: &str, kind: &str) -> Result<Vec<u8>> {
    if !KINDS.contains(&kind) {
        bail!("apps are asked for as recent or installed");
    }
    let ask = async {
        let conn = bridge.connect_service(peer).await?;
        let (mut send, mut recv) = open_service(&conn, SERVICE).await.map_err(|e| {
            if e.to_string().contains("no service called") {
                anyhow::anyhow!("that device has not agreed to share its apps here")
            } else {
                e
            }
        })?;
        send.write_all(format!("{kind}\n").as_bytes())
            .await
            .context("sending the ask")?;
        let body = recv
            .read_to_end(MAX_BYTES)
            .await
            .context("reading the answer")?;
        if body.is_empty() {
            bail!("that device could not say");
        }
        Ok(body)
    };
    tokio::time::timeout(ASK_TIMEOUT, ask)
        .await
        .context("the device did not answer in time")?
}
