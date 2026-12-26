//! The Google Cloud client the owner already made for the Google command (`gws`), found on one of
//! their computers, so that they need not look for its file again.
//!
//! For the owner's own Lockbox page alone: no tool reaches this. A look says on which computers there
//! is one. The client itself comes only when the owner presses for it, over a link a login may take
//! (`agent_host/native/private_link.rs`), and goes into the Lockbox with the sign-in made from it.
//! The computer's half is `crates/hq-host/src/credential_intake/google.rs`.

use anyhow::{Context as _, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::sign_in::Client;
use crate::agent_host::{self, AgentHostError, OLD_LINK_CODE};

const LOOK: &str = "host.google_client_look";
const TAKE: &str = "host.google_client_take";
/// The longest a computer's own name for a setup may be to be shown.
const MAX_SETUP_CHARS: usize = 60;

/// Where a client is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub computer: String,
    /// The computer's name for it: `gws`, or `gws-work` for a second account.
    pub setup: String,
}

type Answer = std::result::Result<Value, AgentHostError>;

/// Every client on a computer that answers. One that is off or has an older HQ has none to offer.
pub fn everywhere() -> Vec<Place> {
    let Ok(hosts) = agent_host::all_hosts() else {
        return Vec::new();
    };
    // One thread per computer, so ones that are off do not add up their timeouts.
    std::thread::scope(|scope| {
        let asked: Vec<_> = hosts
            .iter()
            .map(|h| scope.spawn(move || places(h.name(), h.credential(LOOK, &json!({})))))
            .collect();
        asked
            .into_iter()
            .filter_map(|a| a.join().ok())
            .flatten()
            .collect()
    })
}

fn places(computer: &str, answer: Answer) -> Vec<Place> {
    let there = answer.ok().and_then(|v| v["there"].as_array().cloned());
    there
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| s.chars().count() <= MAX_SETUP_CHARS && !s.chars().any(char::is_control))
        .map(|s| Place {
            computer: computer.to_string(),
            setup: s.to_string(),
        })
        .collect()
}

/// The client at `place`. Only on the owner's press.
pub fn fetch(place: &Place) -> Result<Client> {
    let host = agent_host::all_hosts()?
        .into_iter()
        .find(|h| h.name() == place.computer)
        .with_context(|| format!("HQ knows no computer called {}", place.computer))?;
    client(
        &place.computer,
        host.credential(TAKE, &json!({ "id": place.setup })),
    )
}

fn client(computer: &str, answer: Answer) -> Result<Client> {
    let mut map = match answer {
        Ok(Value::Object(map)) => map,
        Ok(_) => bail!("{computer} answered in a way HQ cannot read"),
        Err(AgentHostError::Api { code, message }) if code == OLD_LINK_CODE => bail!(message),
        Err(AgentHostError::Api { code, .. }) if code == "not_found" => {
            bail!("the Google setup is no longer on {computer}")
        }
        Err(e) => return Err(anyhow!("{computer} did not give it: {e}")),
    };
    let mut text = |k: &str| match map.remove(k) {
        Some(Value::String(s)) => Zeroizing::new(s),
        _ => Zeroizing::default(),
    };
    let (id, secret) = (text("client_id"), text("client_secret"));
    Client::from_typed(&id, &secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(code: &str) -> Answer {
        Err(AgentHostError::Api {
            code: code.into(),
            message: "The link is an older one. No login was sent.".into(),
        })
    }

    #[test]
    fn a_computer_that_cannot_answer_offers_nothing() {
        let two = places(
            "laptop",
            Ok(json!({ "there": ["gws", "gws-work", "a\nb", 3] })),
        );
        let setups: Vec<&str> = two.iter().map(|p| p.setup.as_str()).collect();
        assert_eq!(setups, ["gws", "gws-work"]);
        assert!(places("laptop", refused("unknown_method")).is_empty());
        assert!(places("laptop", Ok(json!("no"))).is_empty());
    }

    #[test]
    fn what_comes_is_a_client_or_a_reason_without_its_words() {
        let id = "1234-abc.apps.googleusercontent.com";
        let secret = ["planted", "-client"].concat();
        let got = client(
            "laptop",
            Ok(json!({ "client_id": id, "client_secret": secret })),
        )
        .unwrap();
        assert_eq!(
            (got.id.as_str(), got.secret.as_str()),
            (id, secret.as_str())
        );

        let said = |a| client("laptop", a).err().unwrap().to_string();
        let wrong = said(Ok(json!({ "client_id": "x", "client_secret": secret })));
        assert!(!wrong.contains(&secret), "{wrong}");
        assert!(said(refused(OLD_LINK_CODE)).contains("No login was sent"));
        assert!(said(refused("not_found")).contains("no longer on laptop"));
    }
}
