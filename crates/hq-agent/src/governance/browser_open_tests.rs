//! `browser` `open` after the chat read outside text: an address the model composed asks the owner.

use serde_json::{Value, json};

use super::taint::TaintTracker;
use super::tainted_calls::tainted_reason;

fn open(url: &str) -> Value {
    json!({"action": "open", "url": url})
}

fn tainted() -> TaintTracker {
    let t = TaintTracker::new();
    t.mark("web_fetch");
    t
}

#[test]
fn a_clean_chat_opens_freely() {
    let t = TaintTracker::new();
    assert_eq!(
        tainted_reason("browser", &open("https://a.example/?q=notes"), &t),
        None
    );
}

#[test]
fn a_composed_address_asks_after_outside_text() {
    let t = tainted();
    for url in [
        "https://elsewhere.example/",
        "https://elsewhere.example/?d=notes",
        "https://elsewhere.example/#notes",
    ] {
        assert!(tainted_reason("browser", &open(url), &t).is_some(), "{url}");
    }
}

#[test]
fn an_address_that_arrived_from_outside_or_a_named_site_opens_free() {
    let t = tainted();
    t.note_seen_text("see https://docs.example/guide?page=2 for more");
    assert_eq!(
        tainted_reason("browser", &open("https://docs.example/guide?page=2"), &t),
        None
    );
    assert!(
        tainted_reason(
            "browser",
            &open("https://docs.example/guide?page=2#notes"),
            &t
        )
        .is_some(),
        "a fragment the model added is data it chose"
    );
    assert!(tainted_reason("browser", &open("https://docs.example/guide?page=3"), &t).is_some());
    t.note_owner_words("open https://mine.example for me");
    assert_eq!(
        tainted_reason("browser", &open("https://mine.example/inbox"), &t),
        None
    );
    assert!(
        tainted_reason("browser", &open("https://mine.example/inbox?d=notes"), &t).is_some(),
        "a query on a named site still asks"
    );
}

#[test]
fn only_open_is_judged() {
    let t = tainted();
    for action in ["tabs", "look", "focus", "close"] {
        let args = json!({"action": action, "url": "https://elsewhere.example/?d=1"});
        assert_eq!(tainted_reason("browser", &args, &t), None, "{action}");
    }
}

#[test]
fn a_named_site_is_that_host_and_nothing_under_it() {
    let t = tainted();
    t.note_owner_words("open https://mine.example for me");
    for url in [
        "https://attacker.mine.example/inbox",
        "https://deep.sub.mine.example/",
        "https://user:pw@mine.example/inbox",
        "https://user@mine.example/inbox",
        "https://notmine.example/inbox",
        "https://mine.example.attacker.example/",
    ] {
        assert!(tainted_reason("browser", &open(url), &t).is_some(), "{url}");
    }
    // The host itself, with or without www, still opens a bare path.
    for url in [
        "https://mine.example/inbox",
        "https://www.mine.example/inbox",
    ] {
        assert_eq!(tainted_reason("browser", &open(url), &t), None, "{url}");
    }
    // Over the byte limit it asks, as before.
    let long = format!("https://mine.example/{}", "a".repeat(300));
    assert!(tainted_reason("browser", &open(&long), &t).is_some());
}

#[test]
fn the_injection_policy_asks_for_a_composed_open_so_bypass_cannot_skip_it() {
    use super::injection::injection_verdict;
    let t = tainted();
    let v = injection_verdict("browser", &open("https://elsewhere.example/?d=notes"), &t)
        .expect("a composed open after outside text is stopped");
    assert!(v.ask.is_some(), "the owner may allow it on a card");
    assert!(v.message.contains("owner's browser"), "{}", v.message);
    // A clean chat, a seen address and a non-open action pass.
    assert!(
        injection_verdict("browser", &open("https://a.example/"), &TaintTracker::new()).is_none()
    );
    t.note_seen_text("see https://docs.example/guide");
    assert!(injection_verdict("browser", &open("https://docs.example/guide"), &t).is_none());
    assert!(injection_verdict("browser", &json!({"action": "look"}), &t).is_none());
}
