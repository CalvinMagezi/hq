use super::*;
use std::sync::{Arc, Mutex};

fn start() -> Value {
    json!({ "action": "start" })
}

fn grant() -> Value {
    json!({
        "action": "grant_permission",
        "package": "online.agenthq.app",
        "permission": "android.permission.WRITE_SECURE_SETTINGS"
    })
}

fn install() -> Value {
    json!({ "action": "install", "package": "online.agenthq.home", "sha256": "ab".repeat(32) })
}

#[test]
fn only_a_session_an_install_and_an_uninstall_wait_for_the_owner() {
    for a in ["start", "install", "uninstall"] {
        assert!(changes_phone(&json!({ "action": a })), "{a}");
    }
    for a in [
        "status",
        "stop",
        "grant_permission",
        "app_op",
        "allow_listener",
        "allow_dnd",
        "set_role",
        "put_setting",
        "screenshot",
        "",
    ] {
        assert!(!changes_phone(&json!({ "action": a })), "{a}");
    }
}

#[test]
fn a_request_off_the_list_is_refused_before_any_card() {
    for bad in [
        json!({"action": "shell", "command": "id"}),
        json!({"action": "grant_permission", "package": "com.evil", "permission": "android.permission.POST_NOTIFICATIONS"}),
        json!({"action": "grant_permission", "package": "online.agenthq.app", "permission": "android.permission.READ_SMS"}),
        json!({"action": "put_setting", "name": "adb_enabled", "value": 1}),
        json!({"action": "put_setting", "name": "zen_mode"}),
        json!({"action": "put_setting", "name": "zen_mode", "value": "1"}),
        json!({"action": "put_setting", "name": "screen_brightness", "value": 999}),
        json!({"action": "set_role", "role": "sms", "package": "online.agenthq.app"}),
        json!({"action": "install", "package": "com.android.settings", "sha256": "ab".repeat(32)}),
        json!({"action": "install", "package": "online.agenthq.home", "sha256": "nope"}),
        json!({"action": "uninstall", "package": "com.google.android.gms"}),
        json!({"action": "allow_listener", "package": "online.agenthq.app", "service": "a; reboot"}),
        json!({"action": "start", "serial": "a b"}),
        json!({"action": "start", "host": "has space"}),
    ] {
        assert!(refusal(&bad).is_some(), "{bad}");
    }
    for good in [
        start(),
        grant(),
        install(),
        json!({"action": "status"}),
        json!({"action": "stop"}),
        json!({"action": "screenshot"}),
        json!({"action": "put_setting", "name": "zen_mode", "value": 1}),
        json!({"action": "set_role", "role": "home", "package": "online.agenthq.home"}),
        json!({"action": "app_op", "package": "online.agenthq.app", "operation": "GET_USAGE_STATS"}),
        json!({"action": "allow_listener", "package": "online.agenthq.app", "service": "example.hq.Listener"}),
        json!({"action": "allow_dnd", "package": "online.agenthq.app"}),
        json!({"action": "uninstall", "package": "online.agenthq.keys"}),
    ] {
        assert_eq!(refusal(&good), None, "{good}");
    }
}

#[test]
fn a_helper_a_team_or_a_connector_cannot_ask() {
    for key in [
        crate::harness_session::FROM_SESSION_ARG,
        crate::harness_session::CALLER_SESSION_ARG,
        crate::harness_session::CONNECTOR_ARG,
        "team",
    ] {
        for mut call in [start(), grant(), json!({"action": "status"})] {
            call[key] = json!("someone");
            assert!(
                refusal(&call).unwrap().contains("owner's own chat"),
                "{key}"
            );
        }
    }
}

