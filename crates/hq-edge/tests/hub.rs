//! The edge as a voter of the hub lease and the one name that reaches the leader, end to end on
//! loopback: two registered devices behind the relay, each able to lead, and a TLS client that only
//! knows the alias.

mod common;

use std::{sync::atomic::Ordering, time::Duration};

use common::*;
use hq_edge::{EDGE_ALPN, Registered, revoke_device};
use hq_lease::{LEASE_ALPN, Reply, Request, wire};
use iroh::{EndpointAddr, SecretKey};
use tokio::io::AsyncReadExt;

const SECOND: Duration = Duration::from_secs(1);
const ALIAS: &str = "hq.edge.test";

struct World {
    rig: Rig,
    a: Device,
    b: Device,
    connector: tokio_rustls::TlsConnector,
}

/// Two devices that both serve a certificate for the alias, behind an edge whose hub is on.
async fn world(behavior: Behavior) -> World {
    let (ka, kb) = (SecretKey::generate(), SecretKey::generate());
    let rig = rig(&[ka.public(), kb.public()], |c| {
        c.hub.enabled = true;
        c.hub.alias = "hq".into();
    })
    .await;
    let (acceptor, connector) = tls_pair(ALIAS, &[]);
    let a = start_device(ka, &rig.relay_url, rig.edge_id, behavior, acceptor.clone()).await;
    let b = start_device(kb, &rig.relay_url, rig.edge_id, behavior, acceptor).await;
    World {
        rig,
        a,
        b,
        connector,
    }
}

/// One request to the edge's voter, from `device`, over the relay.
async fn ask(rig: &Rig, device: &Device, req: Request) -> Reply {
    let addr = EndpointAddr::new(rig.edge_id).with_relay_url(rig.relay_url.clone());
    let conn = tokio::time::timeout(10 * SECOND, device.endpoint.connect(addr, LEASE_ALPN))
        .await
        .expect("dialing the edge timed out")
        .expect("the edge accepts the lease protocol from a registered device");
    let (send, recv) = conn.open_bi().await.unwrap();
    wire::ask_stream(&req, recv, send).await.unwrap()
}

