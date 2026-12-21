//! The edge as the third voter of the hub lease, and the one stable name that reaches whichever
//! device leads. The edge holds no keys and sees no plaintext here either: it keeps one small
//! record (the newest term it promised and who holds it), answers `hq/hub-lease/1` for registered
//! devices only, and routes `<alias>.<domain>` to the registered device that holds a live lease.
//! The rules are in the `hq-lease` crate; `docs/HUB_LEASE.md` says how they fit together.

use std::{path::Path, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use hq_lease::{FileStore, LEASE_ALPN, SharedVoter, Term, home::HOME_ALPN, wire};
use iroh::{
    Endpoint, EndpointId,
    endpoint::{Connection, QuicTransportConfig, ServerConfig},
};
use tokio::sync::{Semaphore, watch};

use crate::{home::Home, registry::Registry};

/// Lease connections served at once. The voters are three devices; this is for a reconnect storm.
const MAX_CONNECTIONS: usize = 16;
/// Home-relay notes served at once: a pool of their own, so notes can never crowd out a voter.
const MAX_HOME: usize = 4;
/// Handshakes in progress at once, whoever is at the other end. A stranger can hold all of these
/// for [`HANDSHAKE_TIMEOUT`], but a protocol permit is taken only after the peer is known to be
/// registered, so strangers cannot starve a voter or a home note once it is through.
const MAX_HANDSHAKES: usize = 32;
/// A peer that opened a connection but has not finished the handshake is dropped after this.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// A connection that opens no stream for this long is closed. A leader renews every 20 s.
const IDLE: Duration = Duration::from_secs(120);
/// The shortest time between two streams on one connection: a registered device cannot make the
/// edge write its record more than ten times a second.
const STREAM_GAP: Duration = Duration::from_millis(100);
/// Streams one connection may open in its life, so a stuck loop ends in a reconnect.
const MAX_STREAMS: u32 = 4096;
/// How often the routing view is brought up to date, so a lease that ran out stops routing within
/// this long even when nobody asked the edge anything.
const REFRESH: Duration = Duration::from_millis(500);
/// Streams a peer may have open at once on a connection it opened to the edge: a home-relay note
/// needs one, a lease request and its reply two.
const PEER_STREAMS: u32 = 2;
const HOME_STREAMS: u32 = 1;

/// How a connection a device opens to the edge is configured: only the streams its protocol
/// needs, windows far above the largest request (a lease line is 1 KiB) and below anything worth
/// buffering, no unidirectional streams and no datagrams.
pub(crate) fn peer_transport(hub: bool) -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_bidi_streams(if hub { PEER_STREAMS } else { HOME_STREAMS }.into())
        .max_concurrent_uni_streams(0u32.into())
        .stream_receive_window(4096u32.into())
        .datagram_receive_buffer_size(None)
        .build()
}

/// The device that holds a live lease, and the term it holds it at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leader {
    pub term: Term,
    pub id: EndpointId,
}

pub(crate) struct Hub {
    voter: Arc<SharedVoter>,
    /// The full name that reaches the leader, `<alias>.<domain>`.
    name: String,
    view: watch::Sender<Option<Leader>>,
}

impl Hub {
    /// Opens the record at `path`. A record that cannot be read stops the edge from starting: a
    /// voter that guessed "no promise" could vote twice for one term.
    pub(crate) fn open(path: &Path, alias: &str, domain: &str) -> Result<Arc<Self>> {
        let voter = SharedVoter::open_on_wall_clock(FileStore::new(path))
            .with_context(|| format!("the hub lease record {}", path.display()))?;
        let hub = Arc::new(Self {
            voter: Arc::new(voter),
            name: format!("{alias}.{domain}"),
            view: watch::Sender::new(None),
        });
        hub.publish();
        Ok(hub)
    }

    pub(crate) fn is_alias(&self, name: &str) -> bool {
        self.name == name
    }

