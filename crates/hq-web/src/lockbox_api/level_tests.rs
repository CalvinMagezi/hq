//! "Who may use it": the owner sets how far each caller goes with each tool.

use super::tests::{Rig, TURN, call, lockbox, rig};
use super::*;
use axum::http::StatusCode;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::value_items;

/// Connects an app under `label`, as finishing its approval does.
fn connected(r: &Rig, id: &str, label: &str, scope: &str) -> Value {
    r.db.with_conn(|c| {
        c.execute(
            "INSERT INTO mcp_oauth_grants
                 (id, client_id, client_name, label, grant_scope, scope, resource, created_at, expires_at)
             VALUES (?1, 'c', 'c', ?2, ?3, 's', 'r', unixepoch(), unixepoch() + 900)",
            [id, label, scope],
        )?;
        Ok(())
    })
    .unwrap();
    who(r, label)
}

fn who(r: &Rig, name: &str) -> Value {
    let all = levels::callers(&r.db).unwrap();
    json!(all.iter().find(|c| c.name == name).unwrap().who)
}

fn level(item: &str, who: &Value) -> Option<Access> {
    let who: Who = serde_json::from_value(who.clone()).unwrap();
    let (lockbox, _) = lockbox();
    lockbox.standing(&who, item).unwrap().map(|g| g.access)
}

fn key(name: &str, agents: Value) -> Value {
    json!({"name": name, "label": "Acme", "sites": ["https://api.example.com"],
           "values": {"key": "planted-fake-key-0123456789"}, "agents": agents})
}

async fn set(r: &Rig, body: Value) -> (StatusCode, String) {
    call(&r.app, "POST", "/api/lockbox/permissions", body).await
}

