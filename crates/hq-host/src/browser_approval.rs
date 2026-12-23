//! Who may make a `browser` call that changes something: proof of the session that asked and, for
//! a Tier 2 call, the owner's approval. Both are good for exactly one call.
//!
//! The host hands out a one-use **challenge** ([`challenge`]). The `browser` tool signs it, with
//! the method, the digest of the exact params and the session id, into the proof the call carries
//! and, when governance spent an owner card on that call, into an approval. The host accepts a
//! signature only over a challenge it issued and has not yet seen used, then forgets it. So:
//!
//! - a captured call cannot be replayed, nor its proof put on other params (another step);
//! - an approval made for one computer means nothing on another, which never issued the challenge;
//! - a restart forgets every challenge, so nothing signed before it is accepted after it;
//! - only the host's own clock matters (a challenge lives [`CHALLENGE_TTL_SECS`]), so a hub
//!   whose clock is wrong can still act.
//!
//! On the host's own computer the signature is an HMAC under the install's approval key
//! (`hq_core::approval_key`), so a caller that reaches the host socket without that key cannot
//! write one. A host on another computer cannot check that HMAC, and the hub cannot be given the
//! host's key. There the hub signs with the gate key it already uses to call that host
//! (`hq_gate::ClientKey`, Ed25519), and the host checks the signature against its own authorized
//! keys file ([`trust_gate_keys_in`]). Those tokens start with `g1.` and name the signing key; a
//! key that is not listed, or is taken off the list, signs nothing the host accepts. Each kind of
//! token has a purpose of its own (`browser-approval`, `browser-session`), so neither a gate login
//! nor a signature for one purpose can be used for the other.

use hq_core::approval_key;
use serde_json::Value;
use std::collections::HashMap;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The param that carries the approval token.
pub const APPROVAL_PARAM: &str = "_hq_approval";
/// The param that carries the id of the session that asked.
pub const SESSION_PARAM: &str = "_hq_session";
/// The param that carries the signature of that id and of the call.
pub const SESSION_MAC_PARAM: &str = "_hq_session_mac";
/// How long a challenge, and so anything signed over it, stays good.
pub const CHALLENGE_TTL_SECS: u64 = 120;
/// Most challenges waiting to be used; past this the oldest is dropped.
const OUTSTANDING_CAP: usize = 256;

/// Challenges issued and not yet used, each with the moment it runs out.
static OUTSTANDING: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// Starts a token or a session proof the hub signed with its gate key.
const REMOTE_TAG: &str = "g1";
const PURPOSE_APPROVAL: &str = "browser-approval";
const PURPOSE_SESSION: &str = "browser-session";
/// The authorized keys file whose keys may sign for this host. None until the host sets it, and
/// then no remote signature is accepted at all.
#[cfg(unix)]
static GATE_KEYS: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Names the file of keys allowed to call this host's gate (`gate_authorized_keys`), the keys
/// whose signatures count as the owner's approval from another computer. It is read at each use,
/// so a key taken off the file stops working at once.
#[cfg(unix)]
pub fn trust_gate_keys_in(path: PathBuf) {
    *GATE_KEYS.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
}

/// Whether `signature` is a listed gate key's signature over `message` for `purpose`.
#[cfg(unix)]
fn remote_verifies(purpose: &str, message: &str, kid: &str, signature: &str) -> bool {
    let path = GATE_KEYS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    verifies_in(path.as_deref(), purpose, message, kid, signature)
}

/// [`remote_verifies`] against an explicit keys file. No file, or one the gate would not trust
/// (not a plain file of this user, writable by others), verifies nothing.
#[cfg(unix)]
fn verifies_in(
    path: Option<&std::path::Path>,
    purpose: &str,
    message: &str,
    kid: &str,
    signature: &str,
) -> bool {
    let Some(path) = path else {
        return false;
    };
    hq_gate::load_authorized(path)
        .is_ok_and(|keys| hq_gate::verify_for(&keys, kid, purpose, message.as_bytes(), signature))
}

#[cfg(not(unix))]
fn remote_verifies(_purpose: &str, _message: &str, _kid: &str, _signature: &str) -> bool {
    false
}

/// Why a call is not accepted.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Missing,
    Forged,
    /// The signature holds but its challenge is not waiting here: already used, run out, issued
    /// before a restart, or issued by another computer.
    Stale,
    NoKey,
}

fn outstanding() -> std::sync::MutexGuard<'static, Option<HashMap<String, Instant>>> {
    OUTSTANDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// A new one-use challenge: 32 random bytes in hex.
pub fn challenge() -> String {
    challenge_until(Instant::now() + Duration::from_secs(CHALLENGE_TTL_SECS))
}

/// [`challenge`] with an explicit end, for a test of one that ran out.
pub(crate) fn challenge_until(until: Instant) -> String {
    let fresh = hex::encode(rand::random::<[u8; 32]>());
    hold(
        outstanding().get_or_insert_with(HashMap::new),
        fresh.clone(),
        until,
    );
    fresh
}

/// Adds one challenge to the waiting list, dropping what ran out and, past the cap, the one
/// that would run out first.
fn hold(waiting: &mut HashMap<String, Instant>, fresh: String, until: Instant) {
    let now = Instant::now();
    waiting.retain(|_, end| *end > now);
    if waiting.len() >= OUTSTANDING_CAP
        && let Some(oldest) = waiting
            .iter()
            .min_by_key(|(_, end)| **end)
            .map(|(k, _)| k.clone())
    {
        waiting.remove(&oldest);
    }
    waiting.insert(fresh, until);
}

/// Drops every challenge still waiting, so nothing already signed can be used.
pub fn forget_challenges() {
    *outstanding() = None;
}

