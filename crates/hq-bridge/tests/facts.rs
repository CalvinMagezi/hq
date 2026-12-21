//! One device asking a paired one for its facts report, with real iroh endpoints on loopback: a named
//! peer gets the report as it is at that ask, a paired peer that is not named is told there is no such
//! service, and a device with nothing to say yet is an error the asker can keep its old facts through.

use hq_bridge::{
    Bridge, BridgeConfig, Services,
    facts::{self, FactsListener, FactsSource},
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
async fn a_named_peer_gets_the_report_as_it_is_and_a_stranger_does_not() {
    let report = Arc::new(Mutex::new(
        br#"{"schema":1,"platform":"android","taken_at":5}"#.to_vec(),
    ));
    let source: FactsSource = {
        let report = report.clone();
        Arc::new(move || report.lock().unwrap().clone())
    };
    let listener = FactsListener::serve(source).await.unwrap();

    let a32 = Machine::new("a32", None).await;
    let rogue = Machine::new("rogue", None).await;
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, [a32.bridge.id()].into());
    let note = Machine::new("note", Some(services)).await;
    for other in [&a32, &rogue] {
        note.knows(other);
        other.knows(&note);
    }

    let got = with_timeout(facts::fetch_facts(&a32.bridge, &note.id()))
        .await
        .unwrap();
    assert!(String::from_utf8(got).unwrap().contains("\"taken_at\":5"));

    // The next ask hears the change.
    *report.lock().unwrap() = br#"{"schema":1,"platform":"android","taken_at":9}"#.to_vec();
    let got = with_timeout(facts::fetch_facts(&a32.bridge, &note.id()))
        .await
        .unwrap();
    assert!(String::from_utf8(got).unwrap().contains("\"taken_at\":9"));

    let err = with_timeout(facts::fetch_facts(&rogue.bridge, &note.id()))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not agreed"), "{err}");
}

#[tokio::test]
async fn a_device_with_nothing_to_say_is_an_error_not_an_empty_report() {
    let listener = FactsListener::serve(Arc::new(Vec::new)).await.unwrap();
    let a32 = Machine::new("a32", None).await;
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, [a32.bridge.id()].into());
    let note = Machine::new("note", Some(services)).await;
    note.knows(&a32);
    a32.knows(&note);
    let err = with_timeout(facts::fetch_facts(&a32.bridge, &note.id()))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("nothing to say"), "{err}");
}

#[tokio::test]
async fn an_empty_list_offers_nothing() {
    let listener = FactsListener::serve(Arc::new(Vec::new)).await.unwrap();
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, Default::default());
    assert!(services.targets.is_empty());
    assert!(services.peers.is_empty());
}