#[tokio::test]
async fn the_owner_says_who_may_use_a_key_as_it_goes_in_and_changes_it_later() {
    let _turn = TURN.lock().await;
    let r = rig();
    let chatgpt = connected(&r, "grant-lv-1", "ChatGPT", "notes");
    let reader = connected(&r, "grant-lv-2", "Reader", "read_only");
    let picked = json!([{"who": chatgpt, "access": "read"}, {"who": "helpers", "access": "off"}]);
    let (status, text) = call(&r.app, "POST", "/api/lockbox/items", key("lv-a", picked)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(level("lv-a", &chatgpt), Some(Access::Read));
    assert_eq!(level("lv-a", &json!("helpers")), Some(Access::Off));
    assert_eq!(level("lv-a", &reader), None);
    let shown: Value = serde_json::from_str(&text).unwrap();
    let names: Vec<_> = shown["callers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].clone())
        .collect();
    assert!(
        names.contains(&json!("ChatGPT")) && names.contains(&json!("Coding helpers")),
        "{names:?}"
    );

    let (status, text) = set(&r, json!({"who": chatgpt, "access": "act", "item": "lv-a"})).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(level("lv-a", &chatgpt), Some(Access::Act));

    // Further than its connection goes, somebody who is not connected, and a word there is not.
    for (body, says) in [
        (
            json!({"who": reader, "access": "change", "item": "lv-a"}),
            "no further",
        ),
        (
            json!({"who": {"agent": "gone"}, "access": "read", "item": "lv-a"}),
            "not connected",
        ),
        (
            json!({"who": "helpers", "access": "act", "item": "lv-a"}),
            "no further",
        ),
        (json!({"who": chatgpt, "access": "all", "item": "lv-a"}), ""),
    ] {
        let (status, text) = set(&r, body.clone()).await;
        assert!(
            status.is_client_error() && text.contains(says),
            "{body}: {status} {text}"
        );
    }
    assert_eq!(level("lv-a", &reader), None);

    // A pick that cannot be kept stops the key from going in at all.
    let wrong = json!([{"who": reader, "access": "act"}]);
    let (status, _) = call(&r.app, "POST", "/api/lockbox/items", key("lv-b", wrong)).await;
    assert!(status.is_client_error());
    assert!(lockbox().0.meta("lv-b").is_err());
}

#[tokio::test]
async fn one_tap_shuts_an_app_out_of_every_tool_and_no_login_is_given() {
    let _turn = TURN.lock().await;
    let r = rig();
    let gemini = connected(&r, "grant-lv-3", "Gemini", "agent");
    let picked = json!([{"who": gemini, "access": "read"}]);
    for name in ["lv-c", "lv-d"] {
        let (status, text) = call(
            &r.app,
            "POST",
            "/api/lockbox/items",
            key(name, picked.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{text}");
    }
    let login = "lv_login".to_string();
    let new = hq_lockbox::NewItem {
        name: login.clone(),
        label: "Shop".into(),
        kind: Kind::WebsiteLogin,
        origins: vec!["https://shop.example.com".into()],
        send_as: hq_lockbox::SendAs::Nowhere,
        on: true,
    };
    let secret = hq_lockbox::Secret::new()
        .with(hq_lockbox::field::PASSWORD, "planted-fake-pass".to_string())
        .unwrap();
    lockbox().0.put(&new, &secret, true).unwrap();

    let (status, text) = set(&r, json!({"who": gemini, "access": "off"})).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    for name in ["lv-c", "lv-d"] {
        assert_eq!(level(name, &gemini), Some(Access::Off), "{name}");
    }
    assert_eq!(level(&login, &gemini), None);
    let (status, text) = set(&r, json!({"who": gemini, "access": "read", "item": login})).await;
    assert!(
        status.is_client_error() && text.contains("never given"),
        "{text}"
    );
    assert_eq!(level(&login, &gemini), None);
}

/// What was picked on the sheet waits for the sign-in, and the newest sheet is the one that counts.
#[tokio::test]
async fn picks_wait_for_the_sign_in() {
    let _turn = TURN.lock().await;
    let r = rig();
    let app = connected(&r, "grant-lv-4", "Claude", "full");
    let pick = |access: &str| -> Vec<Chosen> {
        serde_json::from_value(json!([{"who": app, "access": access}])).unwrap()
    };
    let picks = &crate::lockbox_picks::PICKS;
    picks.wait("lv-e", &pick("act"));
    picks.wait("lv-e", &pick("read"));
    assert_eq!(
        level("lv-e", &app),
        None,
        "nothing before the tool answered"
    );
    let (status, _) = call(&r.app, "POST", "/api/lockbox/items", key("lv-e", json!([]))).await;
    assert_eq!(status, StatusCode::OK);
    let (lockbox, _) = lockbox();
    picks.give(&lockbox, "lv-e").unwrap();
    assert_eq!(level("lv-e", &app), Some(Access::Read));
    lockbox
        .allow(
            serde_json::from_value(app.clone()).unwrap(),
            "lv-e",
            Access::Off,
            None,
        )
        .unwrap();
    picks.give(&lockbox, "lv-e").unwrap();
    assert_eq!(level("lv-e", &app), Some(Access::Off), "given once");
}

/// A card a level answers, or rules out, does not stay in Needs you, and an app shut out of everything
/// is said to be, so a tool connected next starts Off for it.
#[tokio::test]
async fn setting_a_level_takes_back_the_cards_it_settles() {
    let _turn = TURN.lock().await;
    let r = rig();
    let app = connected(&r, "grant-lv-9", "Duet", "agent");
    let (status, text) = call(&r.app, "POST", "/api/lockbox/items", key("lv-z", json!([]))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let who: Who = serde_json::from_value(app.clone()).unwrap();
    let file = |key: String| {
        let card = ValueItem::new(
            "lockbox",
            ValueKind::ActionNeeded,
            "Asks".to_string(),
            "Body".to_string(),
        )
        .with_dedup_key(key);
        value_items::insert(&r.db, &card).unwrap();
    };
    let asks = format!("lockbox:{who}\u{1f}lv-z\u{1f}read\u{1f}1");
    let other = format!("lockbox:{who}\u{1f}lv-other\u{1f}read\u{1f}1");
    let act = "connector:grant-lv-9:lockbox_call:abc".to_string();
    for k in [&asks, &other, &act] {
        file(k.clone());
    }
    let waits = |key: &str| value_items::count_waiting_with_prefix(&r.db, key).unwrap() == 1;
    let shut_out = |text: &str| {
        let shown: Value = serde_json::from_str(text).unwrap();
        let callers = shown["callers"].as_array().unwrap();
        callers.iter().find(|c| c["name"] == "Duet").unwrap()["shut_out"] == true
    };

    // Looking answers what the card asked; the act card is still a fair question.
    let (status, text) = set(&r, json!({"who": app, "access": "read", "item": "lv-z"})).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(!waits(&asks) && waits(&other) && waits(&act));
    assert!(!shut_out(&text));

    // Stop takes it too.
    let (status, text) = set(&r, json!({"who": app, "access": "off"})).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(!waits(&act) && waits(&other));
    assert!(shut_out(&text));
}

/// "For an hour" says when it ends and what is left then, and only an app's own line is shown.
#[tokio::test]
async fn a_level_can_be_given_with_an_end() {
    let _turn = TURN.lock().await;
    let r = rig();
    let app = connected(&r, "grant-lv-10", "Quartet", "agent");
    let (status, text) = call(&r.app, "POST", "/api/lockbox/items", key("lv-t", json!([]))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let lines = |text: &str| {
        let shown: Value = serde_json::from_str(text).unwrap();
        let all = shown["permissions"].as_array().unwrap();
        let ours = all
            .iter()
            .filter(|p| p["item"] == "lv-t" && p["who"] == app);
        ours.cloned().collect::<Vec<_>>()
    };

    let off = json!({"who": app, "access": "off", "item": "lv-t", "for_secs": 3600});
    let long = json!({"who": app, "access": "read", "item": "lv-t", "for_secs": 3_000_000});
    for refused in [off, long] {
        let (status, text) = set(&r, refused).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    }
    set(&r, json!({"who": app, "access": "read", "item": "lv-t"})).await;
    let act = json!({"who": app, "access": "act", "item": "lv-t", "for_secs": 3600});
    let (status, text) = set(&r, act).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let now = lines(&text);
    assert_eq!(now.len(), 1, "{text}");
    assert_eq!(
        (now[0]["access"].as_str(), now[0]["then"].as_str()),
        (Some("act"), Some("read"))
    );
    assert!(now[0]["until"].as_i64().unwrap() > now[0]["at"].as_i64().unwrap() + 3_500);
}
