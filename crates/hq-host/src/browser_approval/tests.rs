use super::*;
use serde_json::json;

fn with_session(mut params: Value, id: &str, method: &str) -> Value {
    params[SESSION_PARAM] = json!(id);
    params[SESSION_MAC_PARAM] = json!(session_proof(id, method).unwrap());
    params
}

fn approved(method: &str, params: Value, id: &str) -> Value {
    let mut p = with_session(params, id, method);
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
    let mut p = with_session(json!({}), "s1", "browser.grant");
    p[APPROVAL_PARAM] = json!(issue_until("browser.grant", &p, "s1", now_secs() - 1).unwrap());
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Expired));
}

#[test]
fn an_approval_from_before_a_restart_is_refused_even_if_unspent_or_spent() {
    // The spent list lives in memory, so an approval spent before a restart would pass again
    // after it. The host refuses every approval issued before it started instead.
    let p = approved("browser.act", json!({"step": {"kind": "click"}}), "s1");
    let later = now_secs() + 10;
    assert_eq!(
        consume_after("browser.act", &p, later),
        Err(Refusal::BeforeRestart)
    );
    assert_eq!(
        consume("browser.act", &p),
        Ok(()),
        "a refusal spent nothing"
    );
    assert_eq!(
        consume_after("browser.act", &p, later),
        Err(Refusal::BeforeRestart),
        "spent before the restart, still no good after it"
    );
}

#[test]
fn an_approval_that_claims_a_longer_life_or_a_future_start_is_forged() {
    let mut p = with_session(json!({}), "s1", "browser.grant");
    let too_long = now_secs() + APPROVAL_TTL_SECS + 60;
    p[APPROVAL_PARAM] = json!(issue_until("browser.grant", &p, "s1", too_long).unwrap());
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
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
    let mut p = with_session(json!({}), "s1", "browser.grant");
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Missing));
    let digest = approval_key::args_digest(&p);
    let soon = now_secs() + 60;
    for guess in [
        digest.clone(),
        format!("{soon}.abc.{digest}"),
        format!("{}.{soon}.abc.{digest}", now_secs()),
        format!("{}.{soon}.abc.{}", now_secs(), "0".repeat(64)),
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
    assert!(verified_session(&unsigned, "browser.grant").is_none());
}

#[test]
fn a_session_proof_names_its_method_and_runs_out() {
    let p = with_session(json!({}), "s1", "browser.act");
    assert_eq!(
        verified_session(&p, "browser.act").as_deref(),
        Some("s1"),
        "good for the method it was made for"
    );
    assert_eq!(
        verified_session(&p, "browser.grant"),
        None,
        "not for another method"
    );
    let mut old = json!({ SESSION_PARAM: "s1" });
    old[SESSION_MAC_PARAM] =
        json!(session_proof_until("s1", "browser.act", now_secs() - 1).unwrap());
    assert_eq!(verified_session(&old, "browser.act"), None, "past its end");
    let mut far = json!({ SESSION_PARAM: "s1" });
    far[SESSION_MAC_PARAM] = json!(
        session_proof_until(
            "s1",
            "browser.act",
            now_secs() + SESSION_PROOF_TTL_SECS + 3600
        )
        .unwrap()
    );
    assert_eq!(
        verified_session(&far, "browser.act"),
        None,
        "a proof that lives for hours is not one this install makes"
    );
    let mut stripped = p.clone();
    let mac = stripped[SESSION_MAC_PARAM].as_str().unwrap().to_string();
    stripped[SESSION_MAC_PARAM] = json!(mac.split_once('.').unwrap().1);
    assert_eq!(verified_session(&stripped, "browser.act"), None);
}
