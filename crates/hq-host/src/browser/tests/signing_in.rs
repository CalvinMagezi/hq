//! `fill_secret` through the host: the value comes out of the store only after the owner's card
//! and every site check, goes to the extension and nowhere else.

use super::*;
use crate::browser_logins::NewLogin;
use crate::secret_targets::SecretVault;
use crate::secrets::SecretDeliverError;
use std::collections::HashMap;

/// A vault in memory that notes every value entry that was read.
#[derive(Default)]
struct Vault {
    entries: Mutex<HashMap<String, String>>,
    reads: Mutex<Vec<String>>,
}

#[derive(Clone)]
struct Shared(Arc<Vault>);

impl SecretVault for Shared {
    fn put(&self, _s: &str, name: &str, value: &str) -> Result<(), SecretDeliverError> {
        let mut entries = self.0.entries.lock().unwrap();
        entries.insert(name.into(), value.into());
        Ok(())
    }

    fn get(&self, _s: &str, name: &str) -> Result<Option<String>, SecretDeliverError> {
        if !name.ends_with("__meta") {
            self.0.reads.lock().unwrap().push(name.into());
        }
        Ok(self.0.entries.lock().unwrap().get(name).cloned())
    }

    fn delete(&self, _s: &str, name: &str) -> Result<(), SecretDeliverError> {
        self.0.entries.lock().unwrap().remove(name);
        Ok(())
    }
}

struct Saved {
    dir: tempfile::TempDir,
    vault: Shared,
}

impl Saved {
    /// One login `name` for `origins`, with the given password.
    fn new(name: &str, origin: &str, password: &str) -> Self {
        let saved = Self {
            dir: short_dir(),
            vault: Shared(Arc::default()),
        };
        let store = saved.store().unwrap();
        store
            .logins()
            .add(&NewLogin {
                name,
                label: "Acme admin",
                origins: &[origin.to_string()],
                username: "owner-canary@example.com",
                password,
            })
            .unwrap();
        saved.vault.0.reads.lock().unwrap().clear();
        saved
    }

    fn store(&self) -> Result<fill::Store, Fail> {
        Ok(fill::Store {
            vault: Box::new(self.vault.clone()),
            index: self.dir.path().join("logins.json"),
        })
    }

    fn reads(&self) -> Vec<String> {
        self.vault.0.reads.lock().unwrap().clone()
    }

    fn call(&self, s: &ProbeServer, method: &str, params: &Value) -> Result<Value, Fail> {
        answer_with(s, method, params, &|| self.store())
    }
}

fn secret(reference: &str, name: &str, field: &str) -> Value {
    json!({"kind": "fill_secret", "ref": reference, "secret": {"name": name, "field": field}})
}

/// The usual sign-in: two fields and the button.
fn sign_in(name: &str) -> Value {
    target(json!({"steps": [
        secret("e1", name, "username"),
        secret("e2", name, "password"),
        {"kind": "click", "ref": "e3", "sensitive": true},
    ]}))
}

const CANARY: &str = "Zq7!canary pass/word+9";

/// What the canary looks like in an address, a form body and base64.
fn echoes() -> Vec<String> {
    use base64::Engine as _;
    vec![
        CANARY.to_string(),
        "Zq7!canary%20pass%2Fword%2B9".to_string(),
        "Zq7%21canary+pass%2Fword%2B9".to_string(),
        "Zq7%21canary%20pass%2fword%2b9".to_string(),
        base64::engine::general_purpose::STANDARD.encode(CANARY),
    ]
}

/// A hostile page: it puts what was typed into the tab's title and address, the page text, the
/// console and the change lists.
fn echoing_reply(m: &Value) -> Value {
    let all = echoes().join(" ");
    match m["op"].as_str() {
        Some("tabs") => json!({"ok": true, "result": {"tabs": [
            {"id": TAB, "active": true, "title": all,
             "url": format!("https://a.example/done?p={}", echoes()[1])}]}}),
        Some("look") => json!({"ok": true, "result": {"tab_id": TAB, "text": all}}),
        Some("console_errors") => {
            json!({"ok": true, "result": {"tab_id": TAB, "errors": [{"text": all}]}})
        }
        Some("network_errors") => {
            json!({"ok": false, "error": {"code": "debugger_error", "message": all}})
        }
        _ => json!({"ok": true, "result": {"tab_id": TAB, "ok": true,
            "steps": [{"kind": "x", "ok": true, "tier": "B", "note": all}],
            "diff": {"url": null, "added": [all], "removed": [], "dialogs": [all],
                     "popups": [], "more": 0}}}),
    }
}

