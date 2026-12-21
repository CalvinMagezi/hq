//! A second phone asking the hub for its web sign-in, with real iroh endpoints on loopback: a named
//! peer gets the token, a paired peer that is not named is told there is no such service, and a
//! hub with no token gives nothing.

use hq_bridge::{
    Bridge, BridgeConfig, Services,
    follow::{self, FollowListener},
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
async fn a_named_peer_gets_the_token_and_a_stranger_does_not() {
    let token = Arc::new(Mutex::new(Some("tok-one".to_string())));
    let source = {
        let token = token.clone();
        Arc::new(move || token.lock().unwrap().clone()) as follow::TokenSource
    };
    let listener = FollowListener::serve(source).await.unwrap();

    let note = Machine::new("note", None).await;
    let rogue = Machine::new("rogue", None).await;
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, [note.bridge.id()].into());
    let a32 = Machine::new("a32", Some(services)).await;
    for other in [&note, &rogue] {
        a32.knows(other);
        other.knows(&a32);
    }

    let grant = with_timeout(follow::fetch_grant(&note.bridge, &a32.id()))
        .await
        .unwrap();
    assert_eq!(grant.web_token, "tok-one");

    // A rotated token reaches the follower on its next ask.
    *token.lock().unwrap() = Some("tok-two".into());
    let grant = with_timeout(follow::fetch_grant(&note.bridge, &a32.id()))
        .await
        .unwrap();
    assert_eq!(grant.web_token, "tok-two");

    // A paired device the owner did not name is told there is no such service.
    let err = with_timeout(follow::fetch_grant(&rogue.bridge, &a32.id()))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("not agreed"),
        "the stranger is not told more than that: {err}"
    );

    // A hub with no token says so and gives nothing.
    *token.lock().unwrap() = None;
    let err = with_timeout(follow::fetch_grant(&note.bridge, &a32.id()))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no sign-in"), "{err}");
}

#[tokio::test]
async fn an_empty_list_offers_nothing() {
    let listener = FollowListener::serve(Arc::new(|| Some("t".into())))
        .await
        .unwrap();
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, Default::default());
    assert!(services.targets.is_empty());
    assert!(services.peers.is_empty());
}
