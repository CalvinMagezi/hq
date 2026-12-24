//! The app's host against a joiner that does what `hq bridge join` does, through the Rust side:
//! real iroh endpoints on loopback with no relay, the real migrated schema, the real gate.

use hq_bridge::{Bridge, BridgeConfig, JoinResult, RelayMode, Ticket, Tuning, echo, open_service};
use hq_core::config::{BridgeForward, BridgeServicesConfig};
use hq_db::Database;
use hq_desktop::pairing::{
    HubServices, MAX_DIGIT_TRIES, PairingConfig, PairingController, PairingSnapshot, PendingView,
    Submitted,
};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
};

const GIVE_UP: Duration = Duration::from_secs(20);
const GONE: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(50);

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(GIVE_UP, f)
        .await
        .unwrap_or_else(|_| panic!("timed out: {what}"))
}

struct App {
    host: Arc<PairingController>,
    db: Database,
    _dir: tempfile::TempDir,
}

fn app_with(tuning: Tuning) -> App {
    app_with_services(tuning, None)
}

fn app_with_services(tuning: Tuning, hub: Option<HubServices>) -> App {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let opened = db.clone();
    let host = PairingController::new(
        PairingConfig {
            key: dir.path().join("bridge.key"),
            bind: vec!["127.0.0.1:0".parse().unwrap()],
            relay: RelayMode::Disabled,
            name: "desk".into(),
            with_addrs: true,
            tuning,
        },
        move || Ok(opened.clone()),
        None,
    );
    let host = match hub {
        Some(hub) => host.with_services(hub),
        None => host,
    };
    App {
        host: Arc::new(host),
        db,
        _dir: dir,
    }
}

fn app() -> App {
    app_with(Tuning {
        ttl: Duration::from_secs(120),
        ..Tuning::default()
    })
}

/// A device that joins the way `hq bridge join` does: its own bridge, the link, the digits shown
/// through a callback.
struct Joiner {
    bridge: Bridge,
    _dir: tempfile::TempDir,
}

impl Joiner {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bridge = Bridge::start(
            BridgeConfig {
                key: dir.path().join("bridge.key"),
                bind: vec!["127.0.0.1:0".parse().unwrap()],
                relay: RelayMode::Disabled,
                name: "phone".into(),
                with_addrs: true,
                advertise: vec![],
            },
            Database::open_memory().unwrap(),
            None,
        )
        .await
        .unwrap();
        Self { bridge, _dir: dir }
    }

    /// Starts joining. Returns the digits as soon as the device shows them, and the outcome.
    fn join(
        self: &Arc<Self>,
        link: &str,
        tuning: Tuning,
    ) -> (
        oneshot::Receiver<String>,
        tokio::task::JoinHandle<anyhow::Result<JoinResult>>,
    ) {
        let ticket = Ticket::parse(link).unwrap();
        let (digits_tx, digits_rx) = oneshot::channel();
        let me = self.clone();
        let task = tokio::spawn(async move {
            let mut digits_tx = Some(digits_tx);
            me.bridge
                .join(&ticket, &tuning, move |sas| {
                    if let Some(tx) = digits_tx.take() {
                        let _ = tx.send(sas.to_string());
                    }
                })
                .await
        });
        (digits_rx, task)
    }
}

