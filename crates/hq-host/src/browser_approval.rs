//! The owner's approval of one Tier 2 `browser` call, as a capability the host spends once.
//!
//! The `browser` tool mints it after governance spent an owner card on exactly that call. It is
//! an HMAC under the install's approval key (`hq_core::approval_key`), so a caller that reaches
//! the host socket without that key cannot write one. It names the RPC method, the digest of the
//! executed params and the session that asked, it expires, and the host accepts it once.
//!
//! The same key signs the session id the tool sends with a call (`session_proof`), so a caller
//! cannot borrow another session's grant by naming it. That proof names the method it is for and
//! expires after [`SESSION_PROOF_TTL_SECS`], so one captured from a call cannot be replayed later
//! or on another method.
//!
//! A host on another computer cannot check an HMAC under the hub's key, and the hub cannot be given
//! the host's. There the hub signs with the gate key it already uses to call that host
//! (`hq_gate::ClientKey`, Ed25519), and the host checks the signature against its own authorized
//! keys file ([`trust_gate_keys_in`]). Those tokens start with `g1.` and name the signing key; a
//! key that is not listed, or is taken off the list, signs nothing the host accepts. The signed
//! text is the same one the HMAC covers plus the key's name, under a purpose of its own
//! (`browser-approval`, `browser-session`), so neither a gate login nor a signature for one
//! purpose can be used for another. The rest (method, params digest, session, expiry, one use,
//! nothing from before this start) is checked the same way for both.
//!
//! An approval also carries when it was issued. The host remembers spent approvals only in memory,
//! so it refuses any approval issued before this process started ([`mark_boot`]): one spent
//! before a restart cannot be spent again after it.

use hq_core::approval_key;
use serde_json::Value;
use std::collections::HashMap;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// The param that carries the approval token.
pub const APPROVAL_PARAM: &str = "_hq_approval";
/// The param that carries the id of the session that asked.
pub const SESSION_PARAM: &str = "_hq_session";
/// The param that carries the signature of that id.
pub const SESSION_MAC_PARAM: &str = "_hq_session_mac";
/// How long an approval stays good after the owner said yes.
pub const APPROVAL_TTL_SECS: u64 = 120;
/// How long the signed session id that comes with a call stays good.
pub const SESSION_PROOF_TTL_SECS: u64 = 300;
/// Most spent approvals the host remembers; older ones are past their expiry by then.
const SPENT_CAP: usize = 4096;
/// Slack for a clock read a moment apart on the tool's side and the host's.
const CLOCK_SLACK_SECS: u64 = 5;
static NONCE_SEQ: AtomicU64 = AtomicU64::new(0);
/// When this process started (seconds since the epoch), set once.
static BOOT: OnceLock<u64> = OnceLock::new();

static SPENT: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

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

/// Why a call has no valid approval.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Missing,
    Forged,
    Expired,
    Spent,
    /// Issued before this process started: the spent list did not survive the restart, so the
    /// owner is asked again instead.
    BeforeRestart,
    NoKey,
}

pub(crate) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Records that this process has started. The host calls it as it starts; any use of this module
/// does it otherwise, so a test process or the tool's own process has a start time too.
pub fn mark_boot() {
    BOOT.get_or_init(now_secs);
}

fn boot() -> u64 {
    *BOOT.get_or_init(now_secs)
}

fn key() -> Result<Vec<u8>, Refusal> {
    approval_key::load_or_create_key().map_err(|_| Refusal::NoKey)
}

fn approval_message(
    method: &str,
    params: &Value,
    session: &str,
    issued: u64,
    expiry: u64,
    nonce: &str,
) -> String {
    format!(
        "browser-approval|{method}|{}|{}:{session}|{issued}|{expiry}|{nonce}",
        approval_key::args_digest(params),
        session.len()
    )
}

/// A name no other approval has: the clock, the process and a counter. It need not be secret,
/// because the signature covers it.
fn fresh_nonce() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = NONCE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:x}-{:x}-{seq:x}", std::process::id())
}