fn waiting(challenge: &str) -> bool {
    outstanding()
        .as_ref()
        .and_then(|w| w.get(challenge))
        .is_some_and(|end| *end > Instant::now())
}

/// Uses `challenge` up. `false` when it was not waiting.
fn take(challenge: &str) -> bool {
    outstanding()
        .as_mut()
        .and_then(|w| w.remove(challenge))
        .is_some_and(|end| end > Instant::now())
}

fn key() -> Result<Vec<u8>, Refusal> {
    approval_key::load_or_create_key().map_err(|_| Refusal::NoKey)
}

fn message(purpose: &str, method: &str, params: &Value, session: &str, challenge: &str) -> String {
    format!(
        "{purpose}|{method}|{}|{}:{session}|{challenge}",
        approval_key::args_digest(params),
        session.len()
    )
}

fn sign(
    purpose: &str,
    method: &str,
    params: &Value,
    session: &str,
    challenge: &str,
) -> Result<String, Refusal> {
    let mac = approval_key::hmac_hex(
        &key()?,
        &message(purpose, method, params, session, challenge),
    );
    Ok(format!("{challenge}.{mac}"))
}

#[cfg(unix)]
fn sign_remote(
    purpose: &str,
    method: &str,
    params: &Value,
    session: &str,
    challenge: &str,
    key: &hq_gate::ClientKey,
) -> String {
    let kid = key.public_key();
    let text = format!(
        "{}|key={kid}",
        message(purpose, method, params, session, challenge)
    );
    let signature = key.sign_for(purpose, text.as_bytes());
    format!("{REMOTE_TAG}.{kid}.{challenge}.{signature}")
}

/// The signature the host expects with `session` on a call to `method` with these `params`.
pub fn session_proof(
    method: &str,
    params: &Value,
    session: &str,
    challenge: &str,
) -> Result<String, Refusal> {
    sign(PURPOSE_SESSION, method, params, session, challenge)
}

/// The owner's approval of a call to `method` with exactly these `params`, asked by `session`.
pub fn issue(
    method: &str,
    params: &Value,
    session: &str,
    challenge: &str,
) -> Result<String, Refusal> {
    sign(PURPOSE_APPROVAL, method, params, session, challenge)
}

/// [`session_proof`] for a host on another computer: signed with the gate key the hub calls that
/// host with.
#[cfg(unix)]
pub fn session_proof_remote(
    method: &str,
    params: &Value,
    session: &str,
    challenge: &str,
    key: &hq_gate::ClientKey,
) -> String {
    sign_remote(PURPOSE_SESSION, method, params, session, challenge, key)
}

/// [`issue`] for a host on another computer.
#[cfg(unix)]
pub fn issue_remote(
    method: &str,
    params: &Value,
    session: &str,
    challenge: &str,
    key: &hq_gate::ClientKey,
) -> String {
    sign_remote(PURPOSE_APPROVAL, method, params, session, challenge, key)
}

/// The challenge `token` signs, when the signature holds for this purpose, call and session.
fn verified(
    purpose: &str,
    token: &str,
    method: &str,
    params: &Value,
    session: &str,
) -> Result<String, Refusal> {
    if let Some(rest) = token
        .strip_prefix(REMOTE_TAG)
        .and_then(|t| t.strip_prefix('.'))
    {
        let mut parts = rest.splitn(3, '.');
        let (Some(kid), Some(challenge), Some(signature)) =
            (parts.next(), parts.next(), parts.next())
        else {
            return Err(Refusal::Forged);
        };
        let text = format!(
            "{}|key={kid}",
            message(purpose, method, params, session, challenge)
        );
        return remote_verifies(purpose, &text, kid, signature)
            .then(|| challenge.to_string())
            .ok_or(Refusal::Forged);
    }
    let (challenge, mac) = token.split_once('.').ok_or(Refusal::Forged)?;
    let text = message(purpose, method, params, session, challenge);
    approval_key::verify_hex(&key()?, &text, mac)
        .then(|| challenge.to_string())
        .ok_or(Refusal::Forged)
}

/// The session and the challenge a call's proof holds for, without using the challenge up.
fn proven(method: &str, params: &Value) -> Result<(String, String), Refusal> {
    let field = |k: &str| params.get(k).and_then(Value::as_str);
    let (Some(session), Some(proof)) = (field(SESSION_PARAM), field(SESSION_MAC_PARAM)) else {
        return Err(Refusal::Missing);
    };
    let challenge = verified(PURPOSE_SESSION, proof, method, params, session)?;
    if !waiting(&challenge) {
        return Err(Refusal::Stale);
    }
    Ok((session.to_string(), challenge))
}

/// The session id in `params`, if its proof holds for this call and its challenge is still
/// unused. Nothing is used up.
pub fn verified_session(method: &str, params: &Value) -> Result<String, Refusal> {
    proven(method, params).map(|(session, _)| session)
}

/// Accepts a call that needs a proven session but no card (an ordinary step under a grant, a
/// revoke), once.
pub fn spend_call(method: &str, params: &Value) -> Result<String, Refusal> {
    let (session, challenge) = proven(method, params)?;
    take(&challenge).then_some(session).ok_or(Refusal::Stale)
}

/// Accepts a call the owner approved on a card, once: its proof and its approval must sign the
/// same challenge.
pub fn consume(method: &str, params: &Value) -> Result<String, Refusal> {
    let token = params
        .get(APPROVAL_PARAM)
        .and_then(Value::as_str)
        .ok_or(Refusal::Missing)?;
    let (session, challenge) = proven(method, params)?;
    let approved = verified(PURPOSE_APPROVAL, token, method, params, &session)?;
    if approved != challenge {
        return Err(Refusal::Forged);
    }
    take(&challenge).then_some(session).ok_or(Refusal::Stale)
}

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
mod remote_tests;