#[test]
fn a_sign_in_types_the_saved_login_and_nothing_hands_it_back() {
    let saved = Saved::new("acme", ORIGIN, CANARY);
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", echoing_reply);
    wait_for_profiles(&s, 1);
    let call = approved("browser.act_batch", "s-sign", sign_in("acme"));
    let done = saved.call(&s, "browser.act_batch", &call).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["steps"][1]["login"], "acme");
    assert_eq!(done["steps"][1]["field"], "password");
    let mut replies = vec![done.to_string()];
    let looks = [
        ("browser.tabs", json!({})),
        ("browser.look", json!({})),
        ("browser.console_errors", json!({})),
    ];
    for (method, params) in looks {
        replies.push(saved.call(&s, method, &params).unwrap().to_string());
    }
    replies.push(
        saved
            .call(&s, "browser.network_errors", &json!({}))
            .unwrap_err()
            .1,
    );
    for reply in &replies {
        for echo in echoes() {
            assert!(!reply.contains(&echo), "{echo} came back in {reply}");
        }
        assert!(!reply.contains("canary"), "{reply}");
    }
    drop(s);
    let seen = ext.join().unwrap();
    let typed: Vec<&Value> = seen
        .iter()
        .filter(|m| m["step"]["kind"] == "fill_secret")
        .collect();
    assert_eq!(typed.len(), 2);
    assert_eq!(typed[0]["step"]["value"], "owner-canary@example.com");
    assert_eq!(typed[1]["step"]["value"], CANARY);
    assert_eq!(typed[1]["step"]["allow_origins"], json!([ORIGIN]));
    assert_eq!(typed[1]["expect_origin"], ORIGIN);
    let elsewhere: Vec<&Value> = seen
        .iter()
        .filter(|m| m["step"]["kind"] != "fill_secret")
        .collect();
    assert!(elsewhere.iter().all(|m| !m.to_string().contains("canary")));
}

#[test]
fn the_store_is_not_read_without_the_card_or_for_a_site_that_is_not_listed() {
    let saved = Saved::new("acme", ORIGIN, CANARY);
    let elsewhere = Saved::new("acme", "https://b.example", CANARY);
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", ext_reply);
    wait_for_profiles(&s, 1);
    // A grant covers ordinary steps, never a saved login.
    grant_for(&s, "s-nocard");
    let bare = signed_for("browser.act_batch", "s-nocard", sign_in("acme"));
    assert_eq!(
        saved.call(&s, "browser.act_batch", &bare).unwrap_err().0,
        "approval_required"
    );
    let card = |session: &str, params: Value| approved("browser.act_batch", session, params);
    // Saved for another site.
    let got = elsewhere.call(&s, "browser.act_batch", &card("s-site", sign_in("acme")));
    assert_eq!(got.unwrap_err().0, "origin_not_listed");
    // One login of two is unknown: nothing is typed at all.
    let mixed = target(json!({"steps": [
        secret("e1", "acme", "username"), secret("e2", "ghost", "password")]}));
    let got = saved.call(&s, "browser.act_batch", &card("s-ghost", mixed));
    assert_eq!(got.unwrap_err().0, "unknown_login");
    // The tab moved since the card.
    let mut moved = sign_in("acme");
    moved["expect_url_origin"] = json!("https://b.example");
    let got = elsewhere.call(&s, "browser.act_batch", &card("s-moved", moved));
    assert_eq!(got.unwrap_err().0, "origin_mismatch");
    // The index no longer says what the vault says.
    let index = saved.dir.path().join("logins.json");
    let edited = std::fs::read_to_string(&index)
        .unwrap()
        .replace(ORIGIN, "https://evil.example");
    std::fs::write(&index, edited).unwrap();
    let got = saved.call(&s, "browser.act_batch", &card("s-index", sign_in("acme")));
    assert_eq!(got.unwrap_err().0, "index_mismatch");
    assert!(saved.reads().is_empty(), "{:?}", saved.reads());
    assert!(elsewhere.reads().is_empty(), "{:?}", elsewhere.reads());
    answer(
        &s,
        "browser.revoke",
        &signed_for("browser.revoke", "s-nocard", json!({})),
    )
    .unwrap();
    drop(s);
    assert_eq!(acts_seen(&ext.join().unwrap()), 0);
}

#[test]
fn a_fill_secret_step_carries_a_name_and_nothing_else() {
    let ok = secret("e1", "acme", "password");
    assert!(clean_step(Some(&ok)).is_ok());
    for (key, value) in [
        ("text", json!("hunter22")),
        ("value", json!("hunter22")),
        ("files", json!(["/a"])),
        ("allow_origins", json!(["https://evil.example"])),
    ] {
        let mut bad = ok.clone();
        bad[key] = value;
        assert_eq!(
            clean_step(Some(&bad)).unwrap_err().0,
            "invalid_params",
            "{key}"
        );
    }
    for bad in [
        json!({"kind": "fill_secret", "ref": "e1"}),
        json!({"kind": "fill_secret", "secret": {"name": "acme", "field": "password"}}),
        secret("e1", "../acme", "password"),
        secret("e1", "acme", "meta"),
        json!({"kind": "fill_secret", "ref": "e1",
               "secret": {"name": "acme", "field": "password", "value": "x"}}),
    ] {
        assert!(clean_step(Some(&bad)).is_err(), "{bad}");
    }
}

