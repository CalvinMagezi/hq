//! What one phone tells the other about itself, for a move of HQ between them
//! (`docs/plans/hub-follow-and-failover.md`, slice 5).
//!
//! The phone that holds HQ offers the service [`SERVICE`] to the phones in `bridge.followers`; the
//! phone that shows it asks every few seconds, and the answer feeds `hq_lease::failover::decide`:
//! the battery and charger, and whether the phone is saying goodbye. A missing reading stays
//! missing (`None`), because a guessed one could hand HQ to a phone that cannot carry it. Nothing
//! else is said: no location, no app list, no network name.
//!
//! The app writes the readings to a small file whenever they change; the bridge reads that file at
//! every ask and trusts a reading only while it is fresh.

use crate::{Bridge, DoorTarget, Services, open_service};
use anyhow::{Context, Result, bail};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{io::AsyncWriteExt, net::TcpListener, sync::Semaphore, task::JoinHandle};

/// The name the state is offered under to the named peers.
pub const SERVICE: &str = "hub-state";
/// The wire version of [`State`].
pub const VERSION: u16 = 1;
/// The longest answer or report file read.
const MAX_BYTES: usize = 1_024;
/// Asks answered at once.
const MAX_STREAMS: usize = 4;
/// How long the asker waits for the one line.
const ASK_TIMEOUT: Duration = Duration::from_secs(10);
/// A reading older than this is treated as unknown, not as the last value.
pub const FRESH_MS: u64 = 15 * 60 * 1_000;

/// What a phone says about itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub v: u16,
    /// 0 to 100, or `None` when the phone has not said or the reading is old.
    pub battery_percent: Option<u8>,
    pub on_charger: Option<bool>,
    /// The phone is shutting down, or is about to (HQ stopped on purpose, battery nearly flat).
    pub goodbye: bool,
}

impl State {
    pub fn unknown() -> Self {
        Self {
            v: VERSION,
            ..Self::default()
        }
    }

    /// The phone's own report file as the app writes it: `{"battery_percent":N,"on_charger":B,
    /// "goodbye":B,"at":unix_ms}`. A bad file or an old `at` gives readings of `None`; a goodbye is
    /// kept even from an old file, since a phone that said goodbye stays gone until it says more.
    pub fn from_report(body: &[u8], now_ms: u64) -> Self {
        #[derive(Deserialize)]
        struct Report {
            battery_percent: Option<u8>,
            on_charger: Option<bool>,
            #[serde(default)]
            goodbye: bool,
            at: Option<u64>,
        }
        let Ok(r) = serde_json::from_slice::<Report>(body.get(..MAX_BYTES).unwrap_or(body)) else {
            return Self::unknown();
        };
        let fresh = r.at.is_some_and(|at| {
            at <= now_ms.saturating_add(60_000) && now_ms.saturating_sub(at) <= FRESH_MS
        });
        Self {
            v: VERSION,
            battery_percent: r.battery_percent.filter(|p| fresh && *p <= 100),
            on_charger: r.on_charger.filter(|_| fresh),
            goodbye: r.goodbye,
        }
    }
}

/// Where the phone's current state comes from, asked at every request.
pub type StateSource = Arc<dyn Fn() -> State + Send + Sync>;

/// Answers state asks on a loopback port. Dropping it stops the listener.
pub struct StateListener {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl StateListener {
    pub async fn serve(source: StateSource) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let slots = Arc::new(Semaphore::new(MAX_STREAMS));
        let task = tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                let Ok(slot) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let source = source.clone();
                tokio::spawn(async move {
                    let line = serde_json::to_vec(&source()).unwrap_or_default();
                    let _ = tcp.write_all(&line).await;
                    let _ = tcp.shutdown().await;
                    drop(slot);
                });
            }
        });
        Ok(Self { addr, task })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Adds the service to `services` for exactly `peers`. An empty set adds nothing.
    pub fn offer(&self, services: &mut Services, peers: BTreeSet<EndpointId>) {
        if peers.is_empty() {
            return;
        }
        services
            .targets
            .insert(SERVICE.into(), DoorTarget::Tcp(self.addr));
        services.peers.insert(SERVICE.into(), peers);
    }
}

