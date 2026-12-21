//! The hub lease between two paired machines, with real iroh endpoints on loopback: one machine
//! answers lease requests as a service, the other asks through `PeerVoter`, and a paired machine that
//! is not named cannot ask at all. The edge as a voter is covered in `hq-edge`'s `tests/hub.rs`.

use hq_bridge::{
    Bridge, BridgeConfig, Services,
    lease::{self, LeaseListener, PeerVoter, SERVICE},
    open_service,
};
use hq_db::{Database, bridge as peers};
use hq_lease::{Reply, Request, driver::VoterLink};
use iroh::RelayMode;
use std::{collections::BTreeMap, sync::Arc, time::Duration};

const GIVE_UP: Duration = Duration::from_secs(20);

async fn with_timeout<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(GIVE_UP, f)
        .await
        .expect("took too long")
}

struct Machine {
    bridge: Arc<Bridge>,
    db: Database,
    _dir: tempfile::TempDir,
}

impl Machine {
    async fn new(name: &str, services: Option<Services>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open_memory().unwrap();
        let bridge = Bridge::start_with_services(
            BridgeConfig {
                key: dir.path().join("bridge.key"),
                bind: vec!["127.0.0.1:0".parse().unwrap()],
                relay: RelayMode::Disabled,
                name: name.into(),
                with_addrs: true,
                advertise: vec![],
            },
            db.clone(),
            None,
            None,
            services,
        )
        .await
        .unwrap();
        Self {
            bridge: Arc::new(bridge),
            db,
            _dir: dir,
        }
    }

    fn id(&self) -> String {
        self.bridge.id().to_string()
    }

    fn knows(&self, other: &Machine) {
        let card = other.bridge.card();
        peers::add_peer(&self.db, &card.id, &card.name, &card.relays, &card.addrs).unwrap();
    }
}

#[tokio::test]
async fn a_paired_peer_votes_through_the_service_and_a_stranger_cannot() {
    // The voting machine: its own database, a loopback listener, the service offered to `mac` only.
    let mac = Machine::new("mac", None).await;
    let rogue = Machine::new("rogue", None).await;
    let voter = lease::open_voter(&Database::open_memory().unwrap()).unwrap();
    let listener = LeaseListener::serve(voter.clone()).await.unwrap();
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, [mac.bridge.id()].into());
    let note = Machine::new("note", Some(services)).await;
    for other in [&mac, &rogue] {
        note.knows(other);
        other.knows(&note);
    }

    let asked = PeerVoter::new(mac.bridge.clone(), note.id());
    let acquire = Request::Acquire {
        term: 1,
        node: "mac".into(),
    };
    let reply = with_timeout(asked.ask(&acquire)).await;
    assert!(
        matches!(reply, Some(Reply::Granted { term: 1, .. })),
        "{reply:?}"
    );

    // The vote is real: a peek over the wire and the voter itself both say the mac holds term 1.
    let seen = with_timeout(asked.ask(&Request::Peek)).await;
    assert!(
        matches!(&seen, Some(Reply::State { term: 1, holder: Some(h), .. }) if h == "mac"),
        "{seen:?}"
    );
    assert_eq!(voter.state().holder.as_deref(), Some("mac"));

    // A rival is refused while the lease is live, with who holds it.
    let rival = Request::Acquire {
        term: 2,
        node: "other".into(),
    };
    let denied = with_timeout(asked.ask(&rival)).await;
    assert!(
        matches!(&denied, Some(Reply::Denied { term: 1, holder: Some(h), .. }) if h == "mac"),
        "{denied:?}"
    );

    // A paired device that is not a hub candidate is told there is no such service.
    let conn = with_timeout(rogue.bridge.connect_service(&note.id()))
        .await
        .unwrap();
    let err = with_timeout(open_service(&conn, SERVICE))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no service called"), "{err}");
    assert_eq!(voter.state().term, 1, "the refused peer changed nothing");
}
