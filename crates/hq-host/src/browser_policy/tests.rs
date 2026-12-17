use super::*;
use serde_json::json;

fn click() -> Value {
    json!({"kind": "click", "ref": "e3"})
}

#[test]
fn reads_and_tab_management_are_free() {
    for a in [
        "profiles",
        "tabs",
        "focus",
        "open",
        "close",
        "look",
        "changes",
        "screenshot",
        "console_errors",
        "network_errors",
        "revoke",
    ] {
        assert_eq!(classify(a, &json!({})), Tier::Free, "{a}");
    }
}

#[test]
fn ordinary_steps_need_the_session_grant() {
    assert_eq!(classify("act", &json!({"step": click()})), Tier::Granted);
    let batch = json!({"steps": [click(), {"kind": "fill", "ref": "e4", "text": "hi"}]});
    assert_eq!(classify("act_batch", &batch), Tier::Granted);
}

#[test]
fn grant_upload_and_sensitive_steps_ask_the_owner() {
    assert_eq!(classify("grant", &json!({})), Tier::OwnerAsk);
    let up = json!({"step": {"kind": "upload", "ref": "e1", "files": ["/tmp/a.txt"]}});
    assert_eq!(classify("act", &up), Tier::OwnerAsk);
    let pay = json!({"steps": [click(), {"kind": "click", "ref": "e9", "sensitive": true}]});
    assert_eq!(classify("act_batch", &pay), Tier::OwnerAsk);
}

#[test]
fn cookies_and_value_reads_are_blocked_whatever_else_is_asked() {
    let cases = [
        json!({"action": "eval", "expression": "1"}),
        json!({"step": {"kind": "fill", "ref": "e1", "text": "x; document.COOKIE"}}),
        json!({"steps": [{"kind": "get_value", "ref": "e2"}]}),
        json!({"step": {"kind": "click", "ref": "e1", "cookies": true}}),
        json!({"query": "Network.getAllCookies"}),
        json!({"action": "read_password"}),
    ];
    for args in cases {
        assert!(hard_block(&args).is_some(), "{args}");
        assert_eq!(classify("act", &args), Tier::Blocked, "{args}");
    }
    // A sensitive flag cannot buy back a hard block.
    let both = json!({"step": {"kind": "upload", "sensitive": true, "text": "document.cookie"}});
    assert_eq!(classify("act", &both), Tier::Blocked);
}

#[test]
fn a_plain_call_is_not_blocked() {
    assert!(hard_block(&json!({"action": "look", "query": "Save"})).is_none());
    assert!(hard_block(&json!({"step": click()})).is_none());
}

#[test]
fn a_grant_starts_ends_and_lapses() {
    let g = Grant::new();
    assert!(!g.live());
    g.start();
    assert!(g.live());
    g.end();
    assert!(!g.live());
    *g.0.lock().unwrap() = Some(Instant::now() - Duration::from_secs(1));
    assert!(!g.live());
}