async fn wait_for<T, F, Fut>(what: &str, mut probe: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    within(what, async {
        loop {
            if let Some(found) = probe().await {
                return found;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
}

async fn first_request(host: &Arc<PairingController>) -> PendingView {
    wait_for("a request from the joining device", || async {
        host.snapshot().await.pending.first().cloned()
    })
    .await
}

fn tuning() -> Tuning {
    Tuning {
        ttl: Duration::from_secs(120),
        ..Tuning::default()
    }
}

#[tokio::test]
async fn a_device_pairs_when_the_digits_are_typed_connects_and_is_cut_by_a_revoke() {
    let app = app();
    let joiner = Arc::new(Joiner::new().await);
    let ticket = app.host.begin().await.unwrap();
    assert!(ticket.link.starts_with("hqpair://"));
    assert!(ticket.qr.is_some());

    let (digits, outcome) = joiner.join(&ticket.link, tuning());
    let request = first_request(&app.host).await;
    assert_eq!(request.name, "phone");
    assert_eq!(request.joiner_id, joiner.bridge.id().to_string());
    assert_eq!(request.tries_left, MAX_DIGIT_TRIES);

    let shown = within("the joiner's digits", digits).await.unwrap();
    assert_eq!(
        app.host.submit_digits(request.id, &shown),
        Submitted::Accepted
    );
    let joined = within("the join to finish", outcome)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(joined, JoinResult::Paired(_)));

    let paired = wait_for("the device in the paired list", || async {
        let snap = app.host.snapshot().await;
        snap.peers.iter().any(|p| p.name == "phone").then_some(snap)
    })
    .await;
    assert!(paired.pending.is_empty());
    assert_eq!(paired.peers[0].id, joiner.bridge.id().to_string());

    let host_id = app.host.snapshot().await.host.unwrap().id;
    let conn = within("connecting by key", joiner.bridge.connect(&host_id))
        .await
        .unwrap();
    within("the echo", echo(&conn, b"hello")).await.unwrap();

    assert!(
        app.host
            .revoke(&joiner.bridge.id().to_string())
            .await
            .unwrap()
    );
    tokio::time::timeout(GONE, conn.closed())
        .await
        .expect("the open connection survived the revoke");
    assert!(app.host.snapshot().await.peers.is_empty());
    // The gate closes a key that is off the list right after the handshake, so a dial may still
    // return a connection; what matters is that no request gets through it.
    let again = within("a second connect", joiner.bridge.connect(&host_id)).await;
    if let Ok(conn) = again {
        let reached = tokio::time::timeout(GONE, echo(&conn, b"again")).await;
        assert!(
            !matches!(reached, Ok(Ok(()))),
            "a revoked device got a request through"
        );
    }
    app.host.stop().await;
}

#[tokio::test]
async fn wrong_digits_decline_after_the_allowed_tries_and_pair_nobody() {
    let app = app();
    let joiner = Arc::new(Joiner::new().await);
    let ticket = app.host.begin().await.unwrap();
    let (digits, outcome) = joiner.join(&ticket.link, tuning());
    let request = first_request(&app.host).await;
    let shown = within("digits", digits).await.unwrap();
    let wrong = if shown == "000000" {
        "111111"
    } else {
        "000000"
    };

    assert_eq!(
        app.host.submit_digits(request.id, "12345"),
        Submitted::NotDigits
    );
    for left in (1..MAX_DIGIT_TRIES).rev() {
        assert_eq!(
            app.host.submit_digits(request.id, wrong),
            Submitted::WrongDigits { tries_left: left }
        );
    }
    assert_eq!(
        app.host.submit_digits(request.id, wrong),
        Submitted::Declined
    );
    // The right digits no longer help: the device was declined.
    assert_eq!(
        app.host.submit_digits(request.id, &shown),
        Submitted::Unknown
    );

    let result = within("the join to finish", outcome)
        .await
        .unwrap()
        .unwrap();
    assert!(!matches!(result, JoinResult::Paired(_)), "{result:?}");
    assert!(app.host.snapshot().await.peers.is_empty());
    app.host.stop().await;
}

#[tokio::test]
async fn a_wrong_try_then_the_right_digits_still_pairs() {
    let app = app();
    let joiner = Arc::new(Joiner::new().await);
    let ticket = app.host.begin().await.unwrap();
    let (digits, outcome) = joiner.join(&ticket.link, tuning());
    let request = first_request(&app.host).await;
    let shown = within("digits", digits).await.unwrap();
    let wrong = if shown == "000000" {
        "111111"
    } else {
        "000000"
    };

    assert!(matches!(
        app.host.submit_digits(request.id, wrong),
        Submitted::WrongDigits { .. }
    ));
    assert_eq!(
        app.host
            .submit_digits(request.id, &format!("{} {}", &shown[..3], &shown[3..])),
        Submitted::Accepted
    );
    let result = within("the join to finish", outcome)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(result, JoinResult::Paired(_)));
    app.host.stop().await;
}

#[tokio::test]
async fn declining_pairs_nobody() {
    let app = app();
    let joiner = Arc::new(Joiner::new().await);
    let ticket = app.host.begin().await.unwrap();
    let (_digits, outcome) = joiner.join(&ticket.link, tuning());
    let request = first_request(&app.host).await;
    assert!(app.host.decline(request.id));
    let result = within("the join to finish", outcome)
        .await
        .unwrap()
        .unwrap();
    assert!(!matches!(result, JoinResult::Paired(_)));
    assert!(app.host.snapshot().await.peers.is_empty());
    app.host.stop().await;
}

#[tokio::test]
async fn a_late_answer_pairs_nobody() {
    let short = Tuning {
        ttl: Duration::from_secs(120),
        decision_timeout: Duration::from_secs(1),
        hello_timeout: Duration::from_secs(2),
        ..Tuning::default()
    };
    let app = app_with(short.clone());
    let joiner = Arc::new(Joiner::new().await);
    let ticket = app.host.begin().await.unwrap();
    let (digits, outcome) = joiner.join(&ticket.link, short);
    let request = first_request(&app.host).await;
    let shown = within("digits", digits).await.unwrap();

    let _ = within("the join to give up", outcome).await;
    let late = app.host.submit_digits(request.id, &shown);
    assert!(
        matches!(late, Submitted::TooLate | Submitted::Unknown),
        "{late:?}"
    );
    assert!(app.host.snapshot().await.peers.is_empty());
    app.host.stop().await;
}

#[tokio::test]
async fn the_screen_never_gets_the_digits_it_has_to_compare() {
    let app = app();
    let joiner = Arc::new(Joiner::new().await);
    let ticket = app.host.begin().await.unwrap();
    let (digits, _outcome) = joiner.join(&ticket.link, tuning());
    let _ = first_request(&app.host).await;
    let shown = within("digits", digits).await.unwrap();

    let snapshot: PairingSnapshot = app.host.snapshot().await;
    let json = serde_json::to_string(&snapshot).unwrap();
    assert!(
        !json.contains(&shown),
        "the expected digits are in the snapshot: {json}"
    );
    assert!(!json.contains("sas"), "{json}");
    app.host.stop().await;
}

#[tokio::test]
async fn a_new_code_replaces_the_old_one_and_stopping_closes_everything() {
    let app = app();
    let first = app.host.begin().await.unwrap();
    let second = app.host.begin().await.unwrap();
    assert_ne!(first.link, second.link);

    let joiner = Arc::new(Joiner::new().await);
    let (_digits, old) = joiner.join(&first.link, tuning());
    // Nothing answers on the replaced code's endpoint, so the join ends in a failure or never ends.
    let result = tokio::time::timeout(GONE, old).await;
    assert!(
        !matches!(result, Ok(Ok(Ok(JoinResult::Paired(_))))),
        "the replaced code still worked"
    );

    app.host.stop().await;
    let snap = app.host.snapshot().await;
    assert!(!snap.running && snap.ticket.is_none());
}

/// A TCP echo server on loopback, standing in for the host gate.
async fn echo_server(listener: TcpListener) {
    while let Ok((mut tcp, _)) = listener.accept().await {
        tokio::spawn(async move {
            let mut buf = [0u8; 256];
            while let Ok(n) = tcp.read(&mut buf).await {
                if n == 0 || tcp.write_all(&buf[..n]).await.is_err() {
                    break;
                }
            }
        });
    }
}

#[tokio::test]
async fn the_app_offers_its_gate_and_opens_forwards_and_reports_a_port_taken_elsewhere() {
    let gate = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gate_addr = gate.local_addr().unwrap();
    tokio::spawn(echo_server(gate));
    // A `hq bridge serve` on this machine already holds the second forward's port.
    let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let taken_addr = taken.local_addr().unwrap();
    let free_addr = {
        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        probe.local_addr().unwrap()
    };
    let forward = |service: &str, listen: std::net::SocketAddr| BridgeForward {
        peer: "0123456789abcdef".into(),
        service: service.into(),
        listen: listen.to_string(),
        fail_fast_secs: None,
        when: Default::default(),
    };
    let app = app_with_services(
        Tuning {
            ttl: Duration::from_secs(120),
            ..Tuning::default()
        },
        Some(HubServices {
            config: BridgeServicesConfig {
                services: [("gate".to_string(), gate_addr.to_string().into())].into(),
                forwards: vec![forward("web", free_addr), forward("other", taken_addr)],
                ..Default::default()
            },
            ws_port: 1,
        }),
    );

    let joiner = Arc::new(Joiner::new().await);
    let ticket = app.host.begin().await.unwrap();
    let (digits, outcome) = joiner.join(&ticket.link, tuning());
    let request = first_request(&app.host).await;
    let shown = within("the joiner's digits", digits).await.unwrap();
    assert_eq!(
        app.host.submit_digits(request.id, &shown),
        Submitted::Accepted
    );
    within("the join to finish", outcome)
        .await
        .unwrap()
        .unwrap();

    let snapshot = app.host.snapshot().await;
    assert_eq!(snapshot.services, ["gate"]);
    let web = &snapshot.forwards[0];
    assert!(web.service == "web" && !web.running_elsewhere);
    assert!(snapshot.forwards[1].running_elsewhere);
    assert!(
        TcpListener::bind(free_addr).await.is_err(),
        "the forward does not listen"
    );

    // The phone reaches the laptop's gate by name, and the bytes come back from the gate.
    let host_id = snapshot.host.unwrap().id;
    let conn = within(
        "the service connection",
        joiner.bridge.dialer().connect_service(&host_id),
    )
    .await
    .unwrap();
    let (mut send, mut recv) = within("the gate service", open_service(&conn, "gate"))
        .await
        .unwrap();
    send.write_all(b"ping").await.unwrap();
    let mut back = [0u8; 4];
    within("the echo", recv.read_exact(&mut back))
        .await
        .unwrap();
    assert_eq!(&back, b"ping");

    app.host.stop().await;
    assert!(app.host.snapshot().await.forwards.is_empty());
    assert!(
        TcpListener::bind(free_addr).await.is_ok(),
        "stopping left the forward's port bound"
    );
}

#[tokio::test]
async fn the_app_shares_its_model_only_while_switched_on_and_only_with_its_hub() {
    let model = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_addr = model.local_addr().unwrap();
    tokio::spawn(echo_server(model));
    let app = app_with_services(
        Tuning {
            ttl: Duration::from_secs(120),
            ..Tuning::default()
        },
        Some(HubServices {
            config: BridgeServicesConfig {
                share_model: Some(hq_core::config::ShareModel {
                    to: model_addr.to_string(),
                    model: None,
                }),
                ..Default::default()
            },
            ws_port: 1,
        }),
    );
    let joiner = Arc::new(Joiner::new().await);
    let ticket = app.host.begin().await.unwrap();
    let (digits, outcome) = joiner.join(&ticket.link, tuning());
    let request = first_request(&app.host).await;
    let shown = within("the joiner's digits", digits).await.unwrap();
    assert_eq!(
        app.host.submit_digits(request.id, &shown),
        Submitted::Accepted
    );
    within("the join to finish", outcome)
        .await
        .unwrap()
        .unwrap();
    let host_id = app.host.snapshot().await.host.unwrap().id;
    let opens = || async {
        let conn = within(
            "the service connection",
            joiner.bridge.dialer().connect_service(&host_id),
        )
        .await
        .unwrap();
        within("the model service", open_service(&conn, "llm"))
            .await
            .is_ok()
    };

    assert!(!opens().await, "off until switched on");
    assert!(app.host.snapshot().await.services.is_empty());
    app.host.set_sharing(true, Some("qwen3:8b".into()));
    assert!(
        !opens().await,
        "on, but the joiner is not this machine's hub"
    );

    let hub = hq_db::bridge_setup::Setup {
        peer_id: joiner.bridge.id().to_string(),
        peer_role: hq_db::bridge_setup::ROLE_HUB.into(),
        peer_name: "phone".into(),
        local_port: 47_402,
        peer_offers: true,
        peer_port: None,
        mcp_key: None,
        offered: true,
    };
    assert!(hq_db::bridge_setup::record(&app.db, &hub, None).unwrap());
    assert!(
        opens().await,
        "its hub reaches the model while sharing is on"
    );
    assert_eq!(app.host.snapshot().await.services, ["llm"]);
    assert_eq!(app.host.sharing(), (true, Some("qwen3:8b".to_string())));

    app.host.set_sharing(false, None);
    assert!(!opens().await, "switched off without restarting the bridge");
    assert!(app.host.snapshot().await.services.is_empty());
    app.host.stop().await;
}

#[tokio::test]
async fn a_port_another_program_holds_is_named_in_plain_words() {
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let host = PairingController::new(
        PairingConfig {
            key: dir.path().join("bridge.key"),
            bind: vec![taken.local_addr().unwrap()],
            relay: RelayMode::Disabled,
            name: "desk".into(),
            with_addrs: true,
            tuning: tuning(),
        },
        move || Ok(db.clone()),
        None,
    );
    let e = host.start().await.expect_err("the port is taken");
    let said = hq_desktop::plain::words(&format!("{e:#}"));
    assert!(
        said.contains("another program is already using that port"),
        "{said}"
    );
}
