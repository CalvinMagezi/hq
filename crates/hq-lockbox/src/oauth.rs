//! What every OAuth sign-in in the owner's browser needs: the random words, the ones that wait for
//! the browser to come back, and reading the address it came back to.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore as _;
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};
use url::Url;
use zeroize::Zeroizing;

use crate::error::{LockboxError, Result};

const RANDOM_BYTES: usize = 32;
const TTL: Duration = Duration::from_secs(20 * 60);
const MAX_WAITING: usize = 8;
const MAX_PASTE: usize = 8_000;

/// A random word: a `state` or a PKCE verifier.
pub fn random() -> Zeroizing<String> {
    let mut bytes = Zeroizing::new([0u8; RANDOM_BYTES]);
    OsRng.fill_bytes(&mut *bytes);
    Zeroizing::new(URL_SAFE_NO_PAD.encode(*bytes))
}

/// The PKCE challenge (S256) of a verifier.
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Sign-ins the owner began and nobody has answered. Each works once, for twenty minutes.
pub struct Waiting<T>(Mutex<HashMap<String, (Instant, T)>>);

impl<T> Default for Waiting<T> {
    fn default() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}

impl<T> Waiting<T> {
    pub fn add(&self, state: &str, pending: T) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, (born, _)| born.elapsed() < TTL);
        if all.len() >= MAX_WAITING {
            all.clear();
        }
        all.insert(state.to_string(), (Instant::now(), pending));
    }

    pub fn take(&self, state: &str) -> Result<T> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.remove(state)
            .filter(|(born, _)| born.elapsed() < TTL)
            .map(|(_, pending)| pending)
            .ok_or_else(|| {
                LockboxError::Invalid(
                    "This sign-in was not started here, or has expired. Start it again.".into(),
                )
            })
    }
}

/// What a service added to the address it sent the browser back to.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
pub struct Returned {
    pub state: String,
    pub code: String,
    /// The service's own name for itself (RFC 9207).
    pub iss: Option<String>,
}

impl Returned {
    /// From the address the owner copied out of a browser on another device.
    pub fn read(address: &str) -> Result<Self> {
        let bad = || {
            LockboxError::Invalid(
                "Copy the whole address the browser stopped at. It starts with http://127.0.0.1"
                    .into(),
            )
        };
        if address.len() > MAX_PASTE {
            return Err(bad());
        }
        let url = Url::parse(address.trim()).map_err(|_| bad())?;
        let get = |k: &str| {
            url.query_pairs()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.into_owned())
        };
        Ok(Self {
            state: get("state").ok_or_else(bad)?,
            code: get("code").unwrap_or_default(),
            iss: get("iss"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_sign_in_works_once() {
        let all = Waiting::default();
        all.add("a", 1);
        assert_eq!(all.take("a").unwrap(), 1);
        assert!(all.take("a").is_err() && all.take("b").is_err());
        for n in 0..=MAX_WAITING {
            all.add(&n.to_string(), n);
        }
        assert!(all.take("0").is_err());
        assert_eq!(all.take(&MAX_WAITING.to_string()).unwrap(), MAX_WAITING);
    }

    #[test]
    fn the_pasted_address_is_read_whole_or_refused() {
        let r = Returned::read(" http://127.0.0.1:1/back?code=c%2B&state=s&iss=https%3A%2F%2Fa ")
            .unwrap();
        assert_eq!((r.state.as_str(), r.code.as_str()), ("s", "c+"));
        assert_eq!(r.iss.as_deref(), Some("https://a"));
        for bad in [
            "hello",
            "http://127.0.0.1:1/back?code=c",
            &"x".repeat(9_000),
        ] {
            assert!(Returned::read(bad).is_err());
        }
    }

    /// The example of RFC 7636, appendix B.
    #[test]
    fn the_challenge_is_the_standard_one() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
}
