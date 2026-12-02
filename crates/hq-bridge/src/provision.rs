//! Model access handed over in person (`hq provision`). Someone the person trusts, who can pay a
//! model provider, shows a one-time QR code; the person's device scans it, shows six digits, and
//! only once those digits are typed on the giver's machine does the giver send a provider, a key
//! and a default model. The receiving side tests the key before it stores it.
//!
//! This is the pairing protocol with a third purpose (`hq/provision/3`), so the one-time code,
//! expiry, attempt caps, per-source limits and the digit check are the ones pairing already has.
//! Nothing is paired: neither side keeps the other's identity, and the giver's card is made for
//! the one handover. The rules are in `docs/security/PAIRING.md`, section 18.

use crate::code::printable;
use crate::host::{Joiner, OpenTicket, PairingSpec, Registrar, Tuning};
use crate::join::{self, JoinOptions, JoinResult};
use crate::share::valid_model;
use crate::ticket::{Purpose, Ticket};
use crate::wire::{Card, MAX_NAME_CHARS};
use anyhow::{Result, anyhow, bail};
use hq_core::setup_provider::{SetupProvider, clean_key};
use iroh::{Endpoint, RelayMode, SecretKey, endpoint::presets};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, sync::Arc, sync::Mutex, time::Duration};

const ONLINE_WAIT: Duration = Duration::from_secs(5);

/// What the giver hands over. The key is never printed: `Debug` redacts it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvisionPayload {
    pub provider: SetupProvider,
    pub api_key: String,
    /// The model the receiver starts on. Absent, it starts on the provider's low-cost model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
}

impl std::fmt::Debug for ProvisionPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProvisionPayload")
            .field("provider", &self.provider)
            .field("api_key", &"[redacted]")
            .field("default_model", &self.default_model)
            .finish()
    }
}

impl ProvisionPayload {
    /// A payload with its key cleaned and its model checked, the same rules [`parse_payload`]
    /// applies on the receiving side, so a giver learns of a bad key before showing a code.
    pub fn new(provider: SetupProvider, key: &str, default_model: Option<String>) -> Result<Self> {
        let payload = Self {
            provider,
            api_key: key.to_string(),
            default_model,
        };
        check(payload)
    }
}

fn check(mut payload: ProvisionPayload) -> Result<ProvisionPayload> {
    payload.api_key =
        clean_key(&payload.api_key).ok_or_else(|| anyhow!("that does not look like an API key"))?;
    if let Some(model) = &payload.default_model
        && !valid_model(model)
    {
        bail!("the default model is not a model name");
    }
    Ok(payload)
}

/// Reads what a giver sent. Unchecked input from the other device: an unknown provider, a key
/// that cannot be one, or a model that is not a model name is refused.
pub fn parse_payload(info: &serde_json::Value) -> Result<ProvisionPayload> {
    let payload: ProvisionPayload = serde_json::from_value(info.clone())
        .map_err(|_| anyhow!("the other device sent something that is not model access"))?;
    check(payload)
}

/// The giver's registrar: hands the payload to the first device the person accepted, and to
/// nobody after it.
pub struct ProvisionRegistrar {
    payload: Mutex<Option<ProvisionPayload>>,
}

impl ProvisionRegistrar {
    pub fn new(payload: ProvisionPayload) -> Self {
        Self {
            payload: Mutex::new(Some(payload)),
        }
    }

    /// Whether the payload has been handed over.
    pub fn handed_over(&self) -> bool {
        self.payload.lock().unwrap().is_none()
    }
}

impl Registrar for ProvisionRegistrar {
    fn accept(&self, _joiner: &Joiner) -> Result<Option<serde_json::Value>> {
        let payload = self
            .payload
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| anyhow!("model access was already handed over"))?;
        Ok(Some(serde_json::to_value(payload)?))
    }
}

/// Where the throwaway endpoints listen and which relay they use.
#[derive(Debug, Clone)]
pub struct Net {
    /// Where to listen. Use port 0.
    pub bind: Vec<SocketAddr>,
    pub relay: RelayMode,
    /// Whether the giver's ticket lists its addresses (needed when there is no relay).
    pub with_addrs: bool,
    pub tuning: Tuning,
}

/// Opens a one-time ticket that hands `payload` to the device the person accepts. `name` is what
/// the receiving device is told it got access from. Answer `requests` on the returned ticket as
/// for pairing; the registrar says whether the payload went.
pub async fn open_gift(
    payload: ProvisionPayload,
    name: &str,
    net: Net,
) -> Result<(OpenTicket, Arc<ProvisionRegistrar>)> {
    let registrar = Arc::new(ProvisionRegistrar::new(check(payload)?));
    // The giver has no lasting identity to hand over: the card names a key made for this ticket.
    let card = Card {
        id: SecretKey::generate().public().to_string(),
        name: printable(name, MAX_NAME_CHARS),
        relays: Vec::new(),
        addrs: Vec::new(),
    };
    let open = OpenTicket::open(PairingSpec {
        purpose: Purpose::Provision,
        card,
        registrar: registrar.clone(),
        bind: net.bind,
        relay: net.relay,
        with_addrs: net.with_addrs,
        advertise: Vec::new(),
        tuning: net.tuning,
    })
    .await?;
    Ok((open, registrar))
}

