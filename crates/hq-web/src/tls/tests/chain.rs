//! The whole path Claude's servers take to a device, on loopback with only the CA and the network
//! stand-ins: the real forwarder (`hq-edge`), the real device side (`hq-bridge`) and the real
//! connector door, joined by a unix socket. The name is the one the device would register under
//! (its key's label under the edge's domain), the certificate is ordered through the forwarder,
//! and the client is a plain TLS client that trusts only the test CA.

use super::support::{
    Reply, Target, World, build_tls_for, client_config, connect, exchange, world_at,
};
use super::test_ca::TestCa;
use crate::tls::{ConnectorTls, TlsState};
use hq_bridge::{Bridge, BridgeConfig, EdgeDoor, RelayMode, device_label};
use hq_core::config::{DoorListen, DoorTarget};
use hq_db::{Database, bridge as peers};
use hq_edge::{
    AllowlistFile, Edge, EdgeConfig, Registered, RelayHost, RelayParams, RelayTls, allow_device,
    load_or_create_key,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub(super) const DOMAIN: &str = "edge.test";
const RELAY_HOSTNAME: &str = "relay.edge.test";
const GIVE_UP: Duration = Duration::from_secs(45);
const GONE: Duration = Duration::from_secs(20);

struct Chain {
    edge: Edge,
    bridge: Bridge,
    ca: Arc<TestCa>,
    tls: Arc<ConnectorTls>,
    hostname: String,
    serving: tokio::task::JoinHandle<()>,
    /// The web server's vault holds the door's socket, so it lives as long as the chain.
    _world: World,
    _dirs: (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir),
}

impl Chain {
    /// The door orders its own certificate as soon as it serves; waits for it to be valid.
    async fn has_a_certificate(&self) {
        eventually("no certificate after the order", || {
            self.tls.status().state == TlsState::Valid
        })
        .await;
    }

    /// One GET to the edge's public port, as Claude's servers would send it to the device's name.
    async fn get(&self, path: &str) -> Reply {
        self.send("GET", path, "").await
    }

    async fn send(&self, method: &str, path: &str, body: &str) -> Reply {
        exchange(
            Target {
                addr: self.edge.local_addr(),
                root: &self.ca.root,
                sni: &self.hostname,
            },
            method,
            Some(&self.hostname),
            path,
            &[("Content-Type", "application/json")],
            body,
        )
        .await
    }
}

pub(super) async fn eventually(what: &str, mut ready: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(started.elapsed() < GIVE_UP, "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// An edge with one registered device whose key is on disk, waiting for that device's bridge.
pub(super) struct Forwarder {
    pub edge: Edge,
    edge_id: String,
    relay: RelayMode,
    pub label: String,
    pub edge_dir: tempfile::TempDir,
    pub device_dir: tempfile::TempDir,
    /// The second computer a shared name lists, when there is one: its label and its folder.
    pub second: Option<(String, tempfile::TempDir)>,
}

pub(super) async fn forwarder() -> Forwarder {
    forwarder_sharing(None).await
}

/// A forwarder that sends `shared` to two registered devices, the first before the second.
pub(super) async fn forwarder_sharing(shared: Option<&str>) -> Forwarder {
    let edge_dir = tempfile::tempdir().unwrap();
    let device_dir = tempfile::tempdir().unwrap();

    let device_key = hq_bridge::key::load_or_create_key(&device_dir.path().join("bridge.key"))
        .expect("the device key");
    let device_id = device_key.public();

    let list = edge_dir.path().join("devices.txt");
    allow_device(
        &list,
        Registered {
            id: device_id,
            relay: None,
        },
    )
    .unwrap();
    let mut domains = std::collections::BTreeMap::new();
    let second = shared.map(|name| {
        let dir = tempfile::tempdir().unwrap();
        let id = hq_bridge::key::load_or_create_key(&dir.path().join("bridge.key"))
            .expect("the second device's key")
            .public();
        allow_device(&list, Registered { id, relay: None }).unwrap();
        let chain = vec![device_label(&device_id), device_label(&id)];
        domains.insert(name.to_string(), hq_edge::Devices::Chain(chain));
        (device_label(&id), dir)
    });
    let edge_key = load_or_create_key(&edge_dir.path().join("edge.key")).unwrap();
    let edge_id = edge_key.public();
    let registry = Arc::new(AllowlistFile::open(&list).unwrap());
    let relay = RelayHost::spawn(
        RelayParams {
            hostname: RELAY_HOSTNAME.into(),
            tls: RelayTls::PlainHttp,
            quic_bind: None,
            also_admit: Vec::new(),
        },
        registry.clone(),
        edge_id,
    )
    .await
    .unwrap();
    let relay_mode = RelayMode::custom([relay.url().clone()]);
    let edge = Edge::start_with(
        EdgeConfig {
            enabled: true,
            domain: DOMAIN.into(),
            listen: "127.0.0.1:0".parse().unwrap(),
            dir: edge_dir.path().to_path_buf(),
            iroh_bind: "127.0.0.1:0".parse().unwrap(),
            domains,
            ..EdgeConfig::default()
        },
        registry,
        edge_key,
        Some(relay),
    )
    .await
    .unwrap();
    Forwarder {
        edge,
        edge_id: edge_id.to_string(),
        relay: relay_mode,
        label: device_label(&device_id),
        edge_dir,
        device_dir,
        second,
    }
}

impl Forwarder {
    /// The device's bridge, registered with this edge, piping the edge's streams to `door`.
    pub async fn bridge(&self, door: hq_bridge::DoorTarget) -> Bridge {
        self.bridge_of(&self.label, self.device_dir.path(), door)
            .await
    }

    pub async fn bridge_of(
        &self,
        label: &str,
        dir: &std::path::Path,
        door: hq_bridge::DoorTarget,
    ) -> Bridge {
        let db = Database::open_memory().unwrap();
        let hostname = format!("{label}.{DOMAIN}");
        peers::edge_set(&db, &self.edge_id, DOMAIN, &hostname, None).unwrap();
        Bridge::start_with_edge_door(
            BridgeConfig {
                key: dir.join("bridge.key"),
                bind: vec!["127.0.0.1:0".parse().unwrap()],
                relay: self.relay.clone(),
                name: "phone".into(),
                with_addrs: false,
                advertise: vec![],
            },
            db,
            None,
            Some(EdgeDoor::new(door)),
        )
        .await
        .unwrap()
    }
}

/// An edge with one registered device, that device's bridge with the edge door, and the web
/// server's door behind it, with no certificate ordered yet.
async fn chain() -> Chain {
    let fwd = forwarder().await;
    let hostname = format!("{}.{DOMAIN}", fwd.label);

    let world = world_at(&hostname);
    let DoorTarget::Unix(socket) = DoorListen::Default.resolve(world._vault.path()) else {
        panic!("the default door is a unix socket")
    };
    let bridge = fwd
        .bridge(hq_bridge::DoorTarget::Unix(socket.clone()))
        .await;

    let ca = TestCa::start(fwd.edge.local_addr()).await;
    let store_dir = tempfile::tempdir().unwrap();
    let tls = Arc::new(build_tls_for(&hostname, &world, &ca, &store_dir, |_| {}));
    let serving = tokio::spawn(crate::tls::listener::serve_door(
        tls.clone(),
        DoorTarget::Unix(socket.clone()),
    ));
    eventually("the door never bound its socket", || socket.exists()).await;
    Chain {
        edge: fwd.edge,
        bridge,
        ca,
        tls,
        hostname,
        serving,
        _world: world,
        _dirs: (fwd.edge_dir, fwd.device_dir, store_dir),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_certificate_is_ordered_through_the_forwarder_and_the_connector_answers_over_it() {
    let chain = chain().await;

    // The CA dials the edge's public port with the device's name: the validation travels the same
    // path as Claude's calls, through the forwarder and the device's bridge to the door.
    chain.has_a_certificate().await;
    let stats = chain.ca.stats();
    assert_eq!(
        (stats.orders, stats.validations_ok, stats.certificates),
        (1, 1, 1)
    );

    let protected = chain.get("/.well-known/oauth-protected-resource").await;
    assert_eq!(protected.status, 200, "{protected:?}");
    let doc: serde_json::Value = serde_json::from_str(&protected.body).unwrap();
    assert_eq!(doc["resource"], format!("https://{}/mcp", chain.hostname));
    assert_eq!(
        doc["authorization_servers"][0],
        format!("https://{}", chain.hostname)
    );

    let server = chain.get("/.well-known/oauth-authorization-server").await;
    assert_eq!(server.status, 200, "{server:?}");
    let meta: serde_json::Value = serde_json::from_str(&server.body).unwrap();
    assert_eq!(meta["issuer"], format!("https://{}", chain.hostname));
    // The consent page is on the private origin, never on the name the internet reaches.
    assert!(
        !meta["authorization_endpoint"]
            .as_str()
            .unwrap()
            .contains(&chain.hostname),
        "{meta}"
    );

    let challenge = chain.send("POST", "/mcp", "{}").await;
    assert_eq!(challenge.status, 401, "{challenge:?}");
    let www = challenge.header("www-authenticate").unwrap_or_default();
    assert!(
        www.contains(&format!("https://{}/.well-known", chain.hostname)),
        "{challenge:?}"
    );

    // Nothing else of the server is on the name: the consent page, the owner's API, the web UI.
    // The gate answers these itself (its body), not the router behind it.
    for path in ["/oauth/authorize", "/api/oauth/connector", "/", "/connect"] {
        let reply = chain.get(path).await;
        assert_eq!(reply.status, 404, "{path}: {reply:?}");
        assert_eq!(reply.body, "Not found", "{path}: {reply:?}");
    }

    assert!(chain.bridge.reached_edge.load(Ordering::SeqCst) >= 1);
    chain.serving.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_forgets_its_edge_stops_answering_through_it() {
    let chain = chain().await;
    chain.has_a_certificate().await;
    assert_eq!(
        chain
            .get("/.well-known/oauth-protected-resource")
            .await
            .status,
        200
    );

    let forgot = chain.bridge.forget_edge().await.unwrap();
    assert!(forgot.had_record);

    // The edge may hold a connection it has not noticed is closed; it redials, and the device
    // refuses an edge it has no record of. The edge then closes the client, so the handshake ends
    // in an error well before the timeout (a timeout would mean something else held it up).
    let config = client_config(&chain.ca.root, &[b"http/1.1"]);
    let handshake = tokio::time::timeout(
        GONE,
        connect(chain.edge.local_addr(), &chain.hostname, config),
    )
    .await;
    assert!(
        matches!(handshake, Ok(Err(_))),
        "expected the edge to close the client: {:?}",
        handshake.as_ref().map(|r| r.is_ok())
    );
    chain.serving.abort();
}