    pub(crate) fn voter(&self) -> &Arc<SharedVoter> {
        &self.voter
    }

    /// The leader as of now. A holder that is not an endpoint id routes nowhere.
    pub(crate) fn current(&self) -> Option<Leader> {
        let (term, holder) = self.voter.live_holder()?;
        Some(Leader {
            term,
            id: holder.parse().ok()?,
        })
    }

    /// Brings the shared view up to date and wakes whoever waits for it to change.
    pub(crate) fn publish(&self) {
        let now = self.current();
        self.view.send_if_modified(|seen| {
            let changed = *seen != now;
            *seen = now;
            changed
        });
    }

    /// The leader now, and a handle that completes when that changes (the seat moved, or the
    /// lease ran out): a connection forwarded to the leader is cut when it does.
    pub(crate) fn follow(&self) -> (Option<Leader>, Follow) {
        self.publish();
        let rx = self.view.subscribe();
        let at_start = *rx.borrow();
        (at_start, Follow { rx, at_start })
    }
}

pub(crate) struct Follow {
    rx: watch::Receiver<Option<Leader>>,
    at_start: Option<Leader>,
}

impl Follow {
    pub(crate) async fn moved(&mut self) {
        let start = self.at_start;
        // An error means the edge is gone, which also ends the connection.
        let _ = self.rx.wait_for(|now| *now != start).await;
    }
}