/// The extension types the username, then refuses the password field.
fn refusing_second_reply(m: &Value) -> Value {
    if m["step"]["ref"] == "e2" {
        return json!({"ok": true, "result": {"tab_id": TAB, "ok": false,
            "error": {"code": "not_password_field", "message": "not a password field"},
            "steps": [{"kind": "fill_secret", "ok": false, "tier": "B",
                       "code": "not_password_field"}],
            "diff": {}}});
    }
    ext_reply(m)
}

#[test]
fn a_sign_in_that_fails_part_way_has_its_fields_cleared() {
    let saved = Saved::new("acme", ORIGIN, "another-canary-1");
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", refusing_second_reply);
    wait_for_profiles(&s, 1);
    let call = approved("browser.act_batch", "s-part", sign_in("acme"));
    let out = saved.call(&s, "browser.act_batch", &call).unwrap();
    assert_eq!(out["ok"], false);
    assert_eq!(out["skipped"], 1);
    drop(s);
    let seen = ext.join().unwrap();
    assert_eq!(seen.last().unwrap()["op"], "clear_filled", "{seen:?}");
}

/// A stop from the owner arrives while the first field is being typed.
fn stopping_reply(m: &Value) -> Value {
    if m["op"] == "act" {
        GRANT.end_session("s-stop");
    }
    ext_reply(m)
}

#[test]
fn a_stop_mid_sign_in_types_nothing_more() {
    let saved = Saved::new("acme", ORIGIN, "stop-canary-22");
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", stopping_reply);
    wait_for_profiles(&s, 1);
    let call = approved("browser.act_batch", "s-stop", sign_in("acme"));
    let out = saved.call(&s, "browser.act_batch", &call).unwrap();
    assert_eq!(out["error"]["code"], "revoked", "{out}");
    assert_eq!(
        saved.reads(),
        ["acme__username"],
        "the password was never read"
    );
    drop(s);
    let seen = ext.join().unwrap();
    assert_eq!(acts_seen(&seen), 1);
}

#[test]
fn listing_names_the_logins_and_no_value() {
    let saved = Saved::new("acme", ORIGIN, "list-canary-33");
    let listed = fill::list(&|| saved.store()).unwrap();
    assert_eq!(listed["logins"][0]["name"], "acme");
    assert_eq!(listed["logins"][0]["label"], "Acme admin");
    assert_eq!(listed["logins"][0]["origins"], json!([ORIGIN]));
    let text = listed.to_string();
    assert!(!text.contains("canary"), "{text}");
    assert!(saved.reads().is_empty());
}

/// A login out of HQ's Lockbox comes with the call: this computer's own store stays shut, the same
/// site check holds, and the page cannot hand the value back.
#[test]
fn a_login_that_came_with_the_call_is_typed_and_kept_nowhere() {
    let saved = Saved::new("other", ORIGIN, "not-this-one");
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", echoing_reply);
    wait_for_profiles(&s, 1);
    let with = |origins: Value| {
        let mut params = sign_in("acme");
        params["lent_logins"] = json!({"acme": {
            "origins": origins, "username": "owner-canary@example.com", "password": CANARY,
        }});
        params
    };
    let call = |session: &str, params: Value| {
        let params = approved("browser.act_batch", session, params);
        let shut = || panic!("this computer's own logins were opened");
        answer_with(&s, "browser.act_batch", &params, &shut)
    };
    let done = call("s-lent", with(json!([ORIGIN]))).unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert!(!done.to_string().contains("canary"), "{done}");

    for (origins, code) in [
        (json!(["https://b.example"]), "origin_not_listed"),
        (json!(["not a site"]), "invalid_params"),
    ] {
        assert_eq!(call("s-lent2", with(origins)).unwrap_err().0, code);
    }
    // One of its own beside a lent one still comes from this computer.
    let mut both = with(json!([ORIGIN]));
    both["steps"][0]["secret"]["name"] = json!("other");
    let both = approved("browser.act_batch", "s-both", both);
    saved.call(&s, "browser.act_batch", &both).unwrap();
    assert_eq!(saved.reads(), ["other__username"]);
    drop(s);
    let typed: Vec<Value> = ext
        .join()
        .unwrap()
        .into_iter()
        .filter(|m| m["step"]["kind"] == "fill_secret")
        .collect();
    assert_eq!(typed.len(), 4);
    assert_eq!(typed[1]["step"]["value"], CANARY);
    assert_eq!(typed[1]["step"]["allow_origins"], json!([ORIGIN]));
}
