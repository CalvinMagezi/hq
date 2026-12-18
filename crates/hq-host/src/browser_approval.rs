//! The owner's approval of one Tier 2 `browser` call, as a capability the host spends once.
//!
//! The `browser` tool mints it after governance spent an owner card on exactly that call. It is
//! an HMAC under the install's approval key (`hq_core::approval_key`), so a caller that reaches
//! the host socket without that key cannot write one. It names the RPC method, the digest of the
//! executed params and the session that asked, it expires, and the host accepts it once.
//!
//! The same key signs the session id the tool sends with a call (`session_proof`), so a caller
//! cannot borrow another session's grant by naming it.

use hq_core::approval_key;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The param that carries the approval token.
pub const APPROVAL_PARAM: &str = "_hq_approval";
/// The param that carries the id of the session that asked.
pub const SESSION_PARAM: &str = "_hq_session";
/// The param that carries the signature of that id.
pub const SESSION_MAC_PARAM: &str = "_hq_session_mac";
/// How long an approval stays good after the owner said yes.
pub const APPROVAL_TTL_SECS: u64 = 120;
/// Most spent approvals the host remembers; older ones are past their expiry by then.
const SPENT_CAP: usize = 4096;
static NONCE_SEQ: AtomicU64 = AtomicU64::new(0);

static SPENT: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// Why a call has no valid approval.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Missing,
    Forged,
    Expired,
    Spent,
    NoKey,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn key() -> Result<Vec<u8>, Refusal> {
    approval_key::load_or_create_key().map_err(|_| Refusal::NoKey)
}

fn approval_message(
    method: &str,
    params: &Value,
    session: &str,
    expiry: u64,
    nonce: &str,
) -> String {
    format!(
        "browser-approval|{method}|{}|{}:{session}|{expiry}|{nonce}",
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

/// The session id in `params`, if its signature holds.
pub fn verified_session(params: &Value) -> Option<String> {
    let id = params.get(SESSION_PARAM)?.as_str()?;
    let mac = params.get(SESSION_MAC_PARAM)?.as_str()?;
    let key = key().ok()?;
    approval_key::verify_hex(&key, &session_message(id), mac).then(|| id.to_string())
}

fn session_message(id: &str) -> String {
    format!("browser-session|{}:{id}", id.len())
}

/// The signature the host expects with session `id`.
pub fn session_proof(id: &str) -> Result<String, Refusal> {
    Ok(approval_key::hmac_hex(&key()?, &session_message(id)))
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
    let mac = approval_key::hmac_hex(
        &key()?,
        &approval_message(method, params, session, expiry, &nonce),
    );
    Ok(format!("{expiry}.{nonce}.{mac}"))
}

/// An approval that lasts [`APPROVAL_TTL_SECS`].
pub fn issue(method: &str, params: &Value, session: &str) -> Result<String, Refusal> {
    issue_until(method, params, session, now_secs() + APPROVAL_TTL_SECS)
}

/// Checks the approval `params` carry for `method` and spends it. A second use, an expired
/// token, another method, other params or another session all refuse.
pub fn consume(method: &str, params: &Value) -> Result<(), Refusal> {
    let token = params
        .get(APPROVAL_PARAM)
        .and_then(Value::as_str)
        .ok_or(Refusal::Missing)?;
    let mut parts = token.splitn(3, '.');
    let (Some(expiry), Some(nonce), Some(mac)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(Refusal::Forged);
    };
    let expiry: u64 = expiry.parse().map_err(|_| Refusal::Forged)?;
    let session = verified_session(params).ok_or(Refusal::Forged)?;
    let message = approval_message(method, params, &session, expiry, nonce);
    if !approval_key::verify_hex(&key()?, &message, mac) {
        return Err(Refusal::Forged);
    }
    let now = now_secs();
    if now >= expiry {
        return Err(Refusal::Expired);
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
