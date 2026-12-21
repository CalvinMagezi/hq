//! The bridge's side of the hub lease (`hq-lease`, `docs/HUB_LEASE.md`): how a device answers the
//! other voters and how it asks them.
//!
//! The home devices speak the lease to each other over the service protocol: this device runs a
//! loopback listener that answers lease requests from its [`SharedVoter`], offers it to paired peers
//! as the service [`SERVICE`] (and only to the peers named, so a paired phone that is not a hub
//! candidate cannot ask), and reaches the others through [`PeerVoter`]. The edge is the third
//! voter and speaks the same lines on its own protocol (`hq/hub-lease/1`), reached by
//! [`EdgeVoter`] with the edge this device registered with.

use crate::{Bridge, DoorTarget, Services, join::target_from, open_service};
use anyhow::{Context, Result, anyhow};
use hq_db::{Database, bridge as peers, hub_term::DbVoterStore};
use hq_lease::{
    LEASE_ALPN, Reply, Request, SharedVoter,
    driver::{ASK_TIMEOUT, VoterLink},
    wire,
};
use iroh::{EndpointId, endpoint::Connection};
use std::{collections::BTreeSet, future::Future, net::SocketAddr, pin::Pin, sync::Arc};
use tokio::{net::TcpListener, sync::Semaphore, task::JoinHandle};

/// The name the lease is offered under to paired peers.
pub const SERVICE: &str = "hub-lease";
/// Lease streams answered at once.
const MAX_STREAMS: usize = 16;

/// This device's voter, kept in its vault database.
pub fn open_voter(db: &Database) -> std::io::Result<Arc<SharedVoter>> {
    Ok(Arc::new(SharedVoter::open_on_wall_clock(DbVoterStore(
        db.clone(),
    ))?))
}

/// Answers lease requests on a loopback port. Dropping it stops the listener.
pub struct LeaseListener {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl LeaseListener {
    /// Binds an ephemeral loopback port and answers `voter` on it.
    pub async fn serve(voter: Arc<SharedVoter>) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let slots = Arc::new(Semaphore::new(MAX_STREAMS));
        let task = tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let Ok(slot) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let voter = voter.clone();
                tokio::spawn(async move {
                    let (recv, send) = tokio::io::split(tcp);
                    if let Err(e) = wire::serve_stream(&voter, recv, send).await {
                        tracing::debug!("a lease stream was dropped: {e}");
                    }
                    drop(slot);
                });
            }
        });
        Ok(Self { addr, task })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Adds the lease to `services` for exactly `peers`. Any other paired peer finds no such service.
    pub fn offer(&self, services: &mut Services, peers: BTreeSet<EndpointId>) {
        services
            .targets
            .insert(SERVICE.into(), DoorTarget::Tcp(self.addr));
        services.peers.insert(SERVICE.into(), peers);
    }
}

impl Drop for LeaseListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// One connection kept for the next request, replaced when it has closed.
struct Cached(tokio::sync::Mutex<Option<Connection>>);

impl Cached {
    fn new() -> Self {
        Self(tokio::sync::Mutex::new(None))
    }

    async fn get<F, Fut>(&self, dial: F) -> Result<Connection>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Connection>>,
    {
        let mut held = self.0.lock().await;
        if let Some(conn) = held.as_ref().filter(|c| c.close_reason().is_none()) {
            return Ok(conn.clone());
        }
        let conn = dial().await?;
        *held = Some(conn.clone());
        Ok(conn)
    }

    async fn forget(&self) {
        *self.0.lock().await = None;
    }
}

/// A paired peer as a voter, asked over the service protocol.
pub struct PeerVoter {
    bridge: Arc<Bridge>,
    peer: String,
    conn: Cached,
}

impl PeerVoter {
    pub fn new(bridge: Arc<Bridge>, peer: impl Into<String>) -> Self {
        Self {
            bridge,
            peer: peer.into(),
            conn: Cached::new(),
        }
    }

    async fn ask_once(&self, req: &Request) -> Result<Reply> {
        let conn = self
            .conn
            .get(|| self.bridge.connect_service(&self.peer))
            .await?;
        let (send, recv) = open_service(&conn, SERVICE).await?;
        Ok(wire::ask_stream(req, recv, send).await?)
    }
}

impl VoterLink for PeerVoter {
    fn ask<'a>(
        &'a self,
        req: &'a Request,
    ) -> Pin<Box<dyn Future<Output = Option<Reply>> + Send + 'a>> {
        Box::pin(async move {
            match self.ask_once(req).await {
                Ok(reply) => Some(reply),
                Err(e) => {
                    tracing::debug!("the voter {} did not answer: {e:#}", self.peer);
                    self.conn.forget().await;
                    None
                }
            }
        })
    }
}

/// The edge this device registered with, as a voter, asked on `hq/hub-lease/1`.
pub struct EdgeVoter {
    bridge: Arc<Bridge>,
    conn: Cached,
}

impl EdgeVoter {
    pub fn new(bridge: Arc<Bridge>) -> Self {
        Self {
            bridge,
            conn: Cached::new(),
        }
    }

    async fn dial(&self) -> Result<Connection> {
        let db = self.bridge.db().clone();
        let edge = tokio::task::spawn_blocking(move || peers::edge_get(&db))
            .await??
            .ok_or_else(|| anyhow!("this device is not registered with an edge"))?;
        let id: EndpointId = edge
            .id
            .parse()
            .map_err(|_| anyhow!("the registered edge id is not an endpoint id"))?;
        let relays: Vec<String> = edge.relay.into_iter().collect();
        let target = target_from(id, &relays, &[])?;
        tokio::time::timeout(
            ASK_TIMEOUT,
            self.bridge.endpoint().connect(target, LEASE_ALPN),
        )
        .await
        .context("the edge did not answer in time")?
        .context("connecting to the edge")
    }

    async fn ask_once(&self, req: &Request) -> Result<Reply> {
        let conn = self.conn.get(|| self.dial()).await?;
        let (send, recv) = conn.open_bi().await?;
        Ok(wire::ask_stream(req, recv, send).await?)
    }
}

impl VoterLink for EdgeVoter {
    fn ask<'a>(
        &'a self,
        req: &'a Request,
    ) -> Pin<Box<dyn Future<Output = Option<Reply>> + Send + 'a>> {
        Box::pin(async move {
            match self.ask_once(req).await {
                Ok(reply) => Some(reply),
                Err(e) => {
                    tracing::debug!("the edge did not answer the lease: {e:#}");
                    self.conn.forget().await;
                    None
                }
            }
        })
    }
}
