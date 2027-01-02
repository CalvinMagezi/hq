//! Named services between paired machines: a paired device opens a stream on [`SVC_ALPN`], names a
//! service in its first bytes, and this machine pipes the stream to the loopback target its own
//! configuration gives that name. The device never says where a stream goes. A forward is the
//! other half: a local port whose connections each become one such stream to a peer's service.
//! Which peer may open the protocol (paired ones, and not the edge) is decided by the gate in
//! `bridge.rs`; the security notes are in `docs/security/PAIRING.md`, section 14.

use crate::bridge::{Dialer, Live, LiveGuard, refusal, refused};
use crate::door::{DEFAULT_MAX_STREAMS, DoorTarget, Local, RECHECK, check_target, connect};
use crate::seen::{SeenClock, note_seen};
use anyhow::{Context, Result, anyhow, bail};
use hq_db::Database;
use iroh::{
    EndpointId,
    endpoint::{Connection, RecvStream, SendStream},
    protocol::{AcceptError, ProtocolHandler},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{net::TcpListener, sync::Semaphore};

/// The protocol paired machines speak for services. Kept apart from `hq/bridge/1` (the echo that
/// `hq bridge ping` uses), so a machine that offers no service does not speak it at all.
pub const SVC_ALPN: &[u8] = b"hq/svc/1";
/// Longest service name. Matches `hq_core::config::MAX_SERVICE_NAME`.
pub const MAX_NAME: usize = 32;
/// The service answered and the stream is now piped to it.
const STATUS_OK: u8 = 0;
/// No service by that name here.
const STATUS_UNKNOWN: u8 = 1;
/// The service is configured but nothing answered on its address.
const STATUS_DOWN: u8 = 2;
/// How long a stream may take to name its service.
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
/// A service stream with no bytes either way for this long is ended. Long, because a terminal
/// somebody left open may say nothing for a while.
const SERVICE_IDLE: Duration = Duration::from_secs(60 * 60);
/// How long dialing a peer may take before a forwarded connection gives up.
const DIAL_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a forward waits after a failed accept before it tries again.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(200);
/// Local connections one forward handles at once; more wait in the listener's backlog.
const MAX_FORWARDED: usize = 256;
/// After a dial failed, connections that were already waiting behind it end at once instead of each
/// dialing for [`DIAL_TIMEOUT`] in turn, which held their local sockets open for N times as long.
const DIAL_FAILURE_MEMO: Duration = Duration::from_secs(5);
/// How long a kept connection may stay completely silent after a request before a new one is dialed
/// beside it. A peer that was killed, or left by another network, looks connected until the transport
/// gives up on it (15 to 30 s), and until then every request on it fails. A live path answers with at
/// least an acknowledgement well inside this, on a slow mobile link too.
const KEPT_SILENCE: Duration = Duration::from_secs(3);

/// Lowercase letters, digits and `-`, 1 to [`MAX_NAME`] bytes.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The services this machine offers its paired peers, by name.
#[derive(Debug, Clone)]
pub struct Services {
    pub targets: BTreeMap<String, DoorTarget>,
    /// Services only some paired peers may open, by name. A service missing here admits every
    /// paired peer.
    pub peers: BTreeMap<String, BTreeSet<EndpointId>>,
    /// Services only hubs may open: a peer pairing set up as this machine's hub (a `hub` row in
    /// `bridge_setup`, read at every stream so a revoke or a new hub counts at once), or one of
    /// the ids listed (the peers of configured forwards to a hub's `web`).
    pub hubs_only: BTreeMap<String, BTreeSet<EndpointId>>,
    /// Services that can be turned off and on while the bridge runs. Off, a service is refused
    /// as if it did not exist and its open streams end.
    pub switches: BTreeMap<String, ServiceSwitch>,
    /// Streams piped at once, over all peers.
    pub max_streams: usize,
}

/// Turns one service off and on while the bridge runs.
#[derive(Debug, Clone)]
pub struct ServiceSwitch(Arc<tokio::sync::watch::Sender<bool>>);

impl ServiceSwitch {
    pub fn new(on: bool) -> Self {
        Self(Arc::new(tokio::sync::watch::Sender::new(on)))
    }

    pub fn set(&self, on: bool) {
        self.0.send_replace(on);
    }

    pub fn is_on(&self) -> bool {
        *self.0.borrow()
    }

    /// Resolves once the switch is off.
    async fn turned_off(&self) {
        let mut rx = self.0.subscribe();
        let _ = rx.wait_for(|on| !on).await;
    }
}

impl Services {
    pub fn new(targets: BTreeMap<String, DoorTarget>) -> Self {
        Self {
            targets,
            peers: BTreeMap::new(),
            hubs_only: BTreeMap::new(),
            switches: BTreeMap::new(),
            max_streams: DEFAULT_MAX_STREAMS,
        }
    }

    /// The target `peer` may reach by `name`. A service it may not open, or one switched off,
    /// looks the same as one that does not exist, so a peer learns nothing about the others.
    fn target_for(&self, name: &str, peer: &EndpointId, db: &Database) -> Option<&DoorTarget> {
        let listed = self.peers.get(name).is_none_or(|ids| ids.contains(peer));
        let hub = self
            .hubs_only
            .get(name)
            .is_none_or(|also| also.contains(peer) || is_hub(db, peer));
        let on = self.switches.get(name).is_none_or(ServiceSwitch::is_on);
        (listed && hub && on)
            .then(|| self.targets.get(name))
            .flatten()
    }

    pub fn validate(&self) -> Result<()> {
        if self.targets.is_empty() {
            bail!("no services to offer");
        }
        for (name, target) in &self.targets {
            if !valid_name(name) {
                bail!("{name:?} is not a service name");
            }
            check_target(target, &format!("service {name}"))?;
        }
        let gated = self.hubs_only.keys().chain(self.switches.keys());
        if let Some(name) = gated.into_iter().find(|n| !self.targets.contains_key(*n)) {
            bail!("{name:?} is gated but not offered");
        }
        for (name, ids) in &self.peers {
            if !self.targets.contains_key(name) {
                bail!("peers are listed for {name:?}, which is not offered");
            }
            if ids.is_empty() {
                bail!("service {name} lists no peers");
            }
        }
        if self.max_streams == 0 || self.max_streams > Semaphore::MAX_PERMITS {
            bail!(
                "the service stream cap must be between 1 and {}",
                Semaphore::MAX_PERMITS
            );
        }
        Ok(())
    }
}

/// The service protocol's connection handler.
#[derive(Clone)]
pub(crate) struct ServiceProtocol {
    pub db: Database,
    pub live: Arc<Live>,
    pub services: Arc<Services>,
    pub permits: Arc<Semaphore>,
    /// Streams dropped because the cap was full.
    pub over_cap: Arc<AtomicU64>,
    pub revoker: crate::bridge::Revoker,
}

impl std::fmt::Debug for ServiceProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ServiceProtocol")
    }
}