/// The session id in `params` that a call to `method` carries, if its signature holds, names that
/// method and has not run out. The proof is `<expiry>.<mac>` from this install, or
/// `g1.<key>.<expiry>.<signature>` from a hub that signs with its gate key.
pub fn verified_session(params: &Value, method: &str) -> Option<String> {
    let id = params.get(SESSION_PARAM)?.as_str()?;
    let proof = params.get(SESSION_MAC_PARAM)?.as_str()?;
    let now = now_secs();
    let in_window =
        |expiry: u64| now < expiry && expiry <= now + SESSION_PROOF_TTL_SECS + CLOCK_SLACK_SECS;
    if let Some(rest) = proof
        .strip_prefix(REMOTE_TAG)
        .and_then(|r| r.strip_prefix('.'))
    {
        let mut parts = rest.splitn(3, '.');
        let (kid, expiry, signature) = (parts.next()?, parts.next()?, parts.next()?);
        let expiry: u64 = expiry.parse().ok()?;
        if !in_window(expiry) {
            return None;
        }
        let message = remote_session_message(id, method, expiry, kid);
        return remote_verifies(PURPOSE_SESSION, &message, kid, signature).then(|| id.to_string());
    }
    let (expiry, mac) = proof.split_once('.')?;
    let expiry: u64 = expiry.parse().ok()?;
    if !in_window(expiry) {
        return None;
    }
    let key = key().ok()?;
    approval_key::verify_hex(&key, &session_message(id, method, expiry), mac)
        .then(|| id.to_string())
}

fn session_message(id: &str, method: &str, expiry: u64) -> String {
    format!("browser-session|{method}|{expiry}|{}:{id}", id.len())
}

fn remote_session_message(id: &str, method: &str, expiry: u64, kid: &str) -> String {
    format!("{}|key={kid}", session_message(id, method, expiry))
}

fn remote_approval_message(
    method: &str,
    params: &Value,
    session: &str,
    issued: u64,
    expiry: u64,
    nonce: &str,
    kid: &str,
) -> String {
    format!(
        "{}|key={kid}",
        approval_message(method, params, session, issued, expiry, nonce)
    )
}

/// [`session_proof`] for a host on another computer: signed with the gate key the hub calls that
/// host with.
#[cfg(unix)]
pub fn session_proof_remote(id: &str, method: &str, key: &hq_gate::ClientKey) -> String {
    session_proof_remote_until(id, method, key, now_secs() + SESSION_PROOF_TTL_SECS)
}

/// [`session_proof_remote`] with an explicit end, for a test of an expired one.
#[cfg(unix)]
pub fn session_proof_remote_until(
    id: &str,
    method: &str,
    key: &hq_gate::ClientKey,
    expiry: u64,
) -> String {
    let kid = key.public_key();
    let signature = key.sign_for(
        PURPOSE_SESSION,
        remote_session_message(id, method, expiry, &kid).as_bytes(),
    );
    format!("{REMOTE_TAG}.{kid}.{expiry}.{signature}")
}

/// The signature the host expects with session `id` on a call to `method`.
pub fn session_proof(id: &str, method: &str) -> Result<String, Refusal> {
    session_proof_until(id, method, now_secs() + SESSION_PROOF_TTL_SECS)
}

/// [`session_proof`] with an explicit end, for a test of an expired one.
pub fn session_proof_until(id: &str, method: &str, expiry: u64) -> Result<String, Refusal> {
    let mac = approval_key::hmac_hex(&key()?, &session_message(id, method, expiry));
    Ok(format!("{expiry}.{mac}"))
}

/// An approval for `method` with exactly these `params`, asked by `session`, good until `expiry`
/// (seconds since the epoch).
pub fn issue_until(
    method: &str,
    params: &Value,
    session: &str,
    expiry: u64,
) -> Result<String, Refusal> {
    let nonce = fresh_nonce();
    let issued = now_secs().max(boot());
    let mac = approval_key::hmac_hex(
        &key()?,
        &approval_message(method, params, session, issued, expiry, &nonce),
    );
    Ok(format!("{issued}.{expiry}.{nonce}.{mac}"))
}

