//! The device's half of the home-relay note (`hq_lease::home`): it tells the edge it registered
//! with which relay it is reachable through, at start and whenever that changes, so the edge
//! dials the right one. The edge decides what to record; a refusal or an old edge that does not
//! know the protocol is not an error worth more than a log line, and the device keeps working
//! as before.

use std::{collections::HashMap, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use hq_db::{Database, bridge as peers};
use hq_lease::home::{HOME_ALPN, REPLY_RECORDED, encode};
use iroh::{Endpoint, EndpointAddr, EndpointId, Watcher};
use tokio::task::JoinSet;

use crate::join::target_from;

/// How long one note may take, dial and reply included.
const TIMEOUT: Duration = Duration::from_secs(15);
/// How long to wait before looking again when nothing changed. The edge also limits how often it
/// listens, so a failed note is not hurried.
const RETRY: Duration = Duration::from_secs(60);
/// The least time between two attempts, however often the address changes (an IP flap wakes the
/// watcher), and so between two failed notes.
const MIN_GAP: Duration = Duration::from_secs(30);
/// How long a note is remembered as done. After this it is sent again, so an edge list that was
/// restored or re-added with a stale line is repaired.
const REFRESH: Duration = Duration::from_secs(10 * 60);

/// Runs until the endpoint closes. Spawned once per bridge. Every registered edge is told, each
/// on its own record, so that one that is not answering does not stand for the others.
pub(crate) async fn keep_edge_told(endpoint: Endpoint, db: Database) {
    let mut addr = endpoint.watch_addr();
    let closed = endpoint.closed();
    tokio::pin!(closed);
    // What each edge last accepted, by edge id: the relay, and when.
    let mut told: HashMap<String, (String, tokio::time::Instant)> = HashMap::new();
    loop {
        let started = tokio::time::Instant::now();
        told.retain(|_, (_, at)| at.elapsed() < REFRESH);
        let relay = addr.get().relay_urls().next().map(ToString::to_string);
        if let Some(relay) = relay {
            match unheard(&db, &relay, &told).await {
                Ok(edges) => {
                    let mut notes = JoinSet::new();
                    for edge in edges {
                        notes.spawn(note(endpoint.clone(), edge, relay.clone()));
                    }
                    while let Some(Ok((id, result))) = notes.join_next().await {
                        match result {
                            Ok(()) => {
                                told.insert(id, (relay.clone(), tokio::time::Instant::now()));
                            }
                            Err(e) => {
                                tracing::debug!("an edge was not told this device's relay: {e:#}")
                            }
                        }
                    }
                }
                Err(e) => tracing::debug!("the edges could not be read: {e:#}"),
            }
        }
        // Woken by a relay change, and otherwise by the clock: that is also how an edge
        // registered after start, or a failed note, is picked up (one read per round).
        let alive = tokio::select! {
            r = addr.updated() => r.is_ok(),
            () = tokio::time::sleep(RETRY) => true,
            _ = &mut closed => false,
        };
        if !alive {
            return;
        }
        // A wake-up that came sooner than the gap waits out the rest of it.
        tokio::select! {
            () = tokio::time::sleep_until(started + MIN_GAP) => {}
            _ = &mut closed => return,
        }
    }
}

/// The registered edges that do not have `relay` yet.
async fn unheard(
    db: &Database,
    relay: &str,
    told: &HashMap<String, (String, tokio::time::Instant)>,
) -> Result<Vec<peers::EdgeRecord>> {
    let db = db.clone();
    let mut edges = tokio::task::spawn_blocking(move || peers::edges(&db)).await??;
    edges.retain(|edge| told.get(&edge.id).is_none_or(|(last, _)| last != relay));
    Ok(edges)
}

/// Sends one edge the note, and says which edge it was.
async fn note(endpoint: Endpoint, edge: peers::EdgeRecord, relay: String) -> (String, Result<()>) {
    let result = async {
        let body = encode(&relay).ok_or_else(|| anyhow!("the relay URL is too long to send"))?;
        let id: EndpointId = edge.id.parse().map_err(|_| anyhow!("bad edge id"))?;
        let relays: Vec<String> = edge.relay.into_iter().collect();
        let target = target_from(id, &relays, &[])?;
        ask(&endpoint, target, body).await
    }
    .await;
    (edge.id, result)
}

/// One note to `target`: connect, send the URL, read the verdict.
async fn ask(endpoint: &Endpoint, target: EndpointAddr, body: &[u8]) -> Result<()> {
    let exchange = async {
        let conn = endpoint.connect(target, HOME_ALPN).await?;
        let (mut send, mut recv) = conn.open_bi().await?;
        send.write_all(body).await?;
        send.finish()?;
        let reply = recv.read_to_end(1).await?;
        conn.close(0u32.into(), b"done");
        Ok::<_, anyhow::Error>(reply)
    };
    let reply = tokio::time::timeout(TIMEOUT, exchange)
        .await
        .context("the edge did not answer in time")??;
    if reply.as_slice() != [REPLY_RECORDED] {
        bail!("the edge did not record the relay");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_lease::home::REPLY_REFUSED;
    use iroh::{RelayMode, SecretKey, endpoint::presets};
    use std::sync::{Arc, Mutex};

    async fn endpoint(alpns: Vec<Vec<u8>>) -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .secret_key(SecretKey::generate())
            .relay_mode(RelayMode::Disabled)
            .clear_ip_transports()
            .alpns(alpns)
            .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
            .unwrap()
            .bind()
            .await
            .unwrap()
    }

    /// An edge that answers every note with `reply` and keeps what it was sent.
    async fn edge(reply: u8) -> (EndpointAddr, Arc<Mutex<Vec<Vec<u8>>>>) {
        let ep = endpoint(vec![HOME_ALPN.to_vec()]).await;
        let addr = EndpointAddr::new(ep.id()).with_ip_addr(ep.bound_sockets()[0]);
        let got = Arc::new(Mutex::new(Vec::new()));
        let seen = got.clone();
        tokio::spawn(async move {
            while let Some(incoming) = ep.accept().await {
                let Ok(conn) = incoming.await else { continue };
                let Ok((mut send, mut recv)) = conn.accept_bi().await else {
                    continue;
                };
                let body = recv.read_to_end(1024).await.unwrap();
                seen.lock().unwrap().push(body);
                send.write_all(&[reply]).await.unwrap();
                send.finish().unwrap();
                let _ = send.stopped().await;
            }
        });
        (addr, got)
    }

    #[tokio::test]
    async fn the_note_carries_the_relay_and_only_a_recorded_reply_counts() {
        let device = endpoint(vec![]).await;
        let url = "https://relay.example.com/";
        let (addr, got) = edge(REPLY_RECORDED).await;
        ask(&device, addr, url.as_bytes()).await.unwrap();
        assert_eq!(got.lock().unwrap().as_slice(), [url.as_bytes().to_vec()]);

        let (addr, _) = edge(REPLY_REFUSED).await;
        assert!(ask(&device, addr, url.as_bytes()).await.is_err());
    }

    #[tokio::test]
    async fn an_edge_that_does_not_know_the_protocol_is_an_error_not_a_hang() {
        let device = endpoint(vec![]).await;
        let old = endpoint(vec![b"hq/edge/1".to_vec()]).await;
        let addr = EndpointAddr::new(old.id()).with_ip_addr(old.bound_sockets()[0]);
        assert!(
            ask(&device, addr, b"https://relay.example.com/")
                .await
                .is_err()
        );
    }
}
