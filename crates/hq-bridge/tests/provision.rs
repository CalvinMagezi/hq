//! Handing over model access end to end on loopback: real iroh endpoints, no relay, the real gate.

use hq_bridge::{
    JoinOptions, JoinResult, Purpose, Ticket, Tuning,
    provision::{Net, ProvisionPayload, Received, open_gift, receive},
};
use hq_core::setup_provider::SetupProvider;
use iroh::{RelayMode, SecretKey, endpoint::presets};
use std::{sync::atomic::Ordering, time::Duration};

const KEY: &str = "sk-or-v1-handed-over-in-person";
const GIVE_UP: Duration = Duration::from_secs(20);
const GONE: Duration = Duration::from_secs(5);

fn net(ttl: Duration) -> Net {
    Net {
        bind: vec!["127.0.0.1:0".parse().unwrap()],
        relay: RelayMode::Disabled,
        with_addrs: true,
        tuning: Tuning {
            ttl,
            ..Tuning::default()
        },
    }
}

fn payload() -> ProvisionPayload {
    ProvisionPayload::new(
        SetupProvider::OpenRouter,
        KEY,
        Some("openai/gpt-6-luna".into()),
    )
    .unwrap()
}

async fn take(ticket: &Ticket) -> anyhow::Result<Received> {
    tokio::time::timeout(
        GIVE_UP,
        receive(ticket, "phone", &net(Duration::from_secs(60)), |_| {}),
    )
    .await
    .expect("took too long")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provision_code_works_once() {
    let (mut open, registrar) = open_gift(payload(), "Aunt's laptop", net(Duration::from_secs(60)))
        .await
        .unwrap();
    let ticket = open.ticket.clone();
    assert_eq!(ticket.k, Purpose::Provision);
    let answering = tokio::spawn(async move {
        let request = open.requests.recv().await.unwrap();
        let _ = request.decide.send(true);
        open
    });
    let got = take(&ticket).await.unwrap();
    let Received::Given { from, payload: got } = got else {
        panic!("{got:?}")
    };
    assert_eq!(from, "Aunt's laptop");
    assert_eq!(got, payload());
    assert!(registrar.handed_over());
    let open = answering.await.unwrap();
    assert!(!open.is_open(), "the code is spent");

    let again = tokio::time::timeout(GONE, receive(&ticket, "other", &net(GONE), |_| {})).await;
    assert!(
        !matches!(again, Ok(Ok(Received::Given { .. }))),
        "{again:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_payload_is_sent_only_after_the_digits_are_accepted() {
    let (mut open, registrar) = open_gift(payload(), "giver", net(Duration::from_secs(60)))
        .await
        .unwrap();
    let ticket = open.ticket.clone();
    let answering = tokio::spawn(async move {
        let request = open.requests.recv().await.unwrap();
        // The person typed other digits than the ones the phone shows.
        let _ = request.decide.send(false);
        open
    });
    let got = take(&ticket).await.unwrap();
    assert!(matches!(got, Received::Declined), "{got:?}");
    assert!(!registrar.handed_over());
    drop(answering.await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pair_ticket_cannot_finish_a_provision_and_back() {
    let (open, registrar) = open_gift(payload(), "giver", net(Duration::from_secs(60)))
        .await
        .unwrap();
    // Relabelled as a pairing ticket, the provision ticket finds no door.
    let mut relabelled = open.ticket.clone();
    relabelled.k = Purpose::Pair;
    assert!(take(&relabelled).await.is_err(), "receive refuses it");
    let client = iroh::Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
        .unwrap()
        .bind()
        .await
        .unwrap();
    let opts = JoinOptions::new("phone", vec![], vec![]);
    let tried = tokio::time::timeout(
        GONE,
        hq_bridge::join::join(&client, &relabelled, &opts, |_| {}),
    )
    .await;
    assert!(!matches!(tried, Ok(Ok(JoinResult::Paired(_)))), "{tried:?}");
    assert_eq!(open.stats.reached.load(Ordering::SeqCst), 0);
    assert!(!registrar.handed_over());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_provision_ticket_gives_nothing() {
    let (open, registrar) = open_gift(payload(), "giver", net(Duration::from_millis(200)))
        .await
        .unwrap();
    let ticket = open.ticket.clone();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let got = tokio::time::timeout(GONE, receive(&ticket, "phone", &net(GONE), |_| {})).await;
    assert!(!matches!(got, Ok(Ok(Received::Given { .. }))), "{got:?}");
    assert!(!registrar.handed_over());
}
