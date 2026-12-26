//! A name sent to several devices: the visitor reaches the first one that answers.

mod common;

use std::{sync::atomic::Ordering, time::Duration};

use common::*;
use hq_edge::{Devices, device_label};
use iroh::SecretKey;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

const SECOND: Duration = Duration::from_secs(1);
const NAME: &str = "site.example.org";

/// A rig with `NAME` sent to `keys` in order, and a one second failover.
async fn chain_rig(keys: &[&SecretKey], tune: impl FnOnce(&mut hq_edge::EdgeConfig)) -> Rig {
    let labels: Vec<String> = keys.iter().map(|k| device_label(&k.public())).collect();
    let ids: Vec<_> = keys.iter().map(|k| k.public()).collect();
    rig(&ids, |config| {
        config.domains.insert(NAME.into(), Devices::Chain(labels));
        config.limits.failover_secs = 1;
        tune(config);
    })
    .await
}

async fn start(rig: &Rig, key: &SecretKey, behavior: Behavior) -> Device {
    let (acceptor, _) = tls_pair(NAME, &[]);
    start_device(key.clone(), &rig.relay_url, rig.edge_id, behavior, acceptor).await
}

/// One visitor who gets a first byte back. Returns the open connection and how long it took.
async fn visit(rig: &Rig) -> (TcpStream, Duration) {
    let started = std::time::Instant::now();
    let mut tcp = rig.connect().await;
    tcp.write_all(&client_hello(NAME)).await.unwrap();
    let mut first = [0u8; 1];
    tokio::time::timeout(15 * SECOND, tcp.read_exact(&mut first))
        .await
        .expect("no device answered")
        .expect("closed without an answer");
    (tcp, started.elapsed())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_device_listed_serves_while_it_answers() {
    let (a, b) = (SecretKey::generate(), SecretKey::generate());
    let rig = chain_rig(&[&a, &b], |_| {}).await;
    let first = start(&rig, &a, Behavior::Greet).await;
    let second = start(&rig, &b, Behavior::Greet).await;
    for _ in 0..3 {
        visit(&rig).await;
    }
    assert_eq!((first.streams(), second.streams()), (3, 0));
    assert_eq!(rig.edge.stats().failed_over, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_closes_without_a_byte_hands_the_visitor_on() {
    // What a device with no certificate yet, or no order pending, does.
    let (a, b) = (SecretKey::generate(), SecretKey::generate());
    let rig = chain_rig(&[&a, &b], |_| {}).await;
    let first = start(&rig, &a, Behavior::Refuse).await;
    let second = start(&rig, &b, Behavior::Greet).await;
    visit(&rig).await;
    visit(&rig).await;
    // It is asked again each time: refusing is not being down.
    assert_eq!((first.streams(), second.streams()), (2, 2));
    assert_eq!(rig.edge.stats().failed_over, 2);
    assert_eq!(rig.edge.stats().dial_failed, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn when_every_device_refuses_the_visitor_is_closed_with_nothing() {
    let (a, b) = (SecretKey::generate(), SecretKey::generate());
    let rig = chain_rig(&[&a, &b], |_| {}).await;
    let first = start(&rig, &a, Behavior::Refuse).await;
    let second = start(&rig, &b, Behavior::Refuse).await;
    let mut tcp = rig.connect().await;
    tcp.write_all(&client_hello(NAME)).await.unwrap();
    let (got, _) = read_until_closed(&mut tcp, 10 * SECOND).await;
    assert!(got.is_empty());
    assert_eq!((first.streams(), second.streams()), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_that_dies_moves_visitors_to_the_next_device() {
    let (a, b) = (SecretKey::generate(), SecretKey::generate());
    let rig = chain_rig(&[&a, &b], |_| {}).await;
    let first = start(&rig, &a, Behavior::Greet).await;
    let second = start(&rig, &b, Behavior::Greet).await;
    visit(&rig).await;
    assert_eq!(first.streams(), 1);

    // The lid closes: the connection looks open and nothing on it answers again.
    first.silent_upto.store(u64::MAX, Ordering::SeqCst);
    let (_, took) = visit(&rig).await;
    assert_eq!(second.streams(), 1);
    assert!(took < 5 * SECOND, "the first visitor waited {took:?}");

    // Nobody after waits for the device that is down.
    let (_, took) = visit(&rig).await;
    assert_eq!(second.streams(), 2);
    assert!(took < SECOND, "a later visitor waited {took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_away_gets_its_place_back() {
    let (a, b) = (SecretKey::generate(), SecretKey::generate());
    let rig = chain_rig(&[&a, &b], |_| {}).await;
    let second = start(&rig, &b, Behavior::Greet).await;
    visit(&rig).await;
    assert_eq!(second.streams(), 1);
    assert_eq!(rig.edge.stats().dial_failed, 1);

    let first = start(&rig, &a, Behavior::Greet).await;
    // Visitors set the probe going; none of them waits for it.
    let deadline = std::time::Instant::now() + 30 * SECOND;
    while first.streams() == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "it never got its place back"
        );
        visit(&rig).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_device_spills_over_to_the_next() {
    let (a, b) = (SecretKey::generate(), SecretKey::generate());
    let rig = chain_rig(&[&a, &b], |config| {
        config.limits.max_connections_per_device = 1;
    })
    .await;
    let first = start(&rig, &a, Behavior::Greet).await;
    let second = start(&rig, &b, Behavior::Greet).await;
    let _held = visit(&rig).await;
    let _other = visit(&rig).await;
    assert_eq!((first.streams(), second.streams()), (1, 1));
    assert_eq!(rig.edge.stats().device_busy, 1);
}
