//! Receiving model access on the phone (`provision_receive` on the `hq bridge run` loop): the
//! same handover as `hq provision receive`, driven by the app's first-run screen.
//!
//! The phone keeps model keys sealed in its key store, never in a file, so this side tests the key
//! and hands it to the app on the private pipe (`provision_given`). The app seals it and answers
//! `provision_saved`; only then is the giver's model written to the config file. A key the app
//! could not seal therefore leaves nothing behind. The protocol: `docs/HQ_MOBILE.md`.

use super::{Control, SHOWN_CHARS, SHOWN_ERROR_CHARS};
use anyhow::Result;
use hq_bridge::{
    Ticket, Tuning,
    code::printable,
    provision::{self, Net, Received},
};
use hq_core::config::HqConfig;
use hq_core::setup_provider::{KeyedProviders, SetupProvider, start_on};
use hq_llm::key_check::scrub_key;
use serde_json::json;
use std::{future::Future, net::SocketAddr, path::PathBuf, pin::Pin, sync::Arc};

/// Asks the provider whether a key works. Swapped in tests, which have no network.
pub type KeyTest = Arc<
    dyn Fn(SetupProvider, String) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// What receiving needs besides the bridge: where to listen, the config file the giver's model
/// goes into, and how a key is tested.
#[derive(Clone)]
pub struct ProvisionSetup {
    pub bind: Vec<SocketAddr>,
    pub config: PathBuf,
    pub key_test: KeyTest,
    /// The Copilot sign-in (`bridge_copilot.rs`) shares this setup's config file.
    pub copilot: super::CopilotSetup,
}

impl ProvisionSetup {
    /// The real thing: any address, the config `hq` reads, the provider's own answer.
    pub fn from_env() -> Self {
        Self {
            bind: vec![SocketAddr::from(([0, 0, 0, 0], 0))],
            config: HqConfig::config_file_path(),
            copilot: super::CopilotSetup::default(),
            key_test: Arc::new(|provider, key| {
                Box::pin(async move { hq_llm::key_check::try_key(provider, &key).await })
            }),
        }
    }
}

/// The model the giver chose, kept until the app says the key is sealed.
pub(super) struct Pending {
    provider: SetupProvider,
    model: Option<String>,
}

/// Why a handover ended without a key. The app picks its own plain words from this; `why` is
/// detail for a log or a second line.
#[derive(Clone, Copy)]
enum Reason {
    /// This HQ already has a model in its config file.
    Keyed,
    /// The link is not a model access code, or is damaged.
    BadLink,
    /// The giver's machine could not be reached, or stopped answering.
    Unreachable,
    /// The giver's machine refused before the digits.
    Refused,
    /// The person at the giver's machine declined, typed other digits, or did not answer.
    Declined,
    /// The giver sent a key the provider did not accept.
    BadKey,
}

impl Reason {
    fn word(self) -> &'static str {
        match self {
            Reason::Keyed => "keyed",
            Reason::BadLink => "bad_link",
            Reason::Unreachable => "unreachable",
            Reason::Refused => "refused",
            Reason::Declined => "declined",
            Reason::BadKey => "bad_key",
        }
    }
}

/// Whether the config file already gives HQ a model. Keys the app sealed are its own to check:
/// they are not in this process's environment.
fn config_keyed(path: &std::path::Path) -> Result<bool> {
    let config = HqConfig::load_from_path(path)?;
    let keyed = KeyedProviders::of(&config, |_| None);
    Ok(keyed.openrouter
        || keyed.anthropic
        || keyed.google
        || !config.providers.is_empty()
        || hq_core::config::copilot_active(&config))
}

impl Control {
    pub(super) fn provision_receive(self: &Arc<Self>, link: String) {
        let mut slots = self.slots.lock().unwrap();
        if slots.provision.as_ref().is_some_and(|t| !t.is_finished()) {
            drop(slots);
            return self.emit_now(json!({
                "event": "error", "cmd": "provision_receive",
                "message": "model access is already being received",
            }));
        }
        *self.pending.lock().unwrap() = None;
        slots.provision = Some(tokio::spawn(self.clone().run_provision(link)));
    }

