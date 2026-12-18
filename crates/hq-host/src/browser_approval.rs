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
//! An approval also carries when it was issued. The host remembers spent approvals only in memory,
//! so it refuses any approval issued before this process started ([`mark_boot`]): one spent
//! before a restart cannot be spent again after it.

use hq_core::approval_key;
use serde_json::Value;
use std::collections::HashMap;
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
/// method and has not run out. The proof is `<expiry>.<mac>`.
pub fn verified_session(params: &Value, method: &str) -> Option<String> {
    let id = params.get(SESSION_PARAM)?.as_str()?;
    let proof = params.get(SESSION_MAC_PARAM)?.as_str()?;
    let (expiry, mac) = proof.split_once('.')?;
    let expiry: u64 = expiry.parse().ok()?;
    let now = now_secs();
    if now >= expiry || expiry > now + SESSION_PROOF_TTL_SECS + CLOCK_SLACK_SECS {
        return None;
    }
    let key = key().ok()?;
    approval_key::verify_hex(&key, &session_message(id, method, expiry), mac)
        .then(|| id.to_string())
}

fn session_message(id: &str, method: &str, expiry: u64) -> String {
    format!("browser-session|{method}|{expiry}|{}:{id}", id.len())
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
    let mut parts = token.splitn(4, '.');
    let (Some(issued), Some(expiry), Some(nonce), Some(mac)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Refusal::Forged);
    };
    let issued: u64 = issued.parse().map_err(|_| Refusal::Forged)?;
    let expiry: u64 = expiry.parse().map_err(|_| Refusal::Forged)?;
    let session = verified_session(params, method).ok_or(Refusal::Forged)?;
    let message = approval_message(method, params, &session, issued, expiry, nonce);
    if !approval_key::verify_hex(&key()?, &message, mac) {
        return Err(Refusal::Forged);
    }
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
    if spent.len() >= SPENT_CAP || spent.contains_key(nonce) {
        return Err(Refusal::Spent);
    }
    spent.insert(nonce.to_string(), expiry);
    Ok(())
}

#[cfg(test)]
mod tests;
