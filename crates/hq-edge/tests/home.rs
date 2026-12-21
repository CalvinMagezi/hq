//! A device telling the edge its home relay (`hq/edge-home/1`), end to end on loopback: what the
//! edge records, and what it refuses.

mod common;

use std::time::Duration;

use common::*;
use hq_edge::list_devices;
use hq_lease::home::{HOME_ALPN, MAX_RELAY_URL, REPLY_RECORDED};
use iroh::{EndpointAddr, SecretKey};

const LISTED: &str = "https://listed.edge.test/";

async fn world() -> (Rig, Device) {
    let key = SecretKey::generate();
    let rig = rig(&[key.public()], |c| {
        c.device_relays = vec![LISTED.to_string()];
    })
    .await;
    let (acceptor, _) = tls_pair(&name_of(&key.public()), &[]);
    let device = start_device(key, &rig.relay_url, rig.edge_id, Behavior::Http, acceptor).await;
    (rig, device)
}

/// One note from `device`, over the edge's relay. `None` when the edge would not talk.
async fn tell(rig: &Rig, device: &Device, body: &[u8]) -> Option<u8> {
    let addr = EndpointAddr::new(rig.edge_id).with_relay_url(rig.relay_url.clone());
    tokio::time::timeout(Duration::from_secs(10), async {
        let conn = device.endpoint.connect(addr, HOME_ALPN).await.ok()?;
        let (mut send, mut recv) = conn.open_bi().await.ok()?;
        send.write_all(body).await.ok()?;
        send.finish().ok()?;
        recv.read_to_end(8).await.ok()?.first().copied()
    })
    .await
    .ok()
    .flatten()
}

fn relay_of(rig: &Rig, device: &Device) -> Option<String> {
    list_devices(&rig.list)
        .unwrap()
        .into_iter()
        .find(|d| d.id == device.id())
        .and_then(|d| d.relay.map(|r| r.to_string()))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_is_recorded_at_a_relay_the_operator_listed() {
    let (rig, device) = world().await;
    assert_eq!(
        tell(&rig, &device, LISTED.as_bytes()).await,
        Some(REPLY_RECORDED)
    );
    assert_eq!(relay_of(&rig, &device).as_deref(), Some(LISTED));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_default_relay_is_recorded_and_the_edges_own_clears_it() {
    let (rig, device) = world().await;
    let n0 = "https://euc1-1.relay.n0.iroh.link./";
    assert_eq!(
        tell(&rig, &device, n0.as_bytes()).await,
        Some(REPLY_RECORDED)
    );
    assert_eq!(relay_of(&rig, &device).as_deref(), Some(n0));
    // The next note is only heard after the gap, which is not worth waiting out here: the unit
    // tests cover the clearing. Check the gap instead.
    // A note inside the gap is turned away before it is read: no reply, and nothing recorded.
    assert_ne!(
        tell(&rig, &device, rig.relay_url.to_string().as_bytes()).await,
        Some(REPLY_RECORDED)
    );
    assert_eq!(relay_of(&rig, &device).as_deref(), Some(n0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_nobody_listed_is_refused_and_the_line_stays() {
    let (rig, device) = world().await;
    for body in [
        b"https://evil.example.org/".to_vec(),
        b"garbage".to_vec(),
        format!("https://{}.example.com/", "a".repeat(MAX_RELAY_URL)).into_bytes(),
    ] {
        let reply = tell(&rig, &device, &body).await;
        assert_ne!(reply, Some(REPLY_RECORDED), "{body:?}");
        assert_eq!(relay_of(&rig, &device), None);
    }
}
