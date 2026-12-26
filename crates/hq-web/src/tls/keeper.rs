//! One name's certificate: what was saved of it, when to order the next one, and what the CA
//! last said. The connector's door and each app's door hold one.

use super::acme::{AcmeHttp, AcmeIssuer, AcmeSettings, Fresh, issued_from_bundle};
use super::certs::{ChallengeSlot, Issued, LiveCert};
use super::store::PrivateDir;
use super::{TlsError, TlsState, TlsStatus, renew};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Progress {
    state: TlsState,
    validity: Option<(i64, i64)>,
    not_before_retry: Option<i64>,
    failures: u32,
    last_error: Option<String>,
}

pub(crate) struct CertKeeper {
    host: String,
    directory_url: String,
    live: Arc<LiveCert>,
    challenge: Arc<ChallengeSlot>,
    issuer: AcmeIssuer,
    /// One order at a time: they share the challenge slot.
    order_lock: tokio::sync::Mutex<()>,
    store: PrivateDir,
    progress: Mutex<Progress>,
}

impl CertKeeper {
    /// Picks up what a previous run saved for this name.
    pub fn new(acme: AcmeSettings, http: AcmeHttp, store: PrivateDir) -> Self {
        let host = acme.host.to_ascii_lowercase();
        let directory_url = acme.directory_url.clone();
        let live = Arc::new(LiveCert::new(&host));
        let challenge = Arc::new(ChallengeSlot::new(&host));
        let issuer = AcmeIssuer::new(acme, http, store.clone(), challenge.clone());
        let this = Self {
            host,
            directory_url,
            live,
            challenge,
            issuer,
            order_lock: tokio::sync::Mutex::new(()),
            store,
            progress: Mutex::new(Progress {
                state: TlsState::NoCertificate,
                validity: None,
                not_before_retry: None,
                failures: 0,
                last_error: None,
            }),
        };
        this.load_stored();
        this
    }

    /// The certificate in use, for the TLS config that serves the name.
    pub fn live(&self) -> &Arc<LiveCert> {
        &self.live
    }

    /// The pending ACME challenge, for the TLS config that answers the CA.
    pub fn challenge(&self) -> &Arc<ChallengeSlot> {
        &self.challenge
    }

    /// What is due now: an order, or a wait.
    pub fn due(&self) -> renew::Next {
        let p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        renew::decide(now(), p.validity, p.not_before_retry)
    }

    /// Keeps the certificate fresh for as long as it runs: orders one when there is none, and
    /// again two thirds of the way through each. Needs the acceptor taking connections, since
    /// the CA's validation arrives on it. Never returns.
    pub async fn run(&self) {
        loop {
            match self.due() {
                renew::Next::Now => self.order_now().await,
                renew::Next::Wait(d) => tokio::time::sleep(d).await,
            }
        }
    }

    /// Orders a certificate now and installs it. A failure leaves the certificate in use, if
    /// there is one, and sets the wait before the next try.
    pub async fn order_now(&self) {
        let _one_at_a_time = self.order_lock.lock().await;
        self.begin_order();
        let outcome = self.issuer.issue().await;
        self.finish_order(outcome);
    }

    fn finish_order(&self, outcome: Result<Fresh, TlsError>) {
        // Disk first and outside the lock: a save is not a reason to hold up `status()`.
        if let Ok(fresh) = &outcome {
            let path = self.store.issued_path(&self.host, &self.directory_url);
            if let Err(e) = self.store.write(&path, fresh.bundle.expose()) {
                // Serving matters more than remembering: the next start orders again.
                tracing::warn!("tls: the new certificate was not saved: {e}");
            }
        }
        let remembered = {
            let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            match outcome {
                Ok(fresh) => {
                    let Issued {
                        key,
                        not_before,
                        not_after,
                    } = fresh.issued;
                    p.validity = Some((not_before, not_after));
                    self.live.install(key);
                    p.state = TlsState::Valid;
                    p.failures = 0;
                    p.not_before_retry = renew::hold_after_success(now(), not_before, not_after);
                    p.last_error = None;
                    tracing::info!(host = %self.host, not_after, "tls: certificate installed");
                }
                Err(TlsError::RateLimited {
                    retry_after,
                    detail,
                }) => {
                    let wait = renew::rate_limit_wait(retry_after);
                    p.state = TlsState::RateLimited;
                    p.not_before_retry = Some(now() + wait_secs(wait));
                    p.last_error = Some(one_line(&format!(
                        "the CA's rate limit was reached: {detail}"
                    )));
                    tracing::warn!(host = %self.host, wait_secs = wait.as_secs(), "tls: rate limited");
                }
                Err(e) => {
                    p.failures = p.failures.saturating_add(1);
                    let wait = renew::backoff(p.failures);
                    p.state = TlsState::Failed;
                    p.not_before_retry = Some(now() + wait_secs(wait));
                    p.last_error = Some(one_line(&e.to_string()));
                    tracing::warn!(host = %self.host, wait_secs = wait.as_secs(), "tls: order failed: {e}");
                }
            }
            Remembered::of(&p)
        };
        self.remember(&remembered);
    }

