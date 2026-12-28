//! One phone asking the other to let go of HQ, with real iroh endpoints on loopback: a named peer
//! gets the answer the holder's responder gives, a stranger is told there is no such service, and
//! a second ask while one is running is refused.

use hq_bridge::{
    Bridge, BridgeConfig, Services,
    handover::{self, HandoverListener, Reply, Responder},
};
use hq_db::{Database, bridge as peers};
use iroh::RelayMode;
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::Notify;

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
async fn a_named_peer_is_answered_once_the_holder_is_done_and_a_stranger_is_not() {
    let asked = Arc::new(AtomicUsize::new(0));
    let responder: Responder = {
        let asked = asked.clone();
        Arc::new(move || {
            let asked = asked.clone();
            Box::pin(async move {
                let n = asked.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(50)).await;
                if n == 0 {
                    Reply::done()
                } else {
                    Reply::refused("no backup key")
                }
            })
        })
    };
    let listener = HandoverListener::serve(responder);

    let note = Machine::new("note", None).await;
    let rogue = Machine::new("rogue", None).await;
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, [note.bridge.id()].into());
    let a32 = Machine::new("a32", Some(services)).await;
    for other in [&note, &rogue] {
        a32.knows(other);
        other.knows(&a32);
    }

    let first = with_timeout(handover::ask(&note.bridge, &a32.id()))
        .await
        .unwrap();
    assert!(first.ok);
    let second = with_timeout(handover::ask(&note.bridge, &a32.id()))
        .await
        .unwrap();
    assert!(!second.ok);
    assert_eq!(second.reason, "no backup key");

    let err = with_timeout(handover::ask(&rogue.bridge, &a32.id()))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not agreed"), "{err}");
    assert_eq!(
        asked.load(Ordering::SeqCst),
        2,
        "the stranger never reached the holder"
    );
}

#[tokio::test]
async fn a_second_ask_while_one_runs_is_refused_without_calling_the_holder() {
    let asked = Arc::new(AtomicUsize::new(0));
    // The holder stays busy until the second ask has its answer, however slow the machine is.
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let responder: Responder = {
        let (asked, started, release) = (asked.clone(), started.clone(), release.clone());
        Arc::new(move || {
            let (asked, started, release) = (asked.clone(), started.clone(), release.clone());
            Box::pin(async move {
                asked.fetch_add(1, Ordering::SeqCst);
                started.notify_one();
                release.notified().await;
                Reply::done()
            })
        })
    };
    let listener = HandoverListener::serve(responder);
    let note = Machine::new("note", None).await;
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, [note.bridge.id()].into());
    let a32 = Machine::new("a32", Some(services)).await;
    a32.knows(&note);
    note.knows(&a32);

    let id = a32.id();
    let first = with_timeout(handover::ask(&note.bridge, &id));
    let second = async {
        with_timeout(started.notified()).await;
        let reply = with_timeout(handover::ask(&note.bridge, &id)).await;
        release.notify_one();
        reply
    };
    let (a, b) = tokio::join!(first, second);
    let (a, b) = (a.unwrap(), b.unwrap());
    assert!(a.ok);
    assert!(!b.ok && b.reason.contains("already under way"), "{b:?}");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_empty_list_offers_nothing() {
    let responder: Responder = Arc::new(|| Box::pin(async { Reply::done() }));
    let listener = HandoverListener::serve(responder);
    let mut services = Services::new(BTreeMap::new());
    listener.offer(&mut services, Default::default());
    assert!(services.targets.is_empty());
    assert!(services.peers.is_empty());
}
