//! What two machines agree their keys with, on real endpoints over loopback: ML-KEM as well as X25519
//! between two of today's builds, and X25519 alone, recorded as such, with an older one.

use hq_bridge::{Bridge, BridgeConfig, SERVICE_ALPN, echo_handler, quantum};
use hq_db::{Database, bridge as peers};
use iroh::{Endpoint, EndpointAddr, RelayMode, SecretKey, endpoint::presets};
use std::{fs, net::SocketAddr, path::Path, time::Duration};

const LOOPBACK: &str = "127.0.0.1:0";

struct Machine {
    bridge: Bridge,
    db: Database,
    _dir: tempfile::TempDir,
}

impl Machine {
    async fn new(name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open_memory().unwrap();
        let config = BridgeConfig {
            key: dir.path().join("bridge.key"),
            bind: vec![LOOPBACK.parse().unwrap()],
            relay: RelayMode::Disabled,
            name: name.into(),
            with_addrs: true,
            advertise: vec![],
        };
        let bridge = Bridge::start(config, db.clone(), Some(echo_handler()))
            .await
            .unwrap();
        Self {
            bridge,
            db,
            _dir: dir,
        }
    }

    fn addr(&self) -> EndpointAddr {
        let mut addr = EndpointAddr::new(self.bridge.id());
        for a in &self.bridge.card().addrs {
            addr = addr.with_ip_addr(a.parse().unwrap());
        }
        addr
    }

    fn knows(&self, id: &str, addrs: &[String]) {
        peers::add_peer(&self.db, id, "peer", &[], addrs).unwrap();
    }

    fn safe(&self, id: &str) -> Option<bool> {
        peers::get(&self.db, id).unwrap().unwrap().quantum_safe
    }
}

/// An endpoint as every build before `quantum.rs` made it: iroh's preset, which has no ML-KEM.
async fn older() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .alpns(vec![SERVICE_ALPN.to_vec()])
        .bind_addr(LOOPBACK.parse::<SocketAddr>().unwrap())
        .unwrap()
        .bind()
        .await
        .unwrap()
}

async fn soon<T>(f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), f)
        .await
        .expect("took too long")
}

#[tokio::test]
async fn two_machines_agree_quantum_safe_keys_and_both_record_it() {
    let (desk, phone) = (Machine::new("desk").await, Machine::new("phone").await);
    let (desk_id, phone_id) = (desk.bridge.id().to_string(), phone.bridge.id().to_string());
    desk.knows(&phone_id, &phone.bridge.card().addrs);
    phone.knows(&desk_id, &desk.bridge.card().addrs);
    assert_eq!(phone.safe(&desk_id), None, "nothing to say before a link");

    let conn = soon(phone.bridge.connect(&desk_id)).await.unwrap();

    assert!(quantum::is_safe(&conn), "X25519MLKEM768 was not agreed");
    assert_eq!(phone.safe(&desk_id), Some(true));
    // The desk records it at its gate, before it takes a stream.
    soon(hq_bridge::echo(&conn, b"hi")).await.unwrap();
    assert_eq!(desk.safe(&phone_id), Some(true));
}

#[tokio::test]
async fn a_link_an_older_machine_opens_works_and_takes_back_the_word_safe() {
    let desk = Machine::new("desk").await;
    let old = older().await;
    let old_id = old.id().to_string();
    desk.knows(&old_id, &[]);
    peers::set_quantum_safe(&desk.db, &old_id, true).unwrap();

    let conn = soon(old.connect(desk.addr(), SERVICE_ALPN)).await.unwrap();
    soon(hq_bridge::echo(&conn, b"hi")).await.unwrap();

    assert!(!quantum::is_safe(&conn));
    assert_eq!(desk.safe(&old_id), Some(false));
}

#[tokio::test]
async fn a_link_opened_to_an_older_machine_takes_back_the_word_safe() {
    let phone = Machine::new("phone").await;
    let old = older().await;
    let old_id = old.id().to_string();
    let at = old.bound_sockets()[0].to_string();
    phone.knows(&old_id, &[at]);
    peers::set_quantum_safe(&phone.db, &old_id, true).unwrap();
    let serving = tokio::spawn(async move {
        let conn = old.accept().await.unwrap().await.unwrap();
        conn.closed().await;
    });

    let conn = soon(phone.bridge.connect(&old_id)).await.unwrap();

    // Recorded before the caller gets the connection, so nothing is sent on it first.
    assert_eq!(phone.safe(&old_id), Some(false));
    conn.close(0u32.into(), b"");
    soon(serving).await.unwrap();
}

#[test]
fn every_endpoint_here_starts_from_the_quantum_safe_builder() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in fs::read_dir(src).unwrap().flatten().map(|e| e.path()) {
        if file.file_name().is_some_and(|n| n == "quantum.rs") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        assert!(
            !code.contains("Endpoint::builder("),
            "{} makes an endpoint of its own: use quantum::builder()",
            file.display()
        );
    }
}
