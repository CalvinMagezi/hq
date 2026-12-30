//! The owner's apps behind the forwarder: names ordered their own certificates, bytes piped to
//! a local port, every other name passed to the connector's door untouched.

use super::chain::{DOMAIN, eventually, forwarder, forwarder_sharing};
use super::support::{Target, client_config, connect, exchange};
use super::test_ca::TestCa;
use crate::tls::acme::AcmeHttp;
use crate::tls::store::PrivateDir;
use crate::tls::{AppDoor, TlsState};
use hq_core::config::{DoorTarget, EdgeAppSettings, EdgeAppsSettings};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::rustls::pki_types::ServerName;

const LABEL: &str = "0123456789abcdef";
const OWN: &str = "site.example.org";

/// An app that answers one request with its own name and the request line it got.
async fn app(name: &'static str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut got = [0u8; 2048];
                let n = stream.read(&mut got).await.unwrap_or(0);
                let line = String::from_utf8_lossy(&got[..n]);
                let body = format!("{name}: {}", line.lines().next().unwrap_or_default());
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    port
}

/// A port nothing listens on. It stays bound, so no server a test starts later is handed it.
async fn dead_port() -> u16 {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = socket.local_addr().unwrap().port();
    std::mem::forget(socket);
    port
}

fn settings(ca: &TestCa, apps: Vec<EdgeAppSettings>, domain: &str) -> EdgeAppsSettings {
    EdgeAppsSettings {
        domain: domain.into(),
        directory_url: ca.directory_url.clone(),
        contact_email: None,
        apps,
    }
}

fn entry(name: &str, port: u16, domains: &[&str]) -> EdgeAppSettings {
    EdgeAppSettings {
        step_aside: false,
        name: name.into(),
        port,
        domains: domains.iter().map(|d| d.to_string()).collect(),
    }
}

fn door_for(settings: &EdgeAppsSettings, label: &str, store: &tempfile::TempDir) -> Arc<AppDoor> {
    Arc::new(
        AppDoor::from_parts(
            settings,
            label,
            PrivateDir::at(store.path().join("edge_apps_tls")),
            AcmeHttp::new(reqwest::Client::new()),
        )
        .unwrap(),
    )
}

async fn all_valid(apps: &AppDoor) {
    eventually("not every name got a certificate", || {
        apps.status().iter().all(|s| s.state == TlsState::Valid)
    })
    .await;
}

struct Door {
    apps: Arc<AppDoor>,
    ca: Arc<TestCa>,
    addr: SocketAddr,
    _store: tempfile::TempDir,
}

/// The door on a TCP port, as the bridge hands it streams, with a test CA validating there.
async fn door(apps: Vec<EdgeAppSettings>, connector: Option<DoorTarget>) -> Door {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ca = TestCa::start(addr).await;
    let store = tempfile::tempdir().unwrap();
    let apps = door_for(&settings(&ca, apps, DOMAIN), LABEL, &store);
    let routing = apps.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (apps, connector) = (routing.clone(), connector.clone());
            tokio::spawn(async move {
                let _ = apps.route(stream, connector.as_ref()).await;
            });
        }
    });
    let renewing = apps.clone();
    tokio::spawn(async move { renewing.run().await });
    all_valid(&apps).await;
    Door {
        apps,
        ca,
        addr,
        _store: store,
    }
}

impl Door {
    async fn get(&self, host: &str, path: &str) -> super::support::Reply {
        let target = Target {
            addr: self.addr,
            root: &self.ca.root,
            sni: host,
        };
        exchange(target, "GET", Some(host), path, &[], "").await
    }
}

