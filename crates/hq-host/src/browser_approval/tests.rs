use super::*;
use serde_json::json;

fn with_session(mut params: Value, id: &str) -> Value {
    params[SESSION_PARAM] = json!(id);
    params[SESSION_MAC_PARAM] = json!(session_proof(id).unwrap());
    params
}

fn approved(method: &str, params: Value, id: &str) -> Value {
    let mut p = with_session(params, id);
    p[APPROVAL_PARAM] = json!(issue(method, &p, id).unwrap());
    p
}

#[test]
fn an_approval_is_spent_once() {
    let p = approved("browser.grant", json!({"profile": "p1"}), "s1");
    assert_eq!(consume("browser.grant", &p), Ok(()));
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Spent));
}

#[test]
fn an_expired_approval_is_refused() {
    let mut p = with_session(json!({}), "s1");
    p[APPROVAL_PARAM] = json!(issue_until("browser.grant", &p, "s1", now_secs() - 1).unwrap());
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Expired));
}

#[test]
fn another_method_or_other_params_or_another_session_refuse() {
    let p = approved("browser.act", json!({"step": {"kind": "click"}}), "s1");
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
    let mut other = p.clone();
    other["step"]["kind"] = json!("press");
    assert_eq!(consume("browser.act", &other), Err(Refusal::Forged));
    let mut moved = p.clone();
    moved.as_object_mut().unwrap().remove(SESSION_PARAM);
    assert_eq!(consume("browser.act", &moved), Err(Refusal::Forged));
    let mut swapped = p.clone();
    swapped[SESSION_PARAM] = json!("s2");
    assert_eq!(consume("browser.act", &swapped), Err(Refusal::Forged));
    assert_eq!(consume("browser.act", &p), Ok(()), "none of that spent it");
}

#[test]
fn a_caller_without_the_key_cannot_write_one() {
    let mut p = with_session(json!({}), "s1");
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Missing));
    let digest = approval_key::args_digest(&p);
    for guess in [
        digest.clone(),
        format!("{}.abc.{digest}", now_secs() + 60),
        format!("{}.abc.{}", now_secs() + 60, "0".repeat(64)),
    ] {
        p[APPROVAL_PARAM] = json!(guess);
        assert_eq!(
            consume("browser.grant", &p),
            Err(Refusal::Forged),
            "{guess}"
        );
    }
    let mut unsigned = json!({});
    unsigned[SESSION_PARAM] = json!("s1");
    unsigned[SESSION_MAC_PARAM] = json!("00");
    assert!(verified_session(&unsigned).is_none());
}
