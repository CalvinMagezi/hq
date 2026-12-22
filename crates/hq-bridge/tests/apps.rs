//! One device asking a paired one for its apps, with real iroh endpoints on loopback: a named
//! peer gets the report as it is at that ask, a paired peer that is not named is told there is no such
//! service, and a device with nothing to say yet is an error the asker can keep its old facts through.

use hq_bridge::{
    Bridge, BridgeConfig, Services,
    apps::{self, AppsListener, AppsSource},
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
async fn a_named_peer_gets_the_kind_it_asked_for_and_a_stranger_does_not() {
    let source: AppsSource = Arc::new(|kind| {
        format!(r#"{{"kind":"{kind}","at":5,"apps":[{{"name":"Maps"}}]}}"#).into_bytes()
    });
    let listener = AppsListener::serve(source).await.unwrap();

    let a32 = Machine::new("a32", None).await;
    let rogue = Machine::new("rogue", None).await;
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, [a32.bridge.id()].into());
    let note = Machine::new("note", Some(services)).await;
    for other in [&a32, &rogue] {
        note.knows(other);
        other.knows(&note);
    }

    let got = with_timeout(apps::fetch_apps(&a32.bridge, &note.id(), "recent"))
        .await
        .unwrap();
    assert!(
        String::from_utf8(got)
            .unwrap()
            .contains("\"kind\":\"recent\"")
    );
    let got = with_timeout(apps::fetch_apps(&a32.bridge, &note.id(), "installed"))
        .await
        .unwrap();
    assert!(
        String::from_utf8(got)
            .unwrap()
            .contains("\"kind\":\"installed\"")
    );

    let err = with_timeout(apps::fetch_apps(&rogue.bridge, &note.id(), "recent"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not agreed"), "{err}");
}

#[tokio::test]
async fn only_recent_and_installed_can_be_asked_and_nothing_to_say_is_an_error() {
    let a32 = Machine::new("a32", None).await;
    let err = apps::fetch_apps(&a32.bridge, &a32.id(), "running")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("recent or installed"), "{err}");

    let listener = AppsListener::serve(Arc::new(|_| Vec::new())).await.unwrap();
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, [a32.bridge.id()].into());
    let note = Machine::new("note", Some(services)).await;
    note.knows(&a32);
    a32.knows(&note);
    let err = with_timeout(apps::fetch_apps(&a32.bridge, &note.id(), "recent"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("could not say"), "{err}");
}

#[tokio::test]
async fn an_empty_list_offers_nothing() {
    let listener = AppsListener::serve(Arc::new(|_| Vec::new())).await.unwrap();
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, Default::default());
    assert!(services.targets.is_empty());
    assert!(services.peers.is_empty());
}