/// Answers lease streams (when the hub is on) and home-relay notes from registered devices until
/// `shutdown`, and keeps the routing view fresh. Everything else that dials the edge's endpoint
/// is refused: the endpoint offers no other protocol.
pub(crate) async fn serve(
    endpoint: Endpoint,
    hub: Option<Arc<Hub>>,
    home: Arc<Home>,
    peers: Arc<ServerConfig>,
    registry: Arc<dyn Registry>,
    mut shutdown: watch::Receiver<bool>,
) {
    let handshakes = Arc::new(Semaphore::new(MAX_HANDSHAKES));
    let lease_slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let home_slots = Arc::new(Semaphore::new(MAX_HOME));
    let refresher = {
        let hub = hub.clone();
        async move {
            let Some(hub) = hub else {
                return std::future::pending::<()>().await;
            };
            loop {
                tokio::time::sleep(REFRESH).await;
                hub.publish();
            }
        }
    };
    tokio::pin!(refresher);
    loop {
        tokio::select! {
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { return };
                let Ok(shake) = handshakes.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let (hub, home, registry, peers) =
                    (hub.clone(), home.clone(), registry.clone(), peers.clone());
                let (lease_slots, home_slots) = (lease_slots.clone(), home_slots.clone());
                tokio::spawn(async move {
                    let Ok(accepting) = incoming.accept_with(peers) else {
                        return;
                    };
                    let Ok(Ok(conn)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, accepting).await else {
                        return;
                    };
                    // The handshake is over: its permit goes back, and the protocol's own is
                    // taken only for a peer on the list.
                    drop(shake);
                    if !registry.is_registered(&conn.remote_id()) {
                        conn.close(403u32.into(), b"not registered");
                        return;
                    }
                    if conn.alpn() == HOME_ALPN {
                        let Ok(_slot) = home_slots.try_acquire_owned() else {
                            conn.close(503u32.into(), b"busy");
                            return;
                        };
                        crate::home::serve_connection(conn, home, registry).await;
                    } else if let Some(hub) = &hub {
                        let Ok(_slot) = lease_slots.try_acquire_owned() else {
                            conn.close(503u32.into(), b"busy");
                            return;
                        };
                        serve_connection(conn, hub, &*registry).await;
                    } else {
                        conn.close(403u32.into(), b"no such service");
                    }
                });
            }
            () = &mut refresher => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn serve_connection(conn: Connection, hub: &Hub, registry: &dyn Registry) {
    if conn.alpn() != LEASE_ALPN || !registry.is_registered(&conn.remote_id()) {
        conn.close(403u32.into(), b"not a voter");
        return;
    }
    for _ in 0..MAX_STREAMS {
        let Ok(Ok((send, recv))) = tokio::time::timeout(IDLE, conn.accept_bi()).await else {
            break;
        };
        // A device removed from the list after it connected stops being served at its next stream.
        if !registry.is_registered(&conn.remote_id()) {
            conn.close(403u32.into(), b"not a voter");
            return;
        }
        if let Err(e) = wire::serve_stream(hub.voter(), recv, send).await {
            tracing::debug!("a lease stream was dropped: {e}");
        }
        hub.publish();
        tokio::time::sleep(STREAM_GAP).await;
    }
    conn.close(0u32.into(), b"done");
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_lease::{Reply, Request};
    use iroh::SecretKey;

    fn open(dir: &Path) -> Arc<Hub> {
        Hub::open(&dir.join("hub-lease.json"), "hq", "edge.example.com").unwrap()
    }

    #[test]
    fn the_alias_is_one_full_name_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let hub = open(dir.path());
        assert!(hub.is_alias("hq.edge.example.com"));
        assert!(!hub.is_alias("hq.edge.example.org"));
        assert!(!hub.is_alias("x.hq.edge.example.com"));
    }

    #[test]
    fn the_leader_is_the_holder_of_a_live_lease_and_only_a_real_endpoint_id() {
        let dir = tempfile::tempdir().unwrap();
        let hub = open(dir.path());
        assert_eq!(hub.current(), None);
        let id = SecretKey::generate().public();
        hub.voter().handle(&Request::Acquire {
            term: 1,
            node: id.to_string(),
        });
        assert_eq!(hub.current(), Some(Leader { term: 1, id }));
        // A node name that is not an endpoint id holds a seat but routes nowhere.
        let dir2 = tempfile::tempdir().unwrap();
        let other = open(dir2.path());
        other.voter().handle(&Request::Acquire {
            term: 1,
            node: "laptop".into(),
        });
        assert_eq!(other.current(), None);
    }

    #[test]
    fn the_promise_is_kept_across_a_restart_and_a_damaged_record_stops_the_edge() {
        let dir = tempfile::tempdir().unwrap();
        let id = SecretKey::generate().public();
        let first = open(dir.path());
        let reply = first.voter().handle(&Request::Acquire {
            term: 3,
            node: id.to_string(),
        });
        assert!(matches!(reply, Reply::Granted { term: 3, .. }));
        drop(first);
        let again = open(dir.path());
        assert_eq!(again.current().map(|l| l.term), Some(3));
        let rival = again.voter().handle(&Request::Acquire {
            term: 4,
            node: "x".into(),
        });
        assert!(matches!(rival, Reply::Denied { term: 3, .. }));

        std::fs::write(dir.path().join("hub-lease.json"), "{ nope").unwrap();
        assert!(Hub::open(&dir.path().join("hub-lease.json"), "hq", "edge.example.com").is_err());
    }

    #[tokio::test]
    async fn following_the_leader_completes_when_the_seat_moves() {
        let dir = tempfile::tempdir().unwrap();
        let hub = open(dir.path());
        let (a, b) = (
            SecretKey::generate().public(),
            SecretKey::generate().public(),
        );
        hub.voter().handle(&Request::Acquire {
            term: 1,
            node: a.to_string(),
        });
        let (leader, mut follow) = hub.follow();
        assert_eq!(leader.map(|l| l.id), Some(a));
        hub.voter().handle(&Request::Release {
            term: 1,
            node: a.to_string(),
        });
        hub.voter().handle(&Request::Acquire {
            term: 2,
            node: b.to_string(),
        });
        hub.publish();
        tokio::time::timeout(Duration::from_secs(2), follow.moved())
            .await
            .expect("the seat moved, so the follower is told");
    }
}
