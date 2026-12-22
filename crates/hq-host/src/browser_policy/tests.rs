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
    assert!(g.admit("s1", "p1").is_none());
    g.start("s1", "p1", g.revokes("s1"), GRANT_TTL);
    let ticket = g.admit("s1", "p1").unwrap();
    assert!(g.still(&ticket));
    g.end_session("s1");
    assert!(!g.still(&ticket));
    assert!(g.admit("s1", "p1").is_none());
    g.start("s1", "p1", g.revokes("s1"), GRANT_TTL);
    let late = g.admit("s1", "p1").unwrap();
    g.held()
        .get_mut(&("s1".to_string(), "p1".to_string()))
        .unwrap()
        .0 = Instant::now() - Duration::from_secs(1);
    assert!(!g.still(&late));
    assert!(g.admit("s1", "p1").is_none());
}

#[test]
fn a_grant_belongs_to_its_session_and_profile() {
    let g = Grant::new();
    g.start("s1", "p1", g.revokes("s1"), GRANT_TTL);
    assert!(g.admit("s2", "p1").is_none(), "another session");
    assert!(g.admit("s1", "p2").is_none(), "another profile");
    let ticket = g.admit("s1", "p1").unwrap();
    g.end_session("s1");
    g.start("s1", "p1", g.revokes("s1"), GRANT_TTL);
    assert!(
        !g.still(&ticket),
        "a grant made after a revoke is not the old one"
    );
    g.end_all();
    assert!(g.admit("s1", "p1").is_none());
}

#[test]
fn a_grant_in_flight_does_not_start_after_a_revoke_of_its_session_or_of_everything() {
    let g = Grant::new();
    // The call read the counts, then asked the owner; its own session was revoked meanwhile.
    let seen = g.revokes("s1");
    g.end_session("s1");
    assert!(!g.start("s1", "p1", seen, GRANT_TTL));
    assert!(g.admit("s1", "p1").is_none());
    // The same through the stop-all.
    let seen = g.revokes("s1");
    g.end_all();
    assert!(!g.start("s1", "p1", seen, GRANT_TTL));
    // Another session's revoke does not get in the way, and a fresh read starts normally.
    let seen = g.revokes("s1");
    g.end_session("someone-else");
    assert!(g.start("s1", "p1", seen, GRANT_TTL));
    assert!(g.admit("s1", "p1").is_some());
}

#[test]
fn origins_compare_by_scheme_host_and_port() {
    assert_eq!(
        origin_of("HTTPS://Example.com/a?b=1#c").as_deref(),
        Some("https://example.com")
    );
    assert_ne!(
        origin_of("https://example.com"),
        origin_of("http://example.com")
    );
    assert_ne!(
        origin_of("https://example.com"),
        origin_of("https://example.com:8443")
    );
    assert_ne!(
        origin_of("https://a.example.com"),
        origin_of("https://example.com")
    );
    assert!(origin_of("javascript:alert(1)").is_none());
    assert!(origin_of("file:///etc/hosts").is_none());
    assert!(carries_data("https://a.example/p?q=1"));
    assert!(carries_data("https://a.example/p#frag"));
    assert!(!carries_data("https://a.example/p"));
}

#[test]
fn scrolling_alone_needs_no_grant_and_anything_beside_it_does() {
    let scroll = json!({"kind": "scroll"});
    assert_eq!(classify("act", &json!({ "step": scroll })), Tier::Free);
    let two = json!({"steps": [scroll, scroll]});
    assert_eq!(classify("act_batch", &two), Tier::Free);
    let mixed = json!({"steps": [scroll, click()]});
    assert_eq!(classify("act_batch", &mixed), Tier::Granted);
    assert_eq!(classify("act_batch", &json!({"steps": []})), Tier::Granted);
}

#[test]
fn a_grant_lasts_what_was_asked_and_never_past_eight_hours() {
    assert_eq!(grant_minutes(&json!({})), 30);
    assert_eq!(grant_minutes(&json!({"minutes": 240})), 240);
    assert_eq!(grant_minutes(&json!({"minutes": 0})), 1);
    assert_eq!(grant_minutes(&json!({"minutes": 100_000})), 480);
}