/// [`issue_until`] for a host on another computer, signed with the gate key the hub calls it with.
/// `issued` is the hub's own clock: the host takes a slack of [`CLOCK_SLACK_SECS`] and the token
/// lives [`APPROVAL_TTL_SECS`], so a hub whose clock runs far ahead or behind gets refused.
#[cfg(unix)]
pub fn issue_remote_until(
    method: &str,
    params: &Value,
    session: &str,
    key: &hq_gate::ClientKey,
    issued: u64,
    expiry: u64,
) -> String {
    let nonce = fresh_nonce();
    let kid = key.public_key();
    let signature = key.sign_for(
        PURPOSE_APPROVAL,
        remote_approval_message(method, params, session, issued, expiry, &nonce, &kid).as_bytes(),
    );
    format!("{REMOTE_TAG}.{kid}.{issued}.{expiry}.{nonce}.{signature}")
}

/// An approval for a host on another computer that lasts [`APPROVAL_TTL_SECS`].
#[cfg(unix)]
pub fn issue_remote(
    method: &str,
    params: &Value,
    session: &str,
    key: &hq_gate::ClientKey,
) -> String {
    let now = now_secs();
    issue_remote_until(method, params, session, key, now, now + APPROVAL_TTL_SECS)
}

/// An approval that lasts [`APPROVAL_TTL_SECS`].
pub fn issue(method: &str, params: &Value, session: &str) -> Result<String, Refusal> {
    issue_until(method, params, session, now_secs() + APPROVAL_TTL_SECS)
}

/// Checks the approval `params` carry for `method` and spends it. A second use, an expired
/// token, one issued before this process started, another method, other params or another session
/// all refuse.
pub fn consume(method: &str, params: &Value) -> Result<(), Refusal> {
    consume_after(method, params, boot())
}

/// [`consume`] for a host that started at `boot` (seconds since the epoch).
fn consume_after(method: &str, params: &Value, boot: u64) -> Result<(), Refusal> {
    let token = params
        .get(APPROVAL_PARAM)
        .and_then(Value::as_str)
        .ok_or(Refusal::Missing)?;
    let remote = token
        .strip_prefix(REMOTE_TAG)
        .and_then(|t| t.strip_prefix('.'));
    let (kid, rest) = match remote {
        Some(rest) => {
            let (kid, rest) = rest.split_once('.').ok_or(Refusal::Forged)?;
            (Some(kid), rest)
        }
        None => (None, token),
    };
    let mut parts = rest.splitn(4, '.');
    let (Some(issued), Some(expiry), Some(nonce), Some(mac)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Refusal::Forged);
    };
    let issued: u64 = issued.parse().map_err(|_| Refusal::Forged)?;
    let expiry: u64 = expiry.parse().map_err(|_| Refusal::Forged)?;
    let session = verified_session(params, method).ok_or(Refusal::Forged)?;
    let signed = match kid {
        Some(kid) => remote_verifies(
            PURPOSE_APPROVAL,
            &remote_approval_message(method, params, &session, issued, expiry, nonce, kid),
            kid,
            mac,
        ),
        None => {
            let message = approval_message(method, params, &session, issued, expiry, nonce);
            approval_key::verify_hex(&key()?, &message, mac)
        }
    };
    if !signed {
        return Err(Refusal::Forged);
    }
    // A name only the signer picked: keyed by who signed it, so one listed key cannot spend or
    // block another's.
    let spent_key = format!("{}|{nonce}", kid.unwrap_or(""));
    let now = now_secs();
    if now >= expiry {
        return Err(Refusal::Expired);
    }
    // Signed, so these hold for a token this install wrote; a bad one is a bug or a forgery.
    if expiry < issued || expiry - issued > APPROVAL_TTL_SECS || issued > now + CLOCK_SLACK_SECS {
        return Err(Refusal::Forged);
    }
    if issued < boot {
        return Err(Refusal::BeforeRestart);
    }
    let mut guard = SPENT.lock().expect("spent lock poisoned");
    let spent = guard.get_or_insert_with(HashMap::new);
    spent.retain(|_, until| *until > now);
    if spent.len() >= SPENT_CAP || spent.contains_key(&spent_key) {
        return Err(Refusal::Spent);
    }
    spent.insert(spent_key, expiry);
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
mod remote_tests;