fn acquire(term: u64, device: &Device) -> Request {
    Request::Acquire {
        term,
        node: device.id().to_string(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_registered_device_votes_through_the_relay_and_a_rival_is_turned_away() {
    let w = world(Behavior::Http).await;
    let granted = ask(&w.rig, &w.a, acquire(1, &w.a)).await;
    assert!(
        matches!(granted, Reply::Granted { term: 1, .. }),
        "{granted:?}"
    );
    let denied = ask(&w.rig, &w.b, acquire(2, &w.b)).await;
    match denied {
        Reply::Denied {
            term,
            holder,
            held_ms,
        } => {
            assert_eq!(term, 1);
            assert_eq!(holder, Some(w.a.id().to_string()));
            assert!(held_ms > 0);
        }
        other => panic!("a live lease was taken: {other:?}"),
    }
    let leader = w.rig.edge.leader().expect("the edge knows who leads");
    assert_eq!((leader.term, leader.id), (1, w.a.id()));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_alias_reaches_the_device_that_holds_the_lease_and_follows_it() {
    let w = world(Behavior::Http).await;
    ask(&w.rig, &w.a, acquire(1, &w.a)).await;
    let (response, _) = https_get(w.rig.addr(), &w.connector, ALIAS).await;
    assert!(response.ends_with(BODY), "{response:?}");
    assert_eq!((w.a.streams(), w.b.streams()), (1, 0));

    // A planned switch: A gives the seat up, B takes the next term. The same name now goes to B.
    let release = Request::Release {
        term: 1,
        node: w.a.id().to_string(),
    };
    assert_eq!(ask(&w.rig, &w.a, release).await, Reply::Released);
    ask(&w.rig, &w.b, acquire(2, &w.b)).await;
    eventually(5 * SECOND, "the edge to follow the seat", || {
        w.rig.edge.leader().is_some_and(|l| l.id == w.b.id())
    })
    .await;
    let (response, _) = https_get(w.rig.addr(), &w.connector, ALIAS).await;
    assert!(response.ends_with(BODY), "{response:?}");
    assert_eq!((w.a.streams(), w.b.streams()), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_leader_the_alias_is_closed_like_any_unknown_name() {
    let w = world(Behavior::Http).await;
    let mut tcp = w.rig.connect().await;
    tokio::io::AsyncWriteExt::write_all(&mut tcp, &client_hello(ALIAS))
        .await
        .unwrap();
    let (got, _) = read_until_closed(&mut tcp, 6 * SECOND).await;
    assert!(got.is_empty(), "a closed name answers nothing");
    assert_eq!(w.rig.edge.stats().alias_no_leader, 1);
    assert_eq!((w.a.streams(), w.b.streams()), (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_to_the_old_leader_is_cut_when_the_seat_moves() {
    let w = world(Behavior::Greet).await;
    ask(&w.rig, &w.a, acquire(1, &w.a)).await;
    let mut client = w.rig.connect().await;
    tokio::io::AsyncWriteExt::write_all(&mut client, &client_hello(ALIAS))
        .await
        .unwrap();
    let mut greeting = [0u8; 1];
    tokio::time::timeout(10 * SECOND, client.read_exact(&mut greeting))
        .await
        .expect("the leader greets")
        .unwrap();
    assert!(
        stays_open(&mut client, SECOND).await,
        "still open while A leads"
    );

    let release = Request::Release {
        term: 1,
        node: w.a.id().to_string(),
    };
    ask(&w.rig, &w.a, release).await;
    ask(&w.rig, &w.b, acquire(2, &w.b)).await;
    let (_, took) = read_until_closed(&mut client, 5 * SECOND).await;
    assert!(took < 5 * SECOND, "cut after {took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_lease_protocol_is_served_and_only_to_registered_devices() {
    let w = world(Behavior::Http).await;
    let addr = EndpointAddr::new(w.rig.edge_id).with_relay_url(w.rig.relay_url.clone());
    let wrong =
        tokio::time::timeout(10 * SECOND, w.a.endpoint.connect(addr.clone(), EDGE_ALPN)).await;
    assert!(
        !matches!(wrong, Ok(Ok(_))),
        "another protocol must not reach the edge"
    );

    // A device taken off the list is not served, even though it was before.
    ask(&w.rig, &w.a, acquire(1, &w.a)).await;
    revoke_device(&w.rig.list, &w.a.id()).unwrap();
    // The list is re-read about once a second.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let attempt = tokio::time::timeout(10 * SECOND, async {
        let conn = w.a.endpoint.connect(addr, LEASE_ALPN).await.ok()?;
        let (send, recv) = conn.open_bi().await.ok()?;
        wire::ask_stream(&Request::Peek, recv, send).await.ok()
    })
    .await;
    assert!(
        matches!(attempt, Ok(None) | Err(_)),
        "a removed device got an answer: {attempt:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edge_with_the_hub_off_serves_no_lease_and_has_no_alias() {
    let key = SecretKey::generate();
    let rig = rig(&[key.public()], |_| {}).await;
    let (acceptor, _) = tls_pair(&name_of(&key.public()), &[]);
    let device = start_device(key, &rig.relay_url, rig.edge_id, Behavior::Http, acceptor).await;
    let addr = EndpointAddr::new(rig.edge_id).with_relay_url(rig.relay_url.clone());
    let attempt = tokio::time::timeout(8 * SECOND, device.endpoint.connect(addr, LEASE_ALPN)).await;
    assert!(!matches!(attempt, Ok(Ok(_))));
    let mut tcp = rig.connect().await;
    tokio::io::AsyncWriteExt::write_all(&mut tcp, &client_hello(ALIAS))
        .await
        .unwrap();
    let (got, _) = read_until_closed(&mut tcp, 6 * SECOND).await;
    assert!(got.is_empty());
    assert_eq!(device.strangers.load(Ordering::SeqCst), 0);
    let _ = Registered {
        id: device.id(),
        relay: None,
    };
}