impl ProtocolHandler for ServiceProtocol {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let id: EndpointId = conn.remote_id();
        // Register first, then read the list: a revoke in between is seen by one or the other.
        let token = self.live.register(id, conn.weak_handle());
        let _guard = LiveGuard::new(self.live.clone(), id, token);
        if refused(&self.db, &conn, id).await {
            return Ok(());
        }
        let mut check = tokio::time::interval_at(tokio::time::Instant::now() + RECHECK, RECHECK);
        // The gate noted the open; a forward left open for days is noted again every minute.
        let mut clock = SeenClock::new();
        loop {
            tokio::select! {
                stream = conn.accept_bi() => {
                    let Ok((send, recv)) = stream else { break };
                    if refused(&self.db, &conn, id).await {
                        break;
                    }
                    let Ok(permit) = self.permits.clone().try_acquire_owned() else {
                        self.over_cap.fetch_add(1, Ordering::SeqCst);
                        continue;
                    };
                    let services = self.services.clone();
                    let db = self.db.clone();
                    tokio::spawn(async move {
                        serve_stream(send, recv, &services, &id, &db).await;
                        drop(permit);
                    });
                }
                // A revoke made in another process (the CLI) reaches open streams here.
                _ = check.tick() => {
                    if refused(&self.db, &conn, id).await {
                        break;
                    }
                    if clock.due(std::time::Instant::now()) {
                        note_seen(&self.db, id);
                    }
                }
            }
        }
        self.revoker
            .connection_ended(&id, conn.close_reason().as_ref(), SVC_ALPN)
            .await;
        Ok(())
    }
}