    /// Keeps the wait and the failure count across a restart, so a process that starts over and
    /// over (a phone's service being restarted) does not order each time and trip the CA's limits.
    fn remember(&self, remembered: &Remembered) {
        let path = self.store.retry_path(&self.host, &self.directory_url);
        if remembered.failures == 0 && remembered.not_before_retry.is_none() {
            self.store.remove(&path);
            return;
        }
        let saved = serde_json::to_vec(remembered)
            .map_err(|e| TlsError::Store(format!("the order state: {e}")))
            .and_then(|json| self.store.write(&path, &json));
        if let Err(e) = saved {
            tracing::warn!("tls: the order state was not saved: {e}");
        }
    }

    /// While an order runs, the state says a renewal is under way if a certificate is serving.
    fn begin_order(&self) {
        let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        if p.validity.is_some() {
            p.state = TlsState::Renewing;
        }
    }

    pub fn status(&self) -> TlsStatus {
        let p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        TlsStatus {
            state: p.state,
            host: self.host.clone(),
            not_after: p.validity.map(|(_, to)| to),
            next_attempt_at: p.not_before_retry,
            last_error: p.last_error.clone(),
        }
    }

    /// Picks up what a previous run saved: the certificate, so a restart serves at once instead
    /// of ordering again (the CA allows five certificates a week for one name), and the wait
    /// after a failure or a rate limit.
    fn load_stored(&self) {
        let path = self.store.issued_path(&self.host, &self.directory_url);
        let loaded = self.store.read(&path).and_then(|saved| {
            saved
                .map(|s| issued_from_bundle(&s, &self.host))
                .transpose()
        });
        let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        match loaded {
            Ok(Some(Issued {
                key,
                not_before,
                not_after,
            })) if not_after > now() => {
                self.live.install(key);
                p.validity = Some((not_before, not_after));
                p.state = TlsState::Valid;
            }
            // An expired certificate is of no use to a client; an order is placed at once.
            Ok(Some(_)) => tracing::info!("tls: the saved certificate has expired"),
            Ok(None) => {}
            Err(e) => tracing::warn!("tls: the saved certificate is unusable: {e}"),
        }
        let retry = self.store.retry_path(&self.host, &self.directory_url);
        let remembered = self
            .store
            .read(&retry)
            .ok()
            .flatten()
            .and_then(|saved| serde_json::from_slice::<Remembered>(saved.expose()).ok());
        if let Some(r) = remembered {
            // The count outlives the wait: a process restarted every few minutes still backs
            // off further each time instead of starting over.
            p.failures = r.failures.min(MAX_REMEMBERED_FAILURES);
            let wait = r
                .not_before_retry
                .filter(|t| *t > now() && *t - now() <= renew::max_wait_secs());
            if wait.is_some() {
                p.not_before_retry = wait;
                p.last_error = r.last_error.map(|e| one_line(&e));
                p.state = if r.rate_limited {
                    TlsState::RateLimited
                } else if r.failures > 0 {
                    TlsState::Failed
                } else {
                    p.state
                };
            }
        }
    }
}

/// A count read from disk is capped, so a damaged file cannot make the next wait absurd.
const MAX_REMEMBERED_FAILURES: u32 = 1_000;

/// What survives a restart of the order loop.
#[derive(Serialize, serde::Deserialize)]
struct Remembered {
    failures: u32,
    not_before_retry: Option<i64>,
    rate_limited: bool,
    last_error: Option<String>,
}

impl Remembered {
    fn of(p: &Progress) -> Self {
        Self {
            failures: p.failures,
            not_before_retry: p.not_before_retry,
            rate_limited: p.state == TlsState::RateLimited,
            last_error: p.last_error.clone(),
        }
    }
}

/// What the CA said, as one short line fit for a status screen and a small file.
pub(crate) fn one_line(text: &str) -> String {
    const MAX_CHARS: usize = 300;
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_CHARS)
        .collect();
    flat.trim().to_string()
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn wait_secs(wait: Duration) -> i64 {
    i64::try_from(wait.as_secs()).unwrap_or(i64::MAX)
}
