//! A hub on another computer signs with its gate key; this host checks that against its own
//! authorized keys file.

use super::*;
use hq_gate::ClientKey;
use serde_json::json;
use std::sync::OnceLock;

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
    let n = NONCE_SEQ.fetch_add(1, Ordering::Relaxed);
    let key = ClientKey::load_or_create(&keys().dir.path().join(format!("hub-{n}.key"))).unwrap();
    if listed {
        let _w = keys().writes.lock().unwrap();
        hq_gate::append_authorized(&authorized_file(), &key.public_key(), &[], "test hub").unwrap();
    }
    key
}

fn with_session(mut params: Value, id: &str, method: &str, key: &ClientKey) -> Value {
    params[SESSION_PARAM] = json!(id);
    params[SESSION_MAC_PARAM] = json!(session_proof_remote(id, method, key));
    params
}

fn approved(method: &str, params: Value, id: &str, key: &ClientKey) -> Value {
    let mut p = with_session(params, id, method, key);
    p[APPROVAL_PARAM] = json!(issue_remote(method, &p, id, key));
    p
}

#[test]
fn a_listed_hubs_approval_is_accepted_once() {
    let key = hub_key(true);
    let p = approved(
        "browser.act",
        json!({"step": {"kind": "click"}}),
        "web:t1",
        &key,
    );
    assert_eq!(consume("browser.act", &p), Ok(()));
    assert_eq!(consume("browser.act", &p), Err(Refusal::Spent));
}

#[test]
fn a_key_the_host_does_not_list_signs_nothing() {
    let key = hub_key(false);
    let p = approved("browser.grant", json!({"profile": "p1"}), "web:t1", &key);
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
    assert_eq!(verified_session(&p, "browser.grant"), None);
}

#[test]
fn taking_a_key_off_the_list_ends_what_it_signed_at_once() {
    let key = hub_key(true);
    let p = approved("browser.grant", json!({"profile": "p1"}), "web:t1", &key);
    assert!(verified_session(&p, "browser.grant").is_some());
    {
        let _w = keys().writes.lock().unwrap();
        let public = key.public_key();
        hq_gate::remove_authorized(&authorized_file(), |k, _| k == public).unwrap();
    }
    assert_eq!(verified_session(&p, "browser.grant"), None);
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
}

#[test]
fn another_method_other_params_or_another_session_refuse() {
    let key = hub_key(true);
    let p = approved(
        "browser.act",
        json!({"step": {"kind": "click"}}),
        "web:t1",
        &key,
    );
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
    let mut other = p.clone();
    other["step"]["kind"] = json!("press");
    assert_eq!(consume("browser.act", &other), Err(Refusal::Forged));
    let mut swapped = p.clone();
    swapped[SESSION_PARAM] = json!("web:t2");
    assert_eq!(consume("browser.act", &swapped), Err(Refusal::Forged));
    assert_eq!(consume("browser.act", &p), Ok(()), "none of that spent it");
}

#[test]
fn naming_another_listed_key_does_not_borrow_its_authority() {
    // Two hubs are listed. One signs, then the token is rewritten to name the other key.
    let (mine, theirs) = (hub_key(true), hub_key(true));
    let p = approved(
        "browser.act",
        json!({"step": {"kind": "click"}}),
        "web:t1",
        &mine,
    );
    let token =
        p[APPROVAL_PARAM]
            .as_str()
            .unwrap()
            .replacen(&mine.public_key(), &theirs.public_key(), 1);
    let mut swapped = p.clone();
    swapped[APPROVAL_PARAM] = json!(token);
    assert_eq!(consume("browser.act", &swapped), Err(Refusal::Forged));
    let proof = p[SESSION_MAC_PARAM].as_str().unwrap().replacen(
        &mine.public_key(),
        &theirs.public_key(),
        1,
    );
    let mut renamed = p.clone();
    renamed[SESSION_MAC_PARAM] = json!(proof);
    assert_eq!(verified_session(&renamed, "browser.act"), None);
}

#[test]
fn an_expired_or_too_long_lived_or_pre_restart_approval_is_refused() {
    let key = hub_key(true);
    let now = now_secs();
    let mut p = with_session(json!({}), "web:t1", "browser.grant", &key);
    p[APPROVAL_PARAM] = json!(issue_remote_until(
        "browser.grant",
        &p,
        "web:t1",
        &key,
        now - 100,
        now - 1
    ));
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Expired));

    p[APPROVAL_PARAM] = json!(issue_remote_until(
        "browser.grant",
        &p,
        "web:t1",
        &key,
        now,
        now + APPROVAL_TTL_SECS + 60
    ));
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));

    // Issued in the future beyond the clock slack.
    p[APPROVAL_PARAM] = json!(issue_remote_until(
        "browser.grant",
        &p,
        "web:t1",
        &key,
        now + 60,
        now + 120
    ));
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));

    let q = approved(
        "browser.act",
        json!({"step": {"kind": "click"}}),
        "web:t1",
        &key,
    );
    assert_eq!(
        consume_after("browser.act", &q, now + 10),
        Err(Refusal::BeforeRestart)
    );
    assert_eq!(consume("browser.act", &q), Ok(()));
}