/// Reads the service name, answers with one status byte, and pipes on success.
async fn serve_stream(
    mut send: SendStream,
    mut recv: RecvStream,
    services: &Services,
    peer: &EndpointId,
    db: &Database,
) {
    let Ok(Ok(name)) = tokio::time::timeout(HEADER_TIMEOUT, read_name(&mut recv)).await else {
        return;
    };
    let Some(target) = services.target_for(&name, peer, db) else {
        let _ = send.write_all(&[STATUS_UNKNOWN]).await;
        let _ = send.finish();
        return;
    };
    let Some(local) = connect(target).await else {
        let _ = send.write_all(&[STATUS_DOWN]).await;
        let _ = send.finish();
        return;
    };
    if send.write_all(&[STATUS_OK]).await.is_err() {
        return;
    }
    match services.switches.get(&name) {
        // Dropping the pipe resets both directions, as a revoke would.
        Some(switch) => tokio::select! {
            _ = local.pipe(send, recv, SERVICE_IDLE) => {}
            _ = switch.turned_off() => {}
        },
        None => local.pipe(send, recv, SERVICE_IDLE).await,
    }
}

/// Whether pairing set `peer` up as this machine's hub. An unreadable database admits no one.
fn is_hub(db: &Database, peer: &EndpointId) -> bool {
    hq_db::bridge_setup::get(db, &peer.to_string())
        .ok()
        .flatten()
        .is_some_and(|s| s.is_hub())
}

async fn read_name(recv: &mut RecvStream) -> Result<String> {
    let mut len = [0u8; 1];
    recv.read_exact(&mut len).await?;
    let len = usize::from(len[0]);
    if len == 0 || len > MAX_NAME {
        bail!("bad service name length");
    }
    let mut name = vec![0u8; len];
    recv.read_exact(&mut name).await?;
    let name = String::from_utf8(name)?;
    if !valid_name(&name) {
        bail!("bad service name");
    }
    Ok(name)
}

/// Opens a stream to `service` on the peer behind `conn` and waits for its answer.
pub async fn open_service(conn: &Connection, service: &str) -> Result<(SendStream, RecvStream)> {
    if !valid_name(service) {
        bail!("{service:?} is not a service name");
    }
    let (mut send, mut recv) = conn.open_bi().await?;
    let mut header = vec![service.len() as u8];
    header.extend_from_slice(service.as_bytes());
    send.write_all(&header).await?;
    let mut status = [0u8; 1];
    tokio::time::timeout(HEADER_TIMEOUT, recv.read_exact(&mut status))
        .await
        .context("the peer did not answer")??;
    match status[0] {
        STATUS_OK => Ok((send, recv)),
        STATUS_UNKNOWN => Err(anyhow!("the peer offers no service called {service}")),
        STATUS_DOWN => Err(anyhow!("the peer's {service} service is not answering")),
        other => Err(anyhow!(
            "the peer answered {other}, which this version does not know"
        )),
    }
}

/// Where a forward takes its local connections: a loopback port, which any local process can open,
/// or a unix socket in a private directory, which only this user's processes can.
pub enum ForwardListener {
    Tcp(TcpListener),
    #[cfg(unix)]
    Unix(tokio::net::UnixListener),
}

impl From<TcpListener> for ForwardListener {
    fn from(listener: TcpListener) -> Self {
        Self::Tcp(listener)
    }
}

#[cfg(unix)]
impl From<tokio::net::UnixListener> for ForwardListener {
    fn from(listener: tokio::net::UnixListener) -> Self {
        Self::Unix(listener)
    }
}

impl ForwardListener {
    /// The next local connection, or `None` for one to drop.
    async fn accept(&self) -> std::io::Result<Option<Local>> {
        match self {
            Self::Tcp(listener) => {
                let (tcp, from) = listener.accept().await?;
                // Bound to loopback, so another address is a surprise and is dropped.
                if !from.ip().is_loopback() {
                    return Ok(None);
                }
                let _ = tcp.set_nodelay(true);
                Ok(Some(Local::Tcp(tcp)))
            }
            #[cfg(unix)]
            Self::Unix(listener) => Ok(Some(Local::Unix(listener.accept().await?.0))),
        }
    }
}