#[test]
fn the_session_card_says_what_it_allows_and_what_it_never_does() {
    let card = describe(&start()).unwrap();
    for must in [
        "15 minutes",
        "only may",
        "online.agenthq.app",
        "WRITE_SECURE_SETTINGS",
        "never shown to HQ",
        "cannot run any other command",
        "without asking you again",
        "phone locks",
        "Stop everything",
    ] {
        assert!(card.contains(must), "{must}: {card}");
    }
    assert!(
        !card.contains("READ_SMS") && !card.contains("CAMERA"),
        "{card}"
    );
    let named =
        describe(&json!({"action": "start", "host": "macbook", "serial": "R58N1"})).unwrap();
    assert!(
        named.contains("macbook") && named.contains("R58N1"),
        "{named}"
    );
    assert!(describe(&grant()).is_none());
    assert!(describe(&json!({"action": "stop"})).is_none());
}

#[test]
fn the_install_card_shows_the_fingerprint_and_says_it_always_asks() {
    let card = describe(&install()).unwrap();
    assert!(card.contains(&"ab".repeat(32)), "{card}");
    assert!(card.contains("online.agenthq.home"), "{card}");
    assert!(card.contains("always asks"), "{card}");
    let gone = describe(&json!({"action": "uninstall", "package": "online.agenthq.keys"})).unwrap();
    assert!(
        gone.contains("online.agenthq.keys") && gone.contains("always asks"),
        "{gone}"
    );
}

#[test]
fn the_card_never_uses_a_dash_as_a_stock_phrase() {
    for card in [describe(&start()).unwrap(), describe(&install()).unwrap()] {
        assert!(!card.contains('\u{2014}'), "{card}");
    }
}

/// A host that records what it was asked.
struct Script {
    seen: Mutex<Vec<(String, Value)>>,
}

impl Script {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            seen: Mutex::new(Vec::new()),
        })
    }
    fn ask(&self, method: &str, params: Value) -> Result<Value> {
        self.seen.lock().unwrap().push((method.into(), params));
        Ok(json!({ "done": true }))
    }
    fn last(&self) -> (String, Value) {
        self.seen.lock().unwrap().last().cloned().unwrap()
    }
}

#[test]
fn each_action_sends_only_its_own_fields_to_its_own_method() {
    let s = Script::new();
    let ask = |m: &str, p: Value| s.ask(m, p);
    act(&ask, "status", &json!({"action": "status"})).unwrap();
    assert_eq!(s.last(), ("phone.status".into(), json!({})));
    act(&ask, "stop", &json!({"action": "stop"})).unwrap();
    assert_eq!(s.last().0, "phone.stop");
    act(
        &ask,
        "start",
        &json!({"action": "start", "serial": "R58N1"}),
    )
    .unwrap();
    assert_eq!(s.last(), ("phone.start".into(), json!({"serial": "R58N1"})));
    act(&ask, "start", &start()).unwrap();
    assert_eq!(s.last(), ("phone.start".into(), json!({})));
    act(&ask, "grant_permission", &grant()).unwrap();
    assert_eq!(
        s.last(),
        (
            "phone.run".into(),
            json!({"op": "grant_permission", "package": "online.agenthq.app", "permission": "android.permission.WRITE_SECURE_SETTINGS"})
        )
    );
    // A field the action does not take never goes across, whatever the model added.
    let mut sneaky = grant();
    sneaky["command"] = json!("rm -rf /");
    sneaky["extra"] = json!("x");
    act(&ask, "grant_permission", &sneaky).unwrap();
    assert!(s.last().1.get("command").is_none() && s.last().1.get("extra").is_none());
    act(
        &ask,
        "screenshot",
        &json!({"action": "screenshot", "path": "/sdcard"}),
    )
    .unwrap();
    assert_eq!(s.last().1, json!({"op": "screenshot"}));
    act(
        &ask,
        "put_setting",
        &json!({"action": "put_setting", "name": "zen_mode", "value": 2}),
    )
    .unwrap();
    assert_eq!(
        s.last().1,
        json!({"op": "put_setting", "name": "zen_mode", "value": 2})
    );
}

