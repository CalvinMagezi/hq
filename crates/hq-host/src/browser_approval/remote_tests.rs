//! A hub on another computer signs with its gate key; this host checks that against its own
//! authorized keys file.

use super::*;
use hq_gate::ClientKey;
use serde_json::json;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

struct Keys {
    dir: tempfile::TempDir,
    /// One writer at a time: removing a line replaces the whole file.
    writes: Mutex<()>,
}

fn keys() -> &'static Keys {
    static KEYS: OnceLock<Keys> = OnceLock::new();
    KEYS.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        trust_gate_keys_in(dir.path().join("gate_authorized_keys"));
        Keys {
            dir,
            writes: Mutex::new(()),
        }
    })
}

fn authorized_file() -> std::path::PathBuf {
    keys().dir.path().join("gate_authorized_keys")
}

/// A fresh hub key, listed in the host's authorized keys when `listed`.
fn hub_key(listed: bool) -> ClientKey {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let key = ClientKey::load_or_create(&keys().dir.path().join(format!("hub-{n}.key"))).unwrap();
    if listed {
        let _w = keys().writes.lock().unwrap();
        hq_gate::append_authorized(&authorized_file(), &key.public_key(), &[], "test hub").unwrap();
    }
    key
}

fn with_session(method: &str, mut params: Value, id: &str, c: &str, key: &ClientKey) -> Value {
    params[SESSION_PARAM] = json!(id);
    params[SESSION_MAC_PARAM] = json!(session_proof_remote(method, &params, id, c, key));
    params
}

fn approved(method: &str, params: Value, id: &str, key: &ClientKey) -> Value {
    let c = challenge();
    let mut p = with_session(method, params, id, &c, key);
    p[APPROVAL_PARAM] = json!(issue_remote(method, &p, id, &c, key));
    p
}

fn step() -> Value {
    json!({"step": {"kind": "click"}})
}

#[test]
fn a_listed_hubs_approval_is_accepted_once() {
    let key = hub_key(true);
    let p = approved("browser.act", step(), "web:t1", &key);
    assert_eq!(consume("browser.act", &p).unwrap(), "web:t1");
    assert_eq!(consume("browser.act", &p), Err(Refusal::Stale));
}

#[test]
fn a_key_the_host_does_not_list_signs_nothing() {
    let key = hub_key(false);
    let p = approved("browser.grant", json!({"profile": "p1"}), "web:t1", &key);
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
    assert!(verified_session("browser.grant", &p).is_err());
}

#[test]
fn taking_a_key_off_the_list_ends_what_it_signed_at_once() {
    let key = hub_key(true);
    let p = approved("browser.grant", json!({"profile": "p1"}), "web:t1", &key);
    assert!(verified_session("browser.grant", &p).is_ok());
    {
        let _w = keys().writes.lock().unwrap();
        let public = key.public_key();
        hq_gate::remove_authorized(&authorized_file(), |k, _| k == public).unwrap();
    }
    assert!(verified_session("browser.grant", &p).is_err());
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
}

#[test]
fn another_method_other_params_or_another_session_refuse() {
    let key = hub_key(true);
    let p = approved("browser.act", step(), "web:t1", &key);
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
    let mut other = p.clone();
    other["step"]["kind"] = json!("press");
    assert_eq!(consume("browser.act", &other), Err(Refusal::Forged));
    let mut swapped = p.clone();
    swapped[SESSION_PARAM] = json!("web:t2");
    assert_eq!(consume("browser.act", &swapped), Err(Refusal::Forged));
    assert!(consume("browser.act", &p).is_ok(), "none of that spent it");
}

#[test]
fn naming_another_listed_key_does_not_borrow_its_authority() {
    // Two hubs are listed. One signs, then the token is rewritten to name the other key.
    let (mine, theirs) = (hub_key(true), hub_key(true));
    let p = approved("browser.act", step(), "web:t1", &mine);
    let renamed = |field: &str| {
        let mut out = p.clone();
        out[field] = json!(p[field].as_str().unwrap().replacen(
            &mine.public_key(),
            &theirs.public_key(),
            1
        ));
        out
    };
    assert_eq!(
        consume("browser.act", &renamed(APPROVAL_PARAM)),
        Err(Refusal::Forged)
    );
    assert!(verified_session("browser.act", &renamed(SESSION_MAC_PARAM)).is_err());
}

#[test]
fn an_approval_signature_is_not_a_session_proof_and_the_reverse() {
    let key = hub_key(true);
    let p = approved("browser.act", step(), "web:t1", &key);
    let mut swapped = p.clone();
    swapped[SESSION_MAC_PARAM] = p[APPROVAL_PARAM].clone();
    assert!(verified_session("browser.act", &swapped).is_err());
    let mut other = p.clone();
    other[APPROVAL_PARAM] = p[SESSION_MAC_PARAM].clone();
    assert_eq!(consume("browser.act", &other), Err(Refusal::Forged));
}

#[test]
fn garbage_tokens_never_panic_or_pass() {
    let key = hub_key(true);
    let base = with_session("browser.grant", json!({}), "web:t1", &challenge(), &key);
    for token in [
        "g1",
        "g1.",
        "g1..",
        "g1.a.b.c.d.e",
        "g1.x.n.sig",
        &format!("g1.{}.n", key.public_key()),
        &format!("g1.{}.n.s", key.public_key()),
        "g1.\u{0}.\u{0}",
    ] {
        let mut p = base.clone();
        p[APPROVAL_PARAM] = json!(token);
        assert_eq!(
            consume("browser.grant", &p),
            Err(Refusal::Forged),
            "{token}"
        );
    }
}

#[test]
fn an_unlisted_approval_is_refused_even_under_a_listed_keys_session_proof() {
    let (listed, unlisted) = (hub_key(true), hub_key(false));
    let c = challenge();
    let mut p = with_session("browser.grant", json!({}), "web:t1", &c, &listed);
    p[APPROVAL_PARAM] = json!(issue_remote("browser.grant", &p, "web:t1", &c, &unlisted));
    assert!(verified_session("browser.grant", &p).is_ok());
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
}

#[test]
fn no_file_or_a_file_others_can_write_trusts_nothing() {
    let key = hub_key(false);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("keys");
    hq_gate::append_authorized(&file, &key.public_key(), &[], "x").unwrap();
    let sig = key.sign_for(PURPOSE_SESSION, b"m");
    assert!(verifies_in(
        Some(&file),
        PURPOSE_SESSION,
        "m",
        &key.public_key(),
        &sig
    ));
    assert!(!verifies_in(
        None,
        PURPOSE_SESSION,
        "m",
        &key.public_key(),
        &sig
    ));
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    assert!(!verifies_in(
        Some(&file),
        PURPOSE_SESSION,
        "m",
        &key.public_key(),
        &sig
    ));
    assert!(!verifies_in(
        Some(&dir.path().join("missing")),
        PURPOSE_SESSION,
        "m",
        &key.public_key(),
        &sig
    ));
}
