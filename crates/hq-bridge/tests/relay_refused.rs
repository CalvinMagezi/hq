//! A pairing ticket opened behind a relay that refuses the throwaway endpoint: the person gets the
//! reason, never a code that cannot work.

use std::net::Ipv4Addr;
use std::sync::Arc;

use hq_bridge::wire::Card;
use hq_bridge::{Joiner, OpenTicket, PairingSpec, Purpose, Registrar, RelayMode, Tuning};
use iroh::{RelayUrl, SecretKey};
use iroh_relay::server::{Access, AccessControl, ClientRequest, RelayConfig, Server, ServerConfig};

#[derive(Debug)]
struct RefuseAll;

impl AccessControl for RefuseAll {
    async fn on_connect(&self, _request: &ClientRequest) -> Access {
        Access::Deny {
            reason: Some("only registered devices".to_string()),
        }
    }
}

struct Nobody;

impl Registrar for Nobody {
    fn accept(&self, _joiner: &Joiner) -> anyhow::Result<Option<serde_json::Value>> {
        anyhow::bail!("nothing pairs in this test")
    }
}

/// A relay on loopback that admits no one, and its URL.
async fn refusing_relay() -> (Server, RelayUrl) {
    let mut config = ServerConfig::default();
    config.metrics_addr = None;
    let mut relay = RelayConfig::new((Ipv4Addr::LOCALHOST, 0));
    relay.access = Arc::new(RefuseAll);
    config.relay = Some(relay);
    let server = Server::spawn(config).await.unwrap();
    let url = format!("http://{}", server.http_addr().unwrap())
        .parse()
        .unwrap();
    (server, url)
}

fn spec(url: &RelayUrl, with_addrs: bool) -> PairingSpec {
    PairingSpec {
        purpose: Purpose::Pair,
        card: Card {
            id: SecretKey::generate().public().to_string(),
            name: "test machine".to_string(),
            relays: Vec::new(),
            addrs: Vec::new(),
        },
        registrar: Arc::new(Nobody),
        bind: vec!["127.0.0.1:0".parse().unwrap()],
        relay: RelayMode::custom([url.clone()]),
        with_addrs,
        advertise: Vec::new(),
        tuning: Tuning::default(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_relay_with_no_other_way_in_makes_no_code() {
    let (_relay, url) = refusing_relay().await;
    let Err(error) = OpenTicket::open(spec(&url, false)).await else {
        panic!("a code was made that no device could use");
    };
    let message = error.to_string();
    assert!(message.contains("refused this pairing"), "{message}");
    assert!(message.contains("only registered devices"), "{message}");
    assert!(message.contains("--relay default"), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_relay_is_left_out_of_a_code_that_has_addresses() {
    let (_relay, url) = refusing_relay().await;
    let open = OpenTicket::open(spec(&url, true)).await.unwrap();
    let note = open.note.clone().expect("the person is told");
    assert!(note.contains("same network"), "{note}");
    assert!(!open.ticket.link().is_empty());
    assert!(open.ticket.relays.is_empty(), "{:?}", open.ticket.relays);
}
