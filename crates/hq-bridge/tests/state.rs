//! One phone asking the other how it is (battery, charger, goodbye), with real iroh endpoints on
//! loopback: a named peer gets the state as it is at that ask, and a paired peer that is not named
//! is told there is no such service.

use hq_bridge::{
    Bridge, BridgeConfig, Services,
    state::{self, State, StateListener},
};
use hq_db::{Database, bridge as peers};
use iroh::RelayMode;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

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
async fn a_named_peer_hears_how_the_phone_is_and_a_stranger_does_not() {
    let now = Arc::new(Mutex::new(State {
        v: 1,
        battery_percent: Some(80),
        on_charger: Some(true),
        goodbye: false,
    }));
    let source = {
        let now = now.clone();
        Arc::new(move || *now.lock().unwrap()) as state::StateSource
    };
    let listener = StateListener::serve(source).await.unwrap();

    let note = Machine::new("note", None).await;
    let rogue = Machine::new("rogue", None).await;
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, [note.bridge.id()].into());
    let a32 = Machine::new("a32", Some(services)).await;
    for other in [&note, &rogue] {
        a32.knows(other);
        other.knows(&a32);
    }

    let got = with_timeout(state::fetch_state(&note.bridge, &a32.id()))
        .await
        .unwrap();
    assert_eq!(got.battery_percent, Some(80));

    // The next ask hears the change, including a goodbye and a reading that went missing.
    *now.lock().unwrap() = State {
        v: 1,
        battery_percent: None,
        on_charger: None,
        goodbye: true,
    };
    let got = with_timeout(state::fetch_state(&note.bridge, &a32.id()))
        .await
        .unwrap();
    assert!(got.goodbye && got.battery_percent.is_none());

    let err = with_timeout(state::fetch_state(&rogue.bridge, &a32.id()))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not agreed"), "{err}");
}

#[tokio::test]
async fn an_empty_list_offers_nothing() {
    let listener = StateListener::serve(Arc::new(State::unknown))
        .await
        .unwrap();
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, Default::default());
    assert!(services.targets.is_empty());
    assert!(services.peers.is_empty());
}
