//! A standby asking the hub for its copy, over real iroh endpoints on loopback: a named peer is
//! answered, however big the answer, and a paired peer that is not named is told there is no such
//! service.

use hq_bridge::{
    Bridge, BridgeConfig, Services,
    replica::{self, ReplicaListener},
};
use hq_db::{Database, bridge as peers};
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
async fn a_named_peer_is_answered_and_a_paired_stranger_is_not() {
    let listener = ReplicaListener::serve(Arc::new(|ask: &[u8]| {
        // Far more than one stream buffer, as a round of a copy is.
        let mut answer = ask.to_vec();
        answer.resize(3 * 1024 * 1024, 9);
        answer
    }));

    let note = Machine::new("note", None).await;
    let rogue = Machine::new("rogue", None).await;
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, [note.bridge.id()].into());
    let hub = Machine::new("hub", Some(services)).await;
    for peer in [&note, &rogue] {
        peer.knows(&hub);
        hub.knows(peer);
    }

    let answer = with_timeout(replica::ask(&note.bridge, &hub.id(), b"what changed"))
        .await
        .unwrap();
    assert_eq!(answer.len(), 3 * 1024 * 1024);
    assert!(answer.starts_with(b"what changed"));

    let refused = with_timeout(replica::ask(&rogue.bridge, &hub.id(), b"what changed"))
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("has not agreed"), "{refused}");
}
