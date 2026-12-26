//! Apps on this computer, reached through the owner's forwarder (`hq edge`). TLS ends here with a
//! certificate of the name's own, and the bytes inside go to the app's loopback port as they are.
//! No HTTP is read on the way, so anything an HTTP server does, websockets included, works.
//! Operation: `docs/EDGE.md`. Threat model: `docs/security/EDGE.md`.
//!
//! Like the connector's door, this takes streams and opens no listener. The same stream source
//! carries both, so [`AppDoor::route`] reads the server name and passes every name that is not an
//! app's on to the connector's door untouched.

use super::acceptor::server_config;
use super::acme::{AcmeHttp, AcmeSettings};
use super::keeper::CertKeeper;
use super::renew;
use super::store::PrivateDir;
use super::{ACME_TLS_ALPN, TlsError, TlsStatus};
use hq_core::config::{DoorTarget, EdgeAppsSettings};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, watch};
use tokio_rustls::LazyConfigAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::server::Acceptor;

/// The directory under `<vault>/_data` for the apps' certificates, apart from the connector's:
/// two processes keep them.
const STORE_DIR: &str = "edge_apps_tls";
/// A TLS record holds at most 16 KiB; a hello split in two still fits.
const MAX_HELLO_BYTES: usize = 18 * 1024;
/// Connections that are still saying hello.
const MAX_HELLOS: usize = 256;
/// Connections to the apps at once, all of them together.
const MAX_CONNECTIONS: usize = 64;
/// Room kept for the CA's validation connections, so busy apps can still renew.
const RESERVED_VALIDATIONS: usize = 8;

const NOT_RUNNING: &str = "The app is not running on its computer right now.\n";

#[derive(Debug, Clone, Copy)]
struct Timeouts {
    hello: Duration,
    handshake: Duration,
    validation: Duration,
    connect: Duration,
    /// Nothing moved either way for this long: the connection is closed. The bridge and the
    /// forwarder apply bounds of their own.
    idle: Duration,
}

const TIMEOUTS: Timeouts = Timeouts {
    hello: Duration::from_secs(5),
    handshake: Duration::from_secs(10),
    validation: Duration::from_secs(3),
    connect: Duration::from_secs(5),
    idle: Duration::from_secs(150),
};

/// How one stream ended. Nothing about the peer is in it.
#[derive(Debug, PartialEq, Eq)]
pub enum Routed {
    /// TLS ended here and the bytes went to the app.
    App,
    /// The app did not answer on its port; the client was told so.
    AppDown,
    /// The CA's validation connection.
    Challenge,
    /// Not an app's name: the stream went on to the connector's door as it came.
    PassedOn,
}

/// One name this door answers.
struct Site {
    app: String,
    port: u16,
    /// Say nothing when the app is not there, so the forwarder tries another computer.
    step_aside: bool,
    keeper: CertKeeper,
    web: Arc<ServerConfig>,
    validation: Arc<ServerConfig>,
}

/// The name, app and local port of one site, for the lines shown at start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppName {
    pub app: String,
    pub host: String,
    pub port: u16,
}

pub struct AppDoor {
    sites: BTreeMap<String, Site>,
    hellos: Semaphore,
    connections: Semaphore,
    validations: Semaphore,
}

impl AppDoor {
    /// The door for this computer's apps. `device_label` is the label of the key the forwarder
    /// reaches this computer by.
    pub fn new(
        settings: &EdgeAppsSettings,
        device_label: &str,
        vault: &Path,
    ) -> Result<Arc<Self>, TlsError> {
        let http = AcmeHttp::new(AcmeHttp::default_client()?);
        let store = PrivateDir::at(vault.join("_data").join(STORE_DIR));
        Self::from_parts(settings, device_label, store, http).map(Arc::new)
    }

    pub(crate) fn from_parts(
        settings: &EdgeAppsSettings,
        device_label: &str,
        store: PrivateDir,
        http: AcmeHttp,
    ) -> Result<Self, TlsError> {
        let mut sites = BTreeMap::new();
        for app in &settings.apps {
            for host in settings.hosts(app, device_label) {
                let acme = AcmeSettings {
                    host: host.clone(),
                    directory_url: settings.directory_url.clone(),
                    contact_email: settings.contact_email.clone(),
                    // `edge_apps_settings` refuses a configuration that has not agreed.
                    agreed_to_terms: true,
                };
                let keeper = CertKeeper::new(acme, http.clone(), store.clone());
                // Only HTTP/1.1: the app is a plain HTTP server, and HTTP/2 bytes would reach it
                // as they are.
                let web = server_config(keeper.live().clone(), vec![b"http/1.1".to_vec()])?;
                let validation =
                    server_config(keeper.challenge().clone(), vec![ACME_TLS_ALPN.to_vec()])?;
                let site = Site {
                    app: app.name.clone(),
                    port: app.port,
                    step_aside: app.step_aside && app.domains.contains(&host),
                    keeper,
                    web,
                    validation,
                };
                sites.insert(host, site);
            }
        }
        Ok(Self {
            sites,
            hellos: Semaphore::new(MAX_HELLOS),
            connections: Semaphore::new(MAX_CONNECTIONS),
            validations: Semaphore::new(RESERVED_VALIDATIONS),
        })
    }