/// The one connection a forward keeps to its peer, and whether the peer was last found
/// unreachable.
#[derive(Default)]
struct Link {
    conn: tokio::sync::Mutex<Option<Connection>>,
    /// A fail-fast forward gave up on the peer; a background try that reaches it clears this.
    down: AtomicBool,
    /// A background try is running.
    retrying: AtomicBool,
    /// When the kept connection was dialed: a direct-only forward gives a connection this young
    /// time to leave the relay, for every request that reaches it, not only the one that dialed.
    dialed_at: std::sync::Mutex<Option<tokio::time::Instant>>,
    /// When the last dial failed; cleared when one succeeds.
    dial_failed_at: std::sync::Mutex<Option<tokio::time::Instant>>,
    /// Requests failing now, so the log says it once.
    outage: std::sync::Mutex<Option<Outage>>,
    /// When the peer was last reached: a request got through, or a probe saw the connection open.
    heard_at: std::sync::Mutex<Option<tokio::time::Instant>>,
}

/// How a forward reaches its peer at this moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkNow {
    /// The kept connection goes straight to the peer.
    pub direct: bool,
    /// The host name of the relay the connection goes through, when it does.
    pub relay: Option<String>,
    /// The connection's own estimate of one round trip. `None` while there is no open connection.
    pub rtt_ms: Option<u64>,
    /// Seconds since the peer was last reached, by a request or an open connection. `None` before the first time.
    pub heard_secs: Option<u64>,
}

/// A look at the one connection a forward keeps. Hand a clone to [`run_forward_probed`].
#[derive(Clone, Default)]
pub struct LinkProbe(Arc<Link>);

impl LinkProbe {
    /// Never waits: while a dial holds the connection there is no path to tell.
    pub fn now(&self) -> LinkNow {
        let heard_secs = self
            .0
            .heard_at
            .lock()
            .unwrap()
            .map(|at| at.elapsed().as_secs());
        let mut now = LinkNow {
            heard_secs,
            ..Default::default()
        };
        let Ok(slot) = self.0.conn.try_lock() else {
            return now;
        };
        let Some(conn) = slot.as_ref().filter(|c| c.close_reason().is_none()) else {
            return now;
        };
        let paths = conn.paths();
        let Some(path) = paths.iter().find(|p| p.is_selected()) else {
            return now;
        };
        match path.remote_addr() {
            iroh::TransportAddr::Ip(_) => now.direct = true,
            iroh::TransportAddr::Relay(url) => now.relay = url.host_str().map(str::to_string),
            _ => return now,
        }
        now.rtt_ms = Some(u64::try_from(path.rtt().as_millis()).unwrap_or(u64::MAX));
        // A stream held open for an hour opens no new one, so an open path counts as reaching the peer.
        self.0.heard();
        now.heard_secs = Some(0);
        now
    }
}

/// A run of failed requests. An app that shows the peer asks many times a minute while it is away,
/// and a line for each buried everything else in the log.
struct Outage {
    since: std::time::Instant,
    failed: u64,
}

impl Link {
    fn heard(&self) {
        *self.heard_at.lock().unwrap() = Some(tokio::time::Instant::now());
    }

    fn dialed(&self) {
        *self.dialed_at.lock().unwrap() = Some(tokio::time::Instant::now());
        *self.dial_failed_at.lock().unwrap() = None;
    }

    fn dial_failed(&self) {
        *self.dial_failed_at.lock().unwrap() = Some(tokio::time::Instant::now());
    }

    fn dial_failed_lately(&self) -> bool {
        self.dial_failed_at
            .lock()
            .unwrap()
            .is_some_and(|at| at.elapsed() < DIAL_FAILURE_MEMO)
    }

    /// A request failed. True for the first of a run, which is the one worth a line.
    fn request_failed(&self) -> bool {
        let mut outage = self.outage.lock().unwrap();
        let first = outage.is_none();
        outage
            .get_or_insert_with(|| Outage {
                since: std::time::Instant::now(),
                failed: 0,
            })
            .failed += 1;
        first
    }

    /// A request got through. After a run of failures: how long it lasted and how many there were.
    fn request_passed(&self) -> Option<(Duration, u64)> {
        let ended = self.outage.lock().unwrap().take()?;
        Some((ended.since.elapsed(), ended.failed))
    }

    /// How much of [`DIRECT_WAIT`] the kept connection has left.
    fn direct_grace(&self) -> Duration {
        self.dialed_at
            .lock()
            .unwrap()
            .map(|at| DIRECT_WAIT.saturating_sub(at.elapsed()))
            .unwrap_or_default()
    }
}

