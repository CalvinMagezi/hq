//! A helper under a lend: its own tabs, on the lent sites, and nothing else.

use super::*;

const LENT: &str = "https://a.example";

/// An extension with one tab of the owner's (7) and, once asked to open, tab 9 on the lent site.
fn lending_reply(m: &Value) -> Value {
    match m["op"].as_str() {
        Some("tabs") => json!({"ok": true, "result": {"tabs": [
            {"id": TAB, "active": true, "url": "https://a.example/owner"},
            {"id": 9, "active": false, "url": "https://a.example/mine"}]}}),
        Some("open") => json!({"ok": true, "result": {"tab_id": 9}}),
        _ => ext_reply(m),
    }
}

fn helper(s: &ProbeServer, id: &str, params: Value) -> Result<Value, Fail> {
    let call = signed_for("browser.helper", id, params);
    answer(s, "browser.helper", &call)
}

/// `owner` differs between tests that revoke and tests that do not: lends are one per process.
fn lend_to(s: &ProbeServer, owner: &str, helper: &str) {
    let params = json!({"helper": helper, "origins": [LENT], "minutes": 60});
    let call = approved("browser.lend", owner, params);
    let out = answer(s, "browser.lend", &call).unwrap();
    assert_eq!(out["lent_for_secs"], 3600);
}

#[test]
fn a_lend_needs_the_owners_card() {
    let dir = short_dir();
    let s = server(dir.path());
    let _ext = fake_extension(s.socket_path(), "p1", lending_reply);
    wait_for_profiles(&s, 1);
    let params = json!({"helper": "hs-card", "origins": [LENT]});
    let call = signed_for("browser.lend", "s-owner", params);
    assert_eq!(
        answer(&s, "browser.lend", &call).unwrap_err().0,
        "approval_required"
    );
    assert_eq!(
        helper(&s, "hs-card", json!({"do": "tabs"})).unwrap_err().0,
        "not_lent"
    );
}

#[test]
fn a_helper_reaches_only_its_own_tabs_on_the_lent_sites() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", lending_reply);
    wait_for_profiles(&s, 1);
    lend_to(&s, "s-owner", "hs-own");
    assert_eq!(
        helper(&s, "hs-own", json!({"do": "look", "tab_id": TAB}))
            .unwrap_err()
            .0,
        "not_your_tab"
    );
    let elsewhere = json!({"do": "open", "url": "https://b.example/"});
    assert_eq!(helper(&s, "hs-own", elsewhere).unwrap_err().0, "not_lent");
    helper(
        &s,
        "hs-own",
        json!({"do": "open", "url": "https://a.example/x"}),
    )
    .unwrap();
    let tabs = helper(&s, "hs-own", json!({"do": "tabs"})).unwrap();
    assert_eq!(tabs["tabs"].as_array().unwrap().len(), 1, "{tabs}");
    assert_eq!(tabs["tabs"][0]["id"], 9);
    helper(&s, "hs-own", json!({"do": "look", "tab_id": 9})).unwrap();
    let click = json!({"do": "act", "tab_id": 9, "step": {"kind": "click", "ref": "e1"}});
    helper(&s, "hs-own", click).unwrap();
    for step in [
        json!({"kind": "click", "ref": "e1", "sensitive": true}),
        json!({"kind": "upload", "ref": "e1", "files": ["/tmp/a"]}),
    ] {
        let call = json!({"do": "act", "tab_id": 9, "step": step});
        assert_eq!(helper(&s, "hs-own", call).unwrap_err().0, "not_for_helpers");
    }
    let loose = json!({"do": "act", "tab_id": 9, "step": {"kind": "press", "key": "Enter"}});
    assert_eq!(helper(&s, "hs-own", loose).unwrap_err().0, "invalid_params");
    // Another helper has no lend at all.
    assert_eq!(
        helper(&s, "hs-other", json!({"do": "look", "tab_id": 9}))
            .unwrap_err()
            .0,
        "not_lent"
    );
    drop(s);
    let seen = ext.join().unwrap();
    let opened = seen.iter().find(|m| m["op"] == "open").unwrap();
    assert_eq!(opened["group"], "HQ hs-own");
    for m in seen.iter().filter(|m| m["op"] != "tabs") {
        assert_eq!(m["allowed_origins"], json!([LENT]), "{m}");
    }
}

fn strayed_reply(m: &Value) -> Value {
    match m["op"].as_str() {
        Some("tabs") => json!({"ok": true, "result": {"tabs": [
            {"id": 9, "url": "https://b.example/private", "title": "Private"}]}}),
        Some("open") => json!({"ok": true, "result": {"tab_id": 9}}),
        _ => ext_reply(m),
    }
}

#[test]
fn a_tab_that_left_the_lent_sites_says_nothing_of_where_it_is() {
    let dir = short_dir();
    let s = server(dir.path());
    let _ext = fake_extension(s.socket_path(), "p1", strayed_reply);
    wait_for_profiles(&s, 1);
    lend_to(&s, "s-owner", "hs-stray");
    helper(
        &s,
        "hs-stray",
        json!({"do": "open", "url": "https://a.example/x"}),
    )
    .unwrap();
    let tabs = helper(&s, "hs-stray", json!({"do": "tabs"})).unwrap();
    assert_eq!(tabs["tabs"][0]["url"], "");
    assert_eq!(tabs["tabs"][0]["title"], "");
    let click = json!({"do": "act", "tab_id": 9, "step": {"kind": "click", "ref": "e1"}});
    assert_eq!(helper(&s, "hs-stray", click).unwrap_err().0, "not_lent");
}

#[test]
fn the_owners_revoke_and_stop_end_a_lend() {
    let dir = short_dir();
    let s = server(dir.path());
    let _ext = fake_extension(s.socket_path(), "p1", lending_reply);
    wait_for_profiles(&s, 1);
    lend_to(&s, "s-ender", "hs-end");
    answer(
        &s,
        "browser.revoke",
        &signed_for("browser.revoke", "s-ender", json!({})),
    )
    .unwrap();
    assert_eq!(
        helper(&s, "hs-end", json!({"do": "tabs"})).unwrap_err().0,
        "not_lent"
    );
}