    pub fn names(&self) -> Vec<AppName> {
        self.sites
            .iter()
            .map(|(host, site)| AppName {
                app: site.app.clone(),
                host: host.clone(),
                port: site.port,
            })
            .collect()
    }

    /// Where each name's certificate stands.
    pub fn status(&self) -> Vec<TlsStatus> {
        self.sites.values().map(|s| s.keeper.status()).collect()
    }

    /// Keeps every name's certificate fresh. Orders run one after another, so the first ones
    /// share a single ACME account. Needs [`AppDoor::route`] taking streams, since the CA's
    /// validation arrives on one. Never returns.
    pub async fn run(&self) {
        loop {
            let mut wait = renew::MAX_SLEEP;
            for site in self.sites.values() {
                if site.keeper.due() == renew::Next::Now {
                    site.keeper.order_now().await;
                }
            }
            for site in self.sites.values() {
                match site.keeper.due() {
                    renew::Next::Now => wait = Duration::ZERO,
                    renew::Next::Wait(d) => wait = wait.min(d),
                }
            }
            tokio::time::sleep(wait).await;
        }
    }

    /// Takes one stream from the forwarder to its end. A name of an app's is served here; any
    /// other goes to `connector` with every byte intact, or is dropped when there is none. An
    /// `Err` is routine on a public door (a peer that vanished, a refused hello).
    pub async fn route<S>(
        &self,
        stream: S,
        connector: Option<&DoorTarget>,
    ) -> Result<Routed, TlsError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (mut read, write) = tokio::io::split(stream);
        let (name, seen) = {
            let _slot = self.hellos.try_acquire().map_err(|_| TlsError::Busy)?;
            tokio::time::timeout(TIMEOUTS.hello, server_name(&mut read))
                .await
                .map_err(|_| TlsError::Timeout("the TLS hello"))??
        };
        let replayed = tokio::io::join(Cursor::new(seen).chain(read), write);
        match name.as_deref().and_then(|n| self.sites.get(n)) {
            Some(site) => self.serve(site, replayed).await,
            None => match connector {
                Some(target) => pass_on(replayed, target).await,
                None => Err(TlsError::Refused("the server name is not ours")),
            },
        }
    }

    async fn serve<S>(&self, site: &Site, stream: S) -> Result<Routed, TlsError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let handshake = |e: std::io::Error| TlsError::Handshake(e.to_string());
        let hello = tokio::time::timeout(
            TIMEOUTS.hello,
            LazyConfigAcceptor::new(Acceptor::default(), stream),
        )
        .await
        .map_err(|_| TlsError::Timeout("the TLS hello"))?
        .map_err(handshake)?;
        let challenge = hello
            .client_hello()
            .alpn()
            .is_some_and(|offered| offered.eq([ACME_TLS_ALPN]));
        if challenge && !site.keeper.challenge().is_armed() {
            return Err(TlsError::Refused("no challenge is pending"));
        }
        if !challenge && !site.keeper.live().is_installed() {
            return Err(TlsError::Refused("no certificate yet"));
        }
        let (pool, config, limit) = if challenge {
            (&self.validations, &site.validation, TIMEOUTS.validation)
        } else {
            (&self.connections, &site.web, TIMEOUTS.handshake)
        };
        let _slot = pool.try_acquire().map_err(|_| TlsError::Busy)?;
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, site.port));
        // Before a byte goes back: once the handshake is answered the visitor is this computer's.
        let mut ready = None;
        if site.step_aside && !challenge {
            match tokio::time::timeout(TIMEOUTS.connect, TcpStream::connect(addr)).await {
                Ok(Ok(app)) => ready = Some(app),
                _ => return Err(TlsError::Refused("the app is not running here")),
            }
        }
        let mut tls = tokio::time::timeout(limit, hello.into_stream(config.clone()))
            .await
            .map_err(|_| TlsError::Timeout("the TLS handshake"))?
            .map_err(handshake)?;
        if challenge {
            let _ = tokio::time::timeout(TIMEOUTS.validation, tls.shutdown()).await;
            return Ok(Routed::Challenge);
        }

        let app = match ready {
            Some(app) => Some(app),
            None => tokio::time::timeout(TIMEOUTS.connect, TcpStream::connect(addr))
                .await
                .ok()
                .and_then(Result::ok),
        };
        match app {
            Some(app) => {
                let _ = app.set_nodelay(true);
                copy_both(tls, app, TIMEOUTS.idle).await;
                Ok(Routed::App)
            }
            None => {
                tracing::debug!(app = %site.app, port = site.port, "edge apps: the app is not there");
                let _ = tokio::time::timeout(TIMEOUTS.connect, say_not_running(&mut tls)).await;
                Ok(Routed::AppDown)
            }
        }
    }
}