/// How a forward treats a peer that is slow, away or only behind a relay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForwardOptions {
    /// A peer that does not answer within this is marked unreachable, and while it is,
    /// connections end at once, so a caller with a fallback (the backend chain) moves on.
    pub fail_fast: Option<Duration>,
    /// Use the peer only over a direct path: while only a relay reaches it, connections end at
    /// once.
    pub direct_only: bool,
}

/// Serves `listener` for as long as the task lives: each connection becomes one stream to
/// `service` on `peer`. One connection to the peer is kept and opened again when it breaks.
pub async fn run_forward(
    dialer: Dialer,
    peer: String,
    service: String,
    listener: impl Into<ForwardListener>,
    options: ForwardOptions,
) {
    let probe = LinkProbe::default();
    run_forward_probed(dialer, peer, service, listener, options, probe).await;
}

/// [`run_forward`], with a probe that tells how the peer is being reached while it runs.
pub async fn run_forward_probed(
    dialer: Dialer,
    peer: String,
    service: String,
    listener: impl Into<ForwardListener>,
    options: ForwardOptions,
    probe: LinkProbe,
) {
    let listener = listener.into();
    let link = probe.0;
    let permits = Arc::new(Semaphore::new(MAX_FORWARDED));
    loop {
        let Ok(permit) = permits.clone().acquire_owned().await else {
            return;
        };
        let local = match listener.accept().await {
            Ok(Some(local)) => local,
            Ok(None) => continue,
            Err(e) => {
                tracing::warn!("bridge forward: accept failed: {e}");
                tokio::time::sleep(ACCEPT_BACKOFF).await;
                continue;
            }
        };
        let (dialer, peer, service, link) =
            (dialer.clone(), peer.clone(), service.clone(), link.clone());
        tokio::spawn(async move {
            match open_stream(&dialer, &peer, &service, &link, options).await {
                Ok((send, recv)) => {
                    link.heard();
                    if let Some((lasted, failed)) = link.request_passed() {
                        let secs = lasted.as_secs();
                        tracing::info!(%service, failed, secs, "bridge forward: working again");
                    }
                    local.pipe(send, recv, SERVICE_IDLE).await
                }
                // Expected while the peer is away or on a relay, and as often as the caller asks:
                // not a warning.
                Err(e) if e.is::<Unreachable>() || e.is::<NotDirect>() => {
                    tracing::debug!(%service, "bridge forward: {e}")
                }
                Err(e) if link.request_failed() => {
                    tracing::warn!(%service, "bridge forward: {e:#} (said once until it works again)")
                }
                Err(e) => tracing::debug!(%service, "bridge forward: {e:#}"),
            }
            drop(permit);
        });
    }
}

/// The stream for one local connection. Without `fail_fast` it waits as long as a dial may take.
async fn open_stream(
    dialer: &Dialer,
    peer: &str,
    service: &str,
    link: &Arc<Link>,
    options: ForwardOptions,
) -> Result<(SendStream, RecvStream)> {
    let direct = options.direct_only;
    let Some(limit) = options.fail_fast else {
        return stream_to(dialer, peer, service, link, direct).await;
    };
    if link.down.load(Ordering::SeqCst) {
        retry_in_background(dialer, peer, service, link, direct);
        return Err(Unreachable.into());
    }
    // A direct-only forward may also spend its grace on a new connection leaving the relay.
    let budget = if direct { limit + DIRECT_WAIT } else { limit };
    let outcome =
        tokio::time::timeout(budget, stream_to(dialer, peer, service, link, direct)).await;
    match outcome {
        Ok(Ok(stream)) => return Ok(stream),
        // The peer answered; it is only on the wrong path, which may change on the next request.
        Ok(Err(e)) if e.is::<NotDirect>() => return Err(e),
        _ => {}
    }
    // Only marked: other connections may be streaming over the kept connection, so closing it is
    // left to the background try, which alone uses it while the mark is set.
    link.down.store(true, Ordering::SeqCst);
    retry_in_background(dialer, peer, service, link, direct);
    match outcome {
        Ok(Err(e)) => Err(e),
        _ => Err(anyhow!("{peer} did not answer within {limit:?}")),
    }
}

/// A fail-fast forward ended a connection because its peer is marked unreachable.
#[derive(Debug)]
struct Unreachable;

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the peer is unreachable; trying it again in the background")
    }
}

impl std::error::Error for Unreachable {}