fn hello(name: &str, root: &tokio_rustls::rustls::pki_types::CertificateDer<'static>) -> Vec<u8> {
    let name = ServerName::try_from(name.to_string()).unwrap();
    let mut conn =
        tokio_rustls::rustls::ClientConnection::new(client_config(root, &[]), name).unwrap();
    let mut out = Vec::new();
    conn.write_tls(&mut out).unwrap();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn each_name_gets_its_own_certificate_and_reaches_its_app() {
    let notes = app("notes").await;
    let site = app("site").await;
    let door = door(
        vec![entry("notes", notes, &[]), entry("site", site, &[OWN])],
        None,
    )
    .await;

    let stats = door.ca.stats();
    assert_eq!(
        (stats.accounts, stats.certificates),
        (1, 3),
        "one account, one certificate per name: {stats:?}"
    );
    let names: Vec<String> = door.apps.names().into_iter().map(|n| n.host).collect();
    assert_eq!(
        names,
        [
            format!("notes-{LABEL}.{DOMAIN}"),
            format!("site-{LABEL}.{DOMAIN}"),
            OWN.to_string(),
        ]
    );

    let reply = door.get(&names[0], "/a").await;
    assert_eq!(reply.body, "notes: GET /a HTTP/1.1", "{reply:?}");
    for name in [&names[1], &names[2]] {
        let reply = door.get(name, "/b").await;
        assert_eq!(reply.body, "site: GET /b HTTP/1.1", "{reply:?}");
    }

    // A browser that prefers HTTP/2 is held to HTTP/1.1: the bytes reach a plain server.
    let config = client_config(&door.ca.root, &[b"h2", b"http/1.1"]);
    let tls = connect(door.addr, OWN, config).await.unwrap();
    assert_eq!(tls.get_ref().1.alpn_protocol(), Some(&b"http/1.1"[..]));

    // With no connector there, a name that is not an app's gets nothing.
    let other = format!("{LABEL}.{DOMAIN}");
    let config = client_config(&door.ca.root, &[b"http/1.1"]);
    assert!(connect(door.addr, &other, config).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_that_is_not_running_says_so() {
    let port = dead_port().await;
    let door = door(vec![entry("notes", port, &[])], None).await;
    let reply = door.get(&format!("notes-{LABEL}.{DOMAIN}"), "/").await;
    assert_eq!(reply.status, 502, "{reply:?}");
    assert!(reply.body.contains("not running"), "{reply:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_that_steps_aside_says_nothing_on_a_shared_name_when_it_is_down() {
    const OWN: &str = "site.example.org";
    let mut notes = entry("notes", dead_port().await, &[OWN]);
    notes.step_aside = true;
    let door = door(vec![notes], None).await;

    // Its own name is nobody else's to answer, so it still says what is wrong.
    let reply = door.get(&format!("notes-{LABEL}.{DOMAIN}"), "/").await;
    assert_eq!(reply.status, 502, "{reply:?}");

    // On the shared name not even a handshake: the forwarder goes to the next computer.
    let mut client = TcpStream::connect(door.addr).await.unwrap();
    client.write_all(&hello(OWN, &door.ca.root)).await.unwrap();
    let mut got = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        client.read_to_end(&mut got),
    )
    .await
    .expect("still open")
    .ok();
    assert!(got.is_empty(), "{} bytes came back", got.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn every_other_name_reaches_the_connectors_door_byte_for_byte() {
    let connector = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = DoorTarget::Tcp(connector.local_addr().unwrap());
    let door = door(vec![entry("notes", app("notes").await, &[])], Some(target)).await;

    let sent = hello(&format!("{LABEL}.{DOMAIN}"), &door.ca.root);
    let mut client = TcpStream::connect(door.addr).await.unwrap();
    client.write_all(&sent).await.unwrap();
    let (mut at_connector, _) = connector.accept().await.unwrap();
    let mut got = vec![0u8; sent.len()];
    at_connector.read_exact(&mut got).await.unwrap();
    assert_eq!(got, sent);
    // And what the connector answers comes back.
    at_connector.write_all(b"ack").await.unwrap();
    let mut answer = [0u8; 3];
    client.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"ack");
}

/// The whole path a visitor takes: the forwarder routes the app's name and the owner's own name
/// to the device, the bridge hands the streams over in process, and the certificates are ordered
/// through the same path.
#[tokio::test(flavor = "multi_thread")]
async fn a_visitor_reaches_an_app_through_the_forwarder() {
    let fwd = forwarder().await;
    let (door, mut streams) = hq_bridge::in_process();
    let bridge = fwd.bridge(hq_bridge::DoorTarget::InProcess(door)).await;

    let ca = TestCa::start(fwd.edge.local_addr()).await;
    let store = tempfile::tempdir().unwrap();
    let notes = entry("notes", app("notes").await, &[]);
    let apps = door_for(&settings(&ca, vec![notes], DOMAIN), &fwd.label, &store);
    let routing = apps.clone();
    tokio::spawn(async move {
        while let Some(stream) = streams.accept().await {
            let apps = routing.clone();
            tokio::spawn(async move {
                let _ = apps.route(stream, None).await;
            });
        }
    });
    let renewing = apps.clone();
    tokio::spawn(async move { renewing.run().await });
    all_valid(&apps).await;

    let host = format!("notes-{}.{DOMAIN}", fwd.label);
    let target = Target {
        addr: fwd.edge.local_addr(),
        root: &ca.root,
        sni: &host,
    };
    let reply = exchange(target, "GET", Some(&host), "/hello", &[], "").await;
    assert_eq!(reply.body, "notes: GET /hello HTTP/1.1", "{reply:?}");
    drop(bridge);
}

/// Serves a door's streams and keeps its certificates ordered.
fn serve(apps: &Arc<AppDoor>, mut streams: hq_bridge::InProcessListener) {
    let routing = apps.clone();
    tokio::spawn(async move {
        while let Some(stream) = streams.accept().await {
            let apps = routing.clone();
            tokio::spawn(async move {
                let _ = apps.route(stream, None).await;
            });
        }
    });
    let renewing = apps.clone();
    tokio::spawn(async move { renewing.run().await });
}

/// Two computers serve one name. Each gets its own certificate through the forwarder, and when
/// the first goes away the visitor is served by the second.
#[tokio::test(flavor = "multi_thread")]
async fn a_shared_name_is_served_by_the_second_computer_when_the_first_goes_away() {
    let fwd = forwarder_sharing(Some(OWN)).await;
    let (second_label, second_dir) = fwd.second.as_ref().unwrap();
    let ca = TestCa::start(fwd.edge.local_addr()).await;

    let mut computers = Vec::new();
    for (label, dir, port) in [
        (&fwd.label, fwd.device_dir.path(), app("first").await),
        (second_label, second_dir.path(), app("second").await),
    ] {
        let (door, streams) = hq_bridge::in_process();
        let bridge = fwd
            .bridge_of(label, dir, hq_bridge::DoorTarget::InProcess(door))
            .await;
        let store = tempfile::tempdir().unwrap();
        let mut site = entry("site", port, &[OWN]);
        site.step_aside = true;
        let apps = door_for(&settings(&ca, vec![site], DOMAIN), label, &store);
        // One after the other. The second one's validation reaches the first computer first,
        // which has no order pending, so the forwarder passes it on.
        serve(&apps, streams);
        all_valid(&apps).await;
        computers.push((bridge, apps, store));
    }
    assert_eq!(ca.stats().validations_failed, 0);

    let target = || Target {
        addr: fwd.edge.local_addr(),
        root: &ca.root,
        sni: OWN,
    };
    let reply = exchange(target(), "GET", Some(OWN), "/", &[], "").await;
    assert_eq!(reply.body, "first: GET / HTTP/1.1", "{reply:?}");

    let (bridge, _apps, _store) = computers.remove(0);
    bridge.shutdown().await;
    let reply = exchange(target(), "GET", Some(OWN), "/", &[], "").await;
    assert_eq!(reply.body, "second: GET / HTTP/1.1", "{reply:?}");
}

#[test]
fn the_device_and_the_forwarder_agree_on_what_an_app_name_is() {
    let long = "a".repeat(hq_core::config::MAX_APP_NAME);
    let longer = "a".repeat(hq_core::config::MAX_APP_NAME + 1);
    for name in [
        "a",
        "notes",
        "k-breeders2",
        "",
        "-a",
        "a-",
        "a--b",
        "A",
        "a.b",
        "a_b",
        &long,
        &longer,
    ] {
        assert_eq!(
            hq_core::config::is_app_name(name),
            hq_edge::is_app_name(name),
            "{name:?}"
        );
    }
}

/// HQ's own app (`edge_apps.hq`): TLS ends at the app door with the name's own certificate, and
/// the bytes reach the phone door, which answers only a device sign-in.
#[tokio::test]
async fn hqs_own_app_is_the_phone_door_behind_tls() {
    let w = super::support::world();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = crate::phone_door::guard(w.router.clone(), w.state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let d = door(vec![entry("hq", port, &[])], None).await;
    let host = format!("hq-{LABEL}.{DOMAIN}");
    assert_eq!(d.get(&host, "/api/tree").await.status, 401);
    assert_eq!(d.get(&host, "/mcp").await.status, 404);
    assert_eq!(d.get(&host, "/api/hello").await.status, 200);

    let now = chrono::Utc::now().timestamp();
    let token = hq_db::web_auth::mint(&w.state.db, "phone", now, None)
        .unwrap()
        .token;
    let bearer = format!("Bearer {token}");
    let origin = format!("https://{host}");
    let target = Target {
        addr: d.addr,
        root: &d.ca.root,
        sni: &host,
    };
    // As the installed web app asks: its own origin, which is the public name.
    let reply = exchange(
        target,
        "POST",
        Some(&host),
        "/api/ws-ticket",
        &[
            ("authorization", &bearer),
            ("origin", &origin),
            ("x-hq-client", "web"),
        ],
        "",
    )
    .await;
    assert_eq!(reply.status, 200);
}
