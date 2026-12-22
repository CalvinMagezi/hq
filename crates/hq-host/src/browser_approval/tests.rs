use super::*;
use serde_json::json;

const ACT: &str = "browser.act";

fn proven_call(method: &str, mut params: Value, id: &str, challenge: &str) -> Value {
    params[SESSION_PARAM] = json!(id);
    params[SESSION_MAC_PARAM] = json!(session_proof(method, &params, id, challenge).unwrap());
    params
}

fn approved(method: &str, params: Value, id: &str) -> Value {
    let challenge = challenge();
    let mut p = proven_call(method, params, id, &challenge);
    p[APPROVAL_PARAM] = json!(issue(method, &p, id, &challenge).unwrap());
    p
}

#[test]
fn an_approval_and_a_bare_proof_are_each_good_once() {
    let card = approved("browser.grant", json!({"profile": "p1"}), "s1");
    assert_eq!(consume("browser.grant", &card).unwrap(), "s1");
    assert_eq!(consume("browser.grant", &card), Err(Refusal::Stale));
    let step = proven_call(ACT, json!({"step": {"kind": "click"}}), "s1", &challenge());
    assert_eq!(spend_call(ACT, &step).unwrap(), "s1");
    assert_eq!(spend_call(ACT, &step), Err(Refusal::Stale));
}

#[test]
fn a_challenge_runs_out_and_forgetting_them_ends_what_was_signed() {
    let old = challenge_until(Instant::now());
    let p = proven_call(ACT, json!({}), "s1", &old);
    assert_eq!(spend_call(ACT, &p), Err(Refusal::Stale));
}

#[test]
fn a_challenge_this_host_never_issued_is_stale_even_with_a_good_signature() {
    // What a replay on another computer, or after a restart, looks like to the host.
    let elsewhere = "ab".repeat(32);
    let p = proven_call(ACT, json!({}), "s1", &elsewhere);
    assert_eq!(spend_call(ACT, &p), Err(Refusal::Stale));
    let mut card = p.clone();
    card[APPROVAL_PARAM] = json!(issue(ACT, &card, "s1", &elsewhere).unwrap());
    assert_eq!(consume(ACT, &card), Err(Refusal::Stale));
}

#[test]
fn another_method_or_other_params_or_another_session_refuse() {
    let p = approved(ACT, json!({"step": {"kind": "click"}}), "s1");
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
    let mut other = p.clone();
    other["step"]["kind"] = json!("press");
    assert_eq!(consume(ACT, &other), Err(Refusal::Forged));
    let mut moved = p.clone();
    moved.as_object_mut().unwrap().remove(SESSION_PARAM);
    assert_eq!(consume(ACT, &moved), Err(Refusal::Missing));
    let mut swapped = p.clone();
    swapped[SESSION_PARAM] = json!("s2");
    assert_eq!(consume(ACT, &swapped), Err(Refusal::Forged));
    assert_eq!(consume(ACT, &p), Ok("s1".into()), "none of that spent it");
}

#[test]
fn a_proof_for_a_step_cannot_carry_another_step() {
    let p = proven_call(ACT, json!({"step": {"kind": "hover"}}), "s1", &challenge());
    let mut other = p.clone();
    other["step"] = json!({"kind": "click"});
    assert_eq!(spend_call(ACT, &other), Err(Refusal::Forged));
    assert!(spend_call(ACT, &p).is_ok());
}

#[test]
fn an_approval_over_another_challenge_is_forged() {
    let params = json!({"profile": "p1"});
    let (first, second) = (challenge(), challenge());
    let mut p = proven_call("browser.grant", params, "s1", &first);
    p[APPROVAL_PARAM] = json!(issue("browser.grant", &p, "s1", &second).unwrap());
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Forged));
}

#[test]
fn a_caller_without_the_key_cannot_write_one() {
    let challenge = challenge();
    let mut p = proven_call("browser.grant", json!({}), "s1", &challenge);
    assert_eq!(consume("browser.grant", &p), Err(Refusal::Missing));
    let digest = approval_key::args_digest(&p);
    for guess in [
        digest.clone(),
        format!("{challenge}.{digest}"),
        format!("{challenge}.{}", "0".repeat(64)),
        p[SESSION_MAC_PARAM].as_str().unwrap().to_string(),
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
    assert!(verified_session("browser.grant", &unsigned).is_err());
}

#[test]
fn the_waiting_list_stays_bounded() {
    // A list of its own: flooding the shared one would drop other tests' challenges.
    let mut list = HashMap::new();
    let end = Instant::now() + Duration::from_secs(60);
    hold(&mut list, "ran out".into(), Instant::now());
    for n in 0..OUTSTANDING_CAP + 20 {
        hold(
            &mut list,
            n.to_string(),
            end + Duration::from_secs(n as u64),
        );
    }
    assert_eq!(list.len(), OUTSTANDING_CAP);
    assert!(!list.contains_key("ran out") && !list.contains_key("0"));
}