/// Reads the request's first bytes before answering, so the client reads the answer and not a
/// closed connection.
async fn say_not_running<S: AsyncRead + AsyncWrite + Unpin>(tls: &mut S) -> std::io::Result<()> {
    let mut first = [0u8; 4096];
    let _ = tls.read(&mut first).await?;
    let answer = format!(
        "HTTP/1.1 502 Bad Gateway\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{NOT_RUNNING}",
        NOT_RUNNING.len()
    );
    tls.write_all(answer.as_bytes()).await?;
    tls.shutdown().await
}

/// The server name of the ClientHello arriving on `read`, lowercased, and every byte taken to
/// learn it.
async fn server_name<R: AsyncRead + Unpin>(
    read: &mut R,
) -> Result<(Option<String>, Vec<u8>), TlsError> {
    let bad = || TlsError::Refused("not a TLS ClientHello");
    let mut acceptor = Acceptor::default();
    let mut seen = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        let room = MAX_HELLO_BYTES.saturating_sub(seen.len()).min(chunk.len());
        if room == 0 {
            return Err(bad());
        }
        let n = read.read(&mut chunk[..room]).await.map_err(|_| bad())?;
        if n == 0 {
            return Err(bad());
        }
        seen.extend_from_slice(&chunk[..n]);
        let mut unread = &chunk[..n];
        while !unread.is_empty() {
            if acceptor.read_tls(&mut unread).map_err(|_| bad())? == 0 {
                return Err(bad());
            }
            match acceptor.accept() {
                Ok(Some(accepted)) => {
                    let name = accepted
                        .client_hello()
                        .server_name()
                        .map(str::to_ascii_lowercase);
                    return Ok((name, seen));
                }
                Ok(None) => {}
                Err(_) => return Err(bad()),
            }
        }
    }
}

/// Hands a stream to the connector's door, which ends TLS for its own name as before.
async fn pass_on<S>(stream: S, target: &DoorTarget) -> Result<Routed, TlsError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let gone = || TlsError::Refused("the connector's door does not answer");
    match target {
        DoorTarget::Tcp(addr) => {
            let door = tokio::time::timeout(TIMEOUTS.connect, TcpStream::connect(addr))
                .await
                .map_err(|_| gone())?
                .map_err(|_| gone())?;
            copy_both(stream, door, TIMEOUTS.idle).await;
        }
        #[cfg(unix)]
        DoorTarget::Unix(path) => {
            let door =
                tokio::time::timeout(TIMEOUTS.connect, tokio::net::UnixStream::connect(path))
                    .await
                    .map_err(|_| gone())?
                    .map_err(|_| gone())?;
            copy_both(stream, door, TIMEOUTS.idle).await;
        }
        #[cfg(not(unix))]
        DoorTarget::Unix(_) => return Err(gone()),
    }
    Ok(Routed::PassedOn)
}

/// Copies both ways until both directions end, or nothing has moved in either for `idle`.
async fn copy_both<A, B>(a: A, b: B, idle: Duration)
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    let (a_read, a_write) = tokio::io::split(a);
    let (b_read, b_write) = tokio::io::split(b);
    let moved = watch::Sender::new(());
    let mut heard = moved.subscribe();
    let quiet =
        async { while let Ok(Ok(())) = tokio::time::timeout(idle, heard.changed()).await {} };
    tokio::select! {
        _ = async { tokio::join!(copy(a_read, b_write, &moved), copy(b_read, a_write, &moved)) } => {}
        () = quiet => {}
    }
}

async fn copy<R, W>(mut from: R, mut to: W, moved: &watch::Sender<()>)
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; 16 * 1024];
    while let Ok(n) = from.read(&mut buf).await {
        if n == 0 || to.write_all(&buf[..n]).await.is_err() || to.flush().await.is_err() {
            break;
        }
        moved.send_replace(());
    }
    let _ = to.shutdown().await;
}