#[test]
fn every_request_this_side_accepts_the_host_accepts_too() {
    // The two sides share one list; this keeps the field mapping honest.
    for call in [
        grant(),
        install(),
        json!({"action": "screenshot"}),
        json!({"action": "app_op", "package": "online.agenthq.app", "operation": "WRITE_SETTINGS"}),
        json!({"action": "allow_listener", "package": "online.agenthq.keys", "service": "a.b.C"}),
        json!({"action": "allow_dnd", "package": "online.agenthq.home"}),
        json!({"action": "set_role", "role": "assistant", "package": "online.agenthq.app"}),
        json!({"action": "put_setting", "name": "screen_brightness", "value": 100}),
        json!({"action": "uninstall", "package": "online.agenthq.app"}),
    ] {
        let action = call["action"].as_str().unwrap();
        list::check(&op_params(action, &call)).unwrap_or_else(|e| panic!("{call}: {e}"));
    }
}

#[tokio::test]
async fn every_action_but_looking_and_stopping_does_nothing_without_the_owners_yes() {
    for call in [
        start(),
        install(),
        grant(),
        json!({"action": "screenshot"}),
        json!({"action": "put_setting", "name": "zen_mode", "value": 1}),
        json!({"action": "uninstall", "package": "online.agenthq.keys"}),
    ] {
        let err = PhoneAdbTool::new().execute(call).await.unwrap_err();
        assert!(err.to_string().contains("owner approves"), "{err}");
    }
}

#[test]
fn an_old_host_is_told_to_update_and_an_offline_one_loses_nothing() {
    use crate::agent_host::scripted::ScriptedHost;
    let host: Host = Arc::new(ScriptedHost::new("/nonexistent/host").named("macbook"));
    let old = AgentHostError::Api {
        code: "unknown_method".into(),
        message: "x".into(),
    };
    assert!(host_error(&host, &old).to_string().contains("host_update"));
    let off = AgentHostError::Unreachable {
        host: "macbook".into(),
        detail: "timed out".into(),
    };
    assert!(
        host_error(&host, &off)
            .to_string()
            .contains("Nothing was changed")
    );
    let said = AgentHostError::Api {
        code: "unauthorized".into(),
        message: "The phone is asking whether to allow USB debugging.".into(),
    };
    assert!(
        host_error(&host, &said)
            .to_string()
            .contains("USB debugging")
    );
}

#[test]
fn the_approval_layer_knows_the_card_and_its_title() {
    assert!(crate::approval_note::for_call(TOOL, &start()).is_some());
    assert!(crate::approval_note::for_call(TOOL, &grant()).is_none());
    assert_eq!(crate::approval_note::card_limit(TOOL), 3000);
    assert!(owner_attestation::attested_tools().contains(&TOOL));
}

#[test]
fn a_tainted_chat_asks_for_every_step_but_looking_and_stopping() {
    assert!(tainted_asks(&grant()));
    assert!(tainted_asks(&json!({"action": "screenshot"})));
    assert!(!tainted_asks(&json!({"action": "status"})));
    assert!(!tainted_asks(&json!({"action": "stop"})));
    assert!(!tainted_asks(&json!({})));
}

#[test]
fn the_start_card_says_the_secure_settings_grant_stays() {
    let card = describe(&start()).unwrap();
    assert!(
        card.contains("stays on HQ's app after the session"),
        "{card}"
    );
    assert!(card.chars().count() <= crate::approval_note::card_limit(TOOL));
}

/// The card for a phone session is only worth asking when a phone there can take it.
#[test]
fn no_card_when_no_phone_is_ready() {
    let none = json!({ "phones": [], "in_words": "No phone is connected." });
    assert!(
        no_phone(&none, "")
            .unwrap()
            .contains("No phone is connected.")
    );
    let locked_out = json!({ "phones": [{ "serial": "A1", "state": "unauthorized" }] });
    assert!(no_phone(&locked_out, "").is_some());
    let one = json!({ "phones": [{ "serial": "A1", "state": "ready" }] });
    assert_eq!(no_phone(&one, ""), None);
    assert_eq!(no_phone(&one, "A1"), None);
    assert!(no_phone(&one, "B2").is_some(), "another phone was named");
    // A host that lists phones in a shape this side does not know: the call itself will tell.
    assert_eq!(no_phone(&json!({}), ""), None);
}