/// A direct-only forward ended a connection because only a relay reaches the peer.
#[derive(Debug)]
struct NotDirect;

impl std::fmt::Display for NotDirect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the peer is reachable only through a relay, and this forward is direct-only")
    }
}

impl std::error::Error for NotDirect {}

/// How long a freshly dialed connection may take to find a direct path before a direct-only
/// forward gives up on it. Dials usually start on the relay and move once a hole is punched.
const DIRECT_WAIT: Duration = Duration::from_secs(2);
const DIRECT_POLL: Duration = Duration::from_millis(100);

fn is_direct(conn: &Connection) -> bool {
    crate::bridge::path_kind(conn) == "direct"
}

/// Whether `conn` is on a direct path, waiting up to `grace` for it to get there.
async fn reaches_directly(conn: &Connection, grace: Duration) -> bool {
    if is_direct(conn) || grace.is_zero() {
        return is_direct(conn);
    }
    let deadline = tokio::time::Instant::now() + grace;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(DIRECT_POLL).await;
        if is_direct(conn) {
            return true;
        }
    }
    false
}

/// The kept connection's id, if there is one.
async fn kept_id(link: &Link) -> Option<usize> {
    link.conn.lock().await.as_ref().map(Connection::stable_id)
}

/// Tries the peer's service once in the background, one try at a time, and clears the
/// unreachable mark when it answers. Tries start only when a local connection asks, so a phone
/// with nothing to send does not keep dialing.
fn retry_in_background(
    dialer: &Dialer,
    peer: &str,
    service: &str,
    link: &Arc<Link>,
    direct_only: bool,
) {
    if link.retrying.swap(true, Ordering::SeqCst) {
        return;
    }
    let (dialer, peer, service, link) = (
        dialer.clone(),
        peer.to_string(),
        service.to_string(),
        link.clone(),
    );
    tokio::spawn(async move {
        let tried = kept_id(&link).await;
        // The stream only proves the service answers; dropping it ends it on the far side.
        let answered = match stream_to(&dialer, &peer, &service, &link, direct_only).await {
            Ok(_) => true,
            Err(e) => e.is::<NotDirect>(),
        };
        if answered {
            link.down.store(false, Ordering::SeqCst);
        } else {
            // A kept connection that did not answer (a closed lid looks open) is not tried again:
            // the next try dials afresh. Only that one is closed, never a newer one.
            let mut slot = link.conn.lock().await;
            if tried.is_some()
                && slot.as_ref().map(Connection::stable_id) == tried
                && let Some(conn) = slot.take()
            {
                conn.close(0u32.into(), b"unanswered");
            }
        }
        link.retrying.store(false, Ordering::SeqCst);
    });
}

/// One dial to the peer, remembered when it fails. A "revoked" refusal is heard by the dialer, which
/// revokes on this side.
async fn dial(dialer: &Dialer, peer: &str, link: &Link) -> Result<Connection> {
    let outcome = tokio::time::timeout(DIAL_TIMEOUT, dialer.connect_service(peer)).await;
    match outcome {
        Ok(Ok(conn)) => {
            link.dialed();
            Ok(conn)
        }
        Ok(Err(e)) => {
            link.dial_failed();
            Err(e)
        }
        Err(_) => {
            link.dial_failed();
            Err(anyhow!("the peer did not answer in time"))
        }
    }
}