#[test]
fn a_session_proof_from_a_hub_names_its_method_and_runs_out() {
    let key = hub_key(true);
    let mut p = json!({SESSION_PARAM: "web:t1"});
    p[SESSION_MAC_PARAM] = json!(session_proof_remote("web:t1", "browser.revoke", &key));
    assert_eq!(
        verified_session(&p, "browser.revoke").as_deref(),
        Some("web:t1")
    );
    assert_eq!(verified_session(&p, "browser.act"), None);
    p[SESSION_PARAM] = json!("web:t2");
    assert_eq!(verified_session(&p, "browser.revoke"), None);

    let mut old = json!({SESSION_PARAM: "web:t1"});
    old[SESSION_MAC_PARAM] = json!(session_proof_remote_until(
        "web:t1",
        "browser.revoke",
        &key,
        now_secs() - 1
    ));
    assert_eq!(verified_session(&old, "browser.revoke"), None);
    let mut long = json!({SESSION_PARAM: "web:t1"});
    long[SESSION_MAC_PARAM] = json!(session_proof_remote_until(
        "web:t1",
        "browser.revoke",
        &key,
        now_secs() + SESSION_PROOF_TTL_SECS + 600
    ));
    assert_eq!(verified_session(&long, "browser.revoke"), None);
}

#[test]
fn an_approval_signature_is_not_a_session_proof_and_the_reverse() {
    let key = hub_key(true);
    let p = approved(
        "browser.act",
        json!({"step": {"kind": "click"}}),
        "web:t1",
        &key,
    );
    // The approval's signature offered as the session proof of a call.
    let approval = p[APPROVAL_PARAM].as_str().unwrap();
    let sig = approval.rsplit('.').next().unwrap();
    let mut fake = json!({SESSION_PARAM: "web:t1"});
    let expiry = now_secs() + 60;
    fake[SESSION_MAC_PARAM] = json!(format!("g1.{}.{expiry}.{sig}", key.public_key()));
    assert_eq!(verified_session(&fake, "browser.act"), None);
}

#[test]
fn a_signature_for_another_purpose_is_no_approval() {
    // The same key, the same text, another purpose: no approval. (That a gate login signature
    // cannot stand in is the test in hq-gate, where the login bytes can be built.)
    let key = hub_key(true);
    let mut p = with_session(json!({}), "web:t1", "browser.grant", &key);
    let now = now_secs();
    let message = remote_approval_message(
        "browser.grant",
        &p,
        "web:t1",
        now,
        now + 60,
        "n1",
        &key.public_key(),
    );
    let unlabelled = hq_gate::ClientKey::sign_for(&key, "", message.as_bytes());
    p[APPROVAL_PARAM] = json!(format!(
        "g1.{}.{now}.{}.n1.{unlabelled}",
        key.public_key(),
        now + 60
    ));
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
}

#[test]
fn garbage_tokens_never_panic_or_pass() {
    let key = hub_key(true);
    let base = with_session(json!({}), "web:t1", "browser.grant", &key);
    for token in [
        "g1",
        "g1.",
        "g1..",
        "g1.a.b.c.d.e",
        "g1.x.1.2.n.sig",
        &format!("g1.{}.1.2.n", key.public_key()),
        &format!("g1.{}.x.y.n.s", key.public_key()),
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
    let mut p = with_session(json!({}), "web:t1", "browser.grant", &listed);
    p[APPROVAL_PARAM] = json!(issue_remote("browser.grant", &p, "web:t1", &unlisted));
    assert!(verified_session(&p, "browser.grant").is_some());
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
}

#[test]
fn two_keys_can_use_the_same_nonce_name_without_blocking_each_other() {
    let (a, b) = (hub_key(true), hub_key(true));
    let pa = approved("browser.act", json!({"n": 1}), "web:t1", &a);
    let pb = approved("browser.act", json!({"n": 2}), "web:t1", &b);
    assert_eq!(consume("browser.act", &pa), Ok(()));
    assert_eq!(consume("browser.act", &pb), Ok(()));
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