impl Drop for StateListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Asks the phone `peer` how it is. Fails plainly when it does not list this device, or does not
/// answer; the caller counts the time since the last answer as how long it has been quiet.
pub async fn fetch_state(bridge: &Bridge, peer: &str) -> Result<State> {
    let ask = async {
        let conn = bridge.connect_service(peer).await?;
        let (_send, mut recv) = open_service(&conn, SERVICE).await.map_err(|e| {
            if e.to_string().contains("no service called") {
                anyhow::anyhow!("that device has not agreed to share its state here")
            } else {
                e
            }
        })?;
        let body = recv
            .read_to_end(MAX_BYTES)
            .await
            .context("reading the answer")?;
        parse(&body)
    };
    tokio::time::timeout(ASK_TIMEOUT, ask)
        .await
        .context("the device did not answer in time")?
}

/// An answer as the asker accepts it: strict, battery within 0 to 100.
pub fn parse(body: &[u8]) -> Result<State> {
    let s: State = serde_json::from_slice(body).context("not a state answer")?;
    if s.v != VERSION {
        bail!("state version {} is not spoken here", s.v);
    }
    if s.battery_percent.is_some_and(|p| p > 100) {
        bail!("a battery reading above 100");
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000_000_000;

    #[test]
    fn a_fresh_report_is_kept_and_an_old_one_is_unknown() {
        let fresh = format!(
            r#"{{"battery_percent":42,"on_charger":false,"at":{}}}"#,
            NOW - 1_000
        );
        let s = State::from_report(fresh.as_bytes(), NOW);
        assert_eq!(
            (s.battery_percent, s.on_charger, s.goodbye),
            (Some(42), Some(false), false)
        );
        let old = format!(
            r#"{{"battery_percent":42,"on_charger":true,"at":{}}}"#,
            NOW - FRESH_MS - 1
        );
        let s = State::from_report(old.as_bytes(), NOW);
        assert_eq!((s.battery_percent, s.on_charger), (None, None));
    }

    #[test]
    fn a_report_from_the_future_or_without_a_time_is_unknown() {
        let future = format!(r#"{{"battery_percent":42,"at":{}}}"#, NOW + 3_600_000);
        assert_eq!(
            State::from_report(future.as_bytes(), NOW).battery_percent,
            None
        );
        assert_eq!(
            State::from_report(br#"{"battery_percent":42}"#, NOW).battery_percent,
            None
        );
    }

    #[test]
    fn goodbye_is_kept_from_an_old_file_and_nonsense_is_unknown() {
        let s = State::from_report(br#"{"goodbye":true,"at":1}"#, NOW);
        assert!(s.goodbye);
        assert_eq!(State::from_report(b"not json", NOW), State::unknown());
        let s = State::from_report(
            format!(r#"{{"battery_percent":250,"at":{NOW}}}"#).as_bytes(),
            NOW,
        );
        assert_eq!(s.battery_percent, None);
    }

    #[test]
    fn an_answer_is_read_strictly() {
        assert!(
            parse(br#"{"v":1,"battery_percent":10,"on_charger":true,"goodbye":false}"#).is_ok()
        );
        assert!(
            parse(br#"{"v":1,"battery_percent":null,"on_charger":null,"goodbye":false}"#).is_ok()
        );
        assert!(
            parse(br#"{"v":2,"battery_percent":10,"on_charger":true,"goodbye":false}"#).is_err()
        );
        assert!(
            parse(br#"{"v":1,"battery_percent":101,"on_charger":true,"goodbye":false}"#).is_err()
        );
        assert!(
            parse(br#"{"v":1,"battery_percent":1,"on_charger":true,"goodbye":false,"x":1}"#)
                .is_err()
        );
    }
}