/// How a handover ended on the receiving side.
#[derive(Debug)]
pub enum Received {
    /// The giver accepted the digits and sent model access. Not stored yet: the caller tests it.
    Given {
        /// What the giver's machine calls itself (unchecked text, made printable).
        from: String,
        payload: ProvisionPayload,
    },
    /// The giver's machine refused before the digits, and said why.
    Refused(String),
    /// The person at the giver's machine declined, typed other digits, or did not answer.
    Declined,
}

/// Scans `ticket` from a throwaway endpoint. `show_sas` gets the six digits to read out to the
/// giver. Nothing is stored here.
pub async fn receive(
    ticket: &Ticket,
    name: &str,
    net: &Net,
    show_sas: impl FnOnce(&str),
) -> Result<Received> {
    if ticket.k != Purpose::Provision {
        bail!("this code is for pairing or an edge, not for receiving model access");
    }
    let mut builder = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .dns_resolver(crate::dns::resolver())
        .relay_mode(net.relay.clone())
        .clear_ip_transports();
    for addr in &net.bind {
        builder = builder.bind_addr(*addr)?;
    }
    let endpoint = builder.bind().await?;
    if !matches!(net.relay, RelayMode::Disabled) {
        let _ = tokio::time::timeout(ONLINE_WAIT, endpoint.online()).await;
    }
    let mut opts = JoinOptions::new(name, Vec::new(), Vec::new());
    opts.hello_timeout = net.tuning.hello_timeout;
    opts.decision_timeout = net.tuning.decision_timeout;
    let result = join::join(&endpoint, ticket, &opts, show_sas).await;
    endpoint.close().await;
    Ok(match result? {
        JoinResult::Paired(joined) => {
            let info = joined
                .info
                .as_ref()
                .ok_or_else(|| anyhow!("the other device accepted but sent no model access"))?;
            Received::Given {
                from: joined.card.name.clone(),
                payload: parse_payload(info)?,
            }
        }
        JoinResult::Refused(why) => Received::Refused(why),
        JoinResult::Declined { .. } => Received::Declined,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const KEY: &str = "sk-or-v1-provisioned-secret";

    #[test]
    fn the_key_never_appears_in_debug() {
        let payload = ProvisionPayload::new(SetupProvider::OpenRouter, KEY, None).unwrap();
        let info = Some(serde_json::to_value(&payload).unwrap());
        let joined = crate::join::Joined {
            sas: "123456".into(),
            card: Card {
                id: "x".into(),
                name: "giver".into(),
                relays: vec![],
                addrs: vec![],
            },
            info: info.clone(),
        };
        let last = crate::wire::Final {
            result: crate::wire::Outcome::Accepted,
            card: None,
            bind_key: "bind".into(),
            info,
        };
        for text in [
            format!("{payload:?}"),
            format!("{joined:?}"),
            format!("{:?}", JoinResult::Paired(joined.clone())),
            format!("{last:?}"),
            format!(
                "{:?}",
                Received::Given {
                    from: "giver".into(),
                    payload: payload.clone()
                }
            ),
        ] {
            assert!(!text.contains(KEY), "{text}");
        }
    }

    #[test]
    fn parse_payload_refuses_junk() {
        let good = json!({"provider": "open_router", "api_key": KEY});
        assert_eq!(parse_payload(&good).unwrap().api_key, KEY);
        let long = "k".repeat(513);
        let huge_model = "m".repeat(500);
        for bad in [
            json!({"provider": "open_router", "api_key": ""}),
            json!({"provider": "open_router", "api_key": "two words"}),
            json!({"provider": "open_router", "api_key": long}),
            json!({"provider": "openai", "api_key": KEY}),
            json!({"api_key": KEY}),
            json!({"provider": "anthropic", "api_key": KEY, "default_model": huge_model}),
            json!({"provider": "anthropic", "api_key": KEY, "default_model": "a b"}),
            json!("just text"),
        ] {
            assert!(parse_payload(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_registrar_hands_the_payload_out_once() {
        let payload = ProvisionPayload::new(SetupProvider::Anthropic, KEY, None).unwrap();
        let registrar = ProvisionRegistrar::new(payload);
        let joiner = Joiner {
            id: SecretKey::generate().public(),
            name: "phone".into(),
            observed: None,
        };
        assert!(!registrar.handed_over());
        let sent = registrar.accept(&joiner).unwrap().unwrap();
        assert_eq!(
            parse_payload(&sent).unwrap().provider,
            SetupProvider::Anthropic
        );
        assert!(registrar.handed_over());
        assert!(registrar.accept(&joiner).is_err());
    }
}