    async fn run_provision(self: Arc<Self>, link: String) {
        let setup = self.provision.clone();
        let config = setup.config.clone();
        match tokio::task::spawn_blocking(move || config_keyed(&config)).await {
            Ok(Ok(false)) => {}
            Ok(Ok(true)) => {
                return self
                    .provision_failed(Reason::Keyed, "this HQ already has a model key")
                    .await;
            }
            Ok(Err(e)) => {
                return self
                    .provision_failed(
                        Reason::Keyed,
                        &format!("the settings could not be read: {e:#}"),
                    )
                    .await;
            }
            Err(e) => return self.provision_failed(Reason::Keyed, &e.to_string()).await,
        }
        let ticket = match Ticket::parse(&link) {
            Ok(ticket) => ticket,
            Err(e) => {
                return self
                    .provision_failed(Reason::BadLink, &format!("{e:#}"))
                    .await;
            }
        };
        let relay = match super::super::bridge::relay_mode(&self.relay) {
            Ok(relay) => relay,
            Err(e) => {
                return self
                    .provision_failed(Reason::Unreachable, &format!("{e:#}"))
                    .await;
            }
        };
        let net = Net {
            bind: setup.bind.clone(),
            with_addrs: false,
            relay,
            tuning: Tuning::default(),
        };
        let events = self.events.clone();
        let got = provision::receive(&ticket, &self.name, &net, move |sas| {
            // Queued with a wait: without them the person has nothing to read out.
            let digits = json!({"event": "provision_digits", "value": sas});
            tokio::spawn(async move {
                let _ = events.send(digits).await;
            });
        })
        .await;
        let (from, payload) = match got {
            Ok(Received::Given { from, payload }) => (printable(&from, SHOWN_CHARS), payload),
            Ok(Received::Refused(why)) => {
                return self.provision_failed(Reason::Refused, &why).await;
            }
            Ok(Received::Declined) => {
                return self
                    .provision_failed(
                        Reason::Declined,
                        "the other machine did not accept the digits",
                    )
                    .await;
            }
            Err(e) => {
                let why = format!("{e:#}");
                let reason = if why.contains("not for receiving model access") {
                    Reason::BadLink
                } else {
                    Reason::Unreachable
                };
                return self.provision_failed(reason, &why).await;
            }
        };
        self.emit(json!({"event": "provision_checking", "from": from}))
            .await;
        if let Err(e) = (setup.key_test)(payload.provider, payload.api_key.clone()).await {
            let why = format!(
                "the provider did not accept the key you were given: {}",
                scrub_key(&e, &payload.api_key)
            );
            return self.provision_failed(Reason::BadKey, &why).await;
        }
        *self.pending.lock().unwrap() = Some(Pending {
            provider: payload.provider,
            model: payload.default_model.clone(),
        });
        // The only event that carries a key. The pipe reaches the app and nothing else, and the
        // app seals it at once without logging it.
        self.emit(json!({
            "event": "provision_given",
            "from": from,
            "provider": payload.provider.word(),
            "credential": payload.provider.env_name(),
            "key": payload.api_key,
            "model": payload.default_model,
        }))
        .await;
    }

    /// The app sealed the key: the giver's model becomes the default, unless the person chose one.
    pub(super) async fn provision_saved(&self) {
        let Some(pending) = self.pending.lock().unwrap().take() else {
            return self
                .fail("provision_saved", "no model access is waiting to be saved")
                .await;
        };
        let config = self.provision.config.clone();
        let saved = tokio::task::spawn_blocking(move || {
            HqConfig::save_patch_to_path(&config, |c| start_on(c, pending.provider, pending.model))
        })
        .await;
        match saved {
            Ok(Ok(config)) => {
                self.emit(json!({"event": "provision_done", "model": config.default_model}))
                    .await
            }
            Ok(Err(e)) => self.fail("provision_saved", format!("{e:#}")).await,
            Err(e) => self.fail("provision_saved", e).await,
        }
    }

    async fn provision_failed(&self, reason: Reason, why: &str) {
        self.emit(json!({
            "event": "provision_failed", "reason": reason.word(),
            "why": printable(why, SHOWN_ERROR_CHARS),
        }))
        .await;
    }
}