/// A stream to the peer's service on the kept connection, dialing again when that connection is
/// gone. The list is read every time: a revoke made in another process (the CLI) cannot reach
/// this process's connections, so the kept one is closed here once the peer is off the list.
async fn stream_to(
    dialer: &Dialer,
    peer: &str,
    service: &str,
    link: &Link,
    direct_only: bool,
) -> Result<(SendStream, RecvStream)> {
    let kept = &link.conn;
    let mut slot = kept.lock().await;
    if let Some((code, reason)) = refusal(&dialer.standing(peer).await) {
        *slot = None;
        // Every one, not only the kept one: an older connection may still carry streams.
        dialer.close_all(peer, code, reason);
        bail!("{peer} is not a paired peer");
    }
    let alive = slot
        .as_ref()
        .filter(|c| c.close_reason().is_none())
        .cloned();
    let conn = match alive {
        Some(conn) => conn,
        None => {
            // Others queued on the lock while the dial before this one failed: do not dial again
            // for each of them in turn.
            if link.dial_failed_lately() {
                bail!("the peer did not answer in time");
            }
            let conn = dial(dialer, peer, link).await?;
            *slot = Some(conn.clone());
            conn
        }
    };
    drop(slot);
    // The relayed connection is kept: it may still move to a direct path.
    if direct_only && !reaches_directly(&conn, link.direct_grace()).await {
        return Err(NotDirect.into());
    }
    let heard = datagrams_in(&conn);
    let mut asked = std::pin::pin!(open_service(&conn, service));
    match tokio::time::timeout(KEPT_SILENCE, &mut asked).await {
        // The connection broke under us: one fresh dial. A refusal by the service is final.
        Ok(Err(_)) if conn.close_reason().is_some() => {}
        Ok(result) => return result,
        // Something came in, so the path works and the peer is only slow.
        Err(_) if datagrams_in(&conn) != heard => return asked.await,
        // Nothing at all came in: dial beside it. Whichever answers first is used.
        Err(_) => {
            return tokio::select! {
                Ok(stream) = &mut asked => Ok(stream),
                Ok(stream) = redial(dialer, peer, service, link, &conn, direct_only) => Ok(stream),
                else => Err(anyhow!("the peer did not answer")),
            };
        }
    }
    redial(dialer, peer, service, link, &conn, direct_only).await
}

/// Datagrams received on `conn` so far, acknowledgements and heartbeats included.
fn datagrams_in(conn: &Connection) -> u64 {
    conn.stats().udp_rx.datagrams
}

/// A stream on a connection newer than `old`, which is dead or silent: the one another request
/// already dialed, or a new dial. `old` is not closed, since other streams may still be running on
/// it; it ends with the last of them, or when the transport gives up on it.
async fn redial(
    dialer: &Dialer,
    peer: &str,
    service: &str,
    link: &Link,
    old: &Connection,
    direct_only: bool,
) -> Result<(SendStream, RecvStream)> {
    let fresh = {
        let mut slot = link.conn.lock().await;
        let newer = slot
            .as_ref()
            .filter(|c| c.stable_id() != old.stable_id() && c.close_reason().is_none())
            .cloned();
        match newer {
            Some(conn) => conn,
            None if link.dial_failed_lately() => bail!("the peer did not answer in time"),
            None => {
                let conn = dial(dialer, peer, link).await?;
                *slot = Some(conn.clone());
                conn
            }
        }
    };
    if direct_only && !reaches_directly(&fresh, link.direct_grace()).await {
        return Err(NotDirect.into());
    }
    open_service(&fresh, service).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_of_failures_is_one_line_and_its_end_is_another() {
        let link = Link::default();
        assert!(link.request_passed().is_none(), "nothing was wrong");
        assert!(link.request_failed());
        assert!(!link.request_failed());
        assert!(!link.request_failed());
        assert_eq!(link.request_passed().map(|(_, failed)| failed), Some(3));
        assert!(link.request_passed().is_none());
        assert!(link.request_failed(), "the next run is said again");
    }

    #[test]
    fn names_are_short_lowercase_ascii() {
        for ok in ["web", "gate", "a-1", &"x".repeat(MAX_NAME)] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", "Web", "a b", "a/b", "é", &"x".repeat(MAX_NAME + 1)] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn services_lead_to_loopback_ports_or_socket_paths_only() {
        let one = |t: DoorTarget| Services::new(BTreeMap::from([("web".to_string(), t)]));
        assert!(
            one(DoorTarget::Tcp("127.0.0.1:5690".parse().unwrap()))
                .validate()
                .is_ok()
        );
        assert!(
            one(DoorTarget::Unix("/run/hq/g.sock".into()))
                .validate()
                .is_ok()
        );
        for bad in [
            DoorTarget::Tcp("0.0.0.0:5690".parse().unwrap()),
            DoorTarget::Tcp("10.0.0.2:22".parse().unwrap()),
            DoorTarget::Tcp("127.0.0.1:0".parse().unwrap()),
            DoorTarget::Unix("rel.sock".into()),
        ] {
            assert!(one(bad.clone()).validate().is_err(), "{bad:?}");
        }
        assert!(Services::new(BTreeMap::new()).validate().is_err());
        let bad_name = Services::new(BTreeMap::from([(
            "Web".to_string(),
            DoorTarget::Tcp("127.0.0.1:1".parse().unwrap()),
        )]));
        assert!(bad_name.validate().is_err());
    }
}
