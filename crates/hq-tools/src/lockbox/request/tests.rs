use super::*;
use crate::lockbox::test_logins;
use crate::secret_intake::SecretRequestStore;

const SITE: &str = "https://app.example.com";

struct Rig {
    tool: LockboxRequestTool,
    db: Arc<Database>,
    store: Arc<SecretRequestStore>,
}

fn rig() -> Rig {
    test_logins::install();
    let db = Arc::new(Database::open_memory().unwrap());
    let store = Arc::new(SecretRequestStore::default());
    let intake = SecretIntake {
        store: store.clone(),
        on_created: None,
    };
    Rig {
        tool: LockboxRequestTool::new(db.clone(), Some(intake)),
        db,
        store,
    }
}

/// A made-up value, built at run time so no scanner takes it for a key.
fn canary() -> String {
    format!("{}-{}", "typed", uuid::Uuid::new_v4().simple())
}

/// A name no other test in this process uses.
fn unique(stem: &str) -> String {
    format!("{stem}_{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
}

fn from(agent: &str, mut call: Value) -> Value {
    call[actors::ACTOR_ARG] = json!(actors::agent_key(agent));
    call
}

fn login(name: &str, account: Option<&str>) -> Value {
    let mut item = json!({"name": name, "label": format!("Acme, {name}")});
    if let Some(a) = account {
        item["account"] = json!(a);
    }
    item
}

fn call(agent: &str, items: Vec<Value>) -> Value {
    from(
        agent,
        json!({"items": items, "sites": [SITE], "reason": "To test the sign-in page"}),
    )
}

fn cards(db: &Database) -> Vec<(String, String)> {
    db.with_conn(|c| {
        let mut s = c.prepare("SELECT title, body FROM value_items ORDER BY rowid")?;
        let rows = s
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .unwrap()
}

async fn status(r: &Rig, args: Value) -> String {
    let reply = r.tool.execute(args).await.unwrap();
    reply["status"].as_str().unwrap().to_string()
}

/// What the owner's route does when they type: claim, store, finish. Returns the item names kept.
fn type_in(r: &Rig, value: &str) -> Vec<String> {
    let pending = r.store.list_pending();
    let id = pending[0].request_id.clone();
    let names: Vec<String> = pending[0].vars.iter().map(|v| v.name.clone()).collect();
    let view = r.store.begin_fulfill(&id, &names).unwrap();
    let target = view.lockbox.clone().unwrap();
    let values: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), value)).collect();
    let lockbox = hq_lockbox::installed().unwrap();
    target.store(&lockbox, &values).unwrap();
    r.store.complete_fulfill(&id, names, "HQ".into());
    target.items().into_iter().map(|i| i.name).collect()
}

#[tokio::test]
async fn a_call_with_a_value_or_any_unknown_field_is_refused() {
    let r = rig();
    let name = unique("acme");
    let mut with_value = call("bot", vec![login(&name, Some("alice"))]);
    with_value["value"] = json!("hunter2");
    let mut in_item = call("bot", vec![login(&name, Some("alice"))]);
    in_item["items"][0]["password"] = json!("hunter2");
    for bad in [with_value, in_item] {
        let err = r.tool.execute(bad).await.unwrap_err().to_string();
        assert!(err.contains("never takes a value"), "{err}");
        assert!(!err.contains("hunter2"));
    }
    assert!(cards(&r.db).is_empty());
    assert!(r.store.list_pending().is_empty());
}

#[tokio::test]
async fn only_whole_https_origins_are_taken() {
    let r = rig();
    let name = unique("acme");
    for site in [
        "http://app.example.com",
        "app.example.com",
        "https://app.example.com/login",
        "https://*.example.com",
        "ftp://app.example.com",
        "https://alice@app.example.com",
        "http://127.0.0.1:8080",
    ] {
        let mut args = call("bot", vec![login(&name, None)]);
        args["sites"] = json!([site]);
        assert!(r.tool.execute(args).await.is_err(), "{site}");
    }
    assert!(cards(&r.db).is_empty());
}

#[tokio::test]
async fn the_card_names_who_asks_the_site_every_item_and_says_to_dismiss_it() {
    let r = rig();
    let (one, two) = (unique("acme"), unique("acme"));
    let args = call(
        "mallory-bot",
        vec![login(&one, Some("alice")), login(&two, Some("bob"))],
    );
    assert_eq!(status(&r, args).await, "waiting");
    let (title, body) = cards(&r.db).remove(0);
    assert!(title.contains("mallory-bot"), "{title}");
    assert!(title.contains("app.example.com"), "{title}");
    for part in [
        &one,
        &two,
        "alice",
        "bob",
        "type it into a sign-in form",
        "dismiss it",
    ] {
        assert!(body.contains(part), "{part}: {body}");
    }
    assert!(body.contains("one password"), "{body}");
    let view = r.store.list_pending().remove(0);
    assert!(view.reason.contains("mallory-bot") && view.reason.contains("dismiss it"));
    assert!(view.env_file.contains("account alice") && view.env_file.contains("account bob"));
    // The owner types the password once: the accounts are already known.
    let asked: Vec<&str> = view.vars.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(asked, ["password"]);
}

#[tokio::test]
async fn one_item_without_an_account_asks_for_both_fields() {
    let r = rig();
    status(&r, call("bot", vec![login(&unique("acme"), None)])).await;
    let asked: Vec<String> = r.store.list_pending()[0]
        .vars
        .iter()
        .map(|v| v.name.clone())
        .collect();
    assert_eq!(asked, ["username", "password"]);
}

#[tokio::test]
async fn several_items_need_typed_and_an_account_on_each() {
    let r = rig();
    let (a, b) = (unique("acme"), unique("acme"));
    let no_account = call("bot", vec![login(&a, Some("alice")), login(&b, None)]);
    let mut bearer = call(
        "bot",
        vec![login(&a, Some("alice")), login(&b, Some("bob"))],
    );
    bearer["send_as"] = json!("bearer");
    let mut basic = call(
        "bot",
        vec![login(&a, Some("alice")), login(&b, Some("bob"))],
    );
    basic["send_as"] = json!("basic");
    let same = call(
        "bot",
        vec![login(&a, Some("alice")), login(&a, Some("bob"))],
    );
    let six: Vec<Value> = (0..6)
        .map(|_| login(&unique("acme"), Some("alice")))
        .collect();
    for bad in [
        no_account,
        bearer,
        basic,
        same,
        call("bot", six),
        call("bot", vec![]),
    ] {
        assert!(r.tool.execute(bad).await.is_err());
    }
    // A key takes no account name.
    let mut key = call("bot", vec![login(&a, Some("alice"))]);
    key["send_as"] = json!("bearer");
    assert!(r.tool.execute(key).await.is_err());
    assert!(cards(&r.db).is_empty());
}

#[tokio::test]
async fn an_item_that_is_there_is_refused_before_any_card_is_filed() {
    let r = rig();
    // `news` is in the test Lockbox. The second name is free: nothing is asked for it either.
    let args = call(
        "bot",
        vec![
            login(&unique("acme"), Some("alice")),
            login("news", Some("bob")),
        ],
    );
    let err = r.tool.execute(args).await.unwrap_err().to_string();
    assert!(err.contains("never replaces"), "{err}");
    assert!(cards(&r.db).is_empty());
    assert!(r.store.list_pending().is_empty());
}

#[tokio::test]
async fn storing_checks_again_and_leaves_none_of_several_half_done() {
    let r = rig();
    let (a, b) = (unique("acme"), unique("acme"));
    status(
        &r,
        call(
            "bot",
            vec![login(&a, Some("alice")), login(&b, Some("bob"))],
        ),
    )
    .await;
    let lockbox = hq_lockbox::installed().unwrap();
    let target = r.store.list_pending()[0].lockbox.clone().unwrap();
    // The second name turned up while the card waited.
    let secret = hq_lockbox::Secret::new()
        .with("password", "x".to_string())
        .unwrap();
    let new = hq_lockbox::NewItem {
        name: b.clone(),
        label: "Other".into(),
        kind: hq_lockbox::Kind::WebsiteLogin,
        origins: vec![SITE.into()],
        send_as: SendAs::Nowhere,
        on: true,
    };
    lockbox.put(&new, &secret, false).unwrap();
    let typed = canary();
    let err = target
        .store(&lockbox, &[("password", typed.as_str())])
        .unwrap_err();
    assert!(!err.to_string().contains(&typed));
    assert!(
        lockbox.meta(&a).is_err(),
        "the first was stored although the second failed"
    );
    assert_eq!(lockbox.meta(&b).unwrap().label, "Other");
}

#[tokio::test]
async fn the_same_call_finds_the_same_card() {
    let r = rig();
    let name = unique("acme");
    let args = call("bot", vec![login(&name, Some("alice"))]);
    assert_eq!(status(&r, args.clone()).await, "waiting");
    assert_eq!(status(&r, args.clone()).await, "waiting");
    // A different reason is still the same request.
    let mut reworded = args;
    reworded["reason"] = json!("Another way of saying it");
    assert_eq!(status(&r, reworded).await, "waiting");
    assert_eq!(r.store.list_pending().len(), 1);
    assert_eq!(cards(&r.db).len(), 1);
}

#[tokio::test]
async fn a_saved_login_is_reported_by_name_and_never_with_a_value() {
    let r = rig();
    let (a, b) = (unique("acme"), unique("acme"));
    let args = call(
        "bot",
        vec![login(&a, Some("alice")), login(&b, Some("bob"))],
    );
    status(&r, args.clone()).await;
    let typed = canary();
    type_in(&r, &typed);
    let reply = r.tool.execute(args).await.unwrap();
    assert_eq!(reply["status"], "saved");
    assert_eq!(reply["saved"], json!([a.clone(), b.clone()]));
    assert!(!reply.to_string().contains(&typed));
    let lockbox = hq_lockbox::installed().unwrap();
    for (name, account) in [(&a, "alice"), (&b, "bob")] {
        let meta = lockbox.meta(name).unwrap();
        assert_eq!(meta.origins, [SITE]);
        assert_eq!(meta.send_as, SendAs::Nowhere);
        let got = lockbox
            .open(name, &Who::Hq, hq_lockbox::Access::Read, "test")
            .unwrap();
        assert_eq!(got.secret.get(hq_lockbox::field::USERNAME), Some(account));
        assert_eq!(
            got.secret.get(hq_lockbox::field::PASSWORD),
            Some(typed.as_str())
        );
    }
    assert!(
        !cards(&r.db)
            .iter()
            .any(|(t, b)| t.contains(&typed) || b.contains(&typed))
    );
}

#[tokio::test]
async fn a_decline_is_remembered_and_files_no_second_card() {
    let r = rig();
    let args = call("bot", vec![login(&unique("acme"), None)]);
    status(&r, args.clone()).await;
    let id = r.store.list_pending()[0].request_id.clone();
    r.store.cancel(&id).unwrap();
    assert_eq!(status(&r, args).await, "declined");
    assert_eq!(cards(&r.db).len(), 1);
    assert!(r.store.list_pending().is_empty());
}

#[tokio::test]
async fn a_caller_has_three_cards_waiting_at_most() {
    let r = rig();
    for _ in 0..3 {
        status(&r, call("bot", vec![login(&unique("acme"), None)])).await;
    }
    let fourth = call("bot", vec![login(&unique("acme"), None)]);
    let err = r.tool.execute(fourth).await.unwrap_err().to_string();
    assert!(err.contains("already wait"), "{err}");
    // Somebody else is not held back by it.
    assert_eq!(
        status(&r, call("other", vec![login(&unique("acme"), None)])).await,
        "waiting"
    );
    assert_eq!(r.store.list_pending().len(), 4);
}

#[tokio::test]
async fn the_caller_is_what_the_gateway_proved_never_what_the_call_says() {
    let r = rig();
    let mut args = call("bot", vec![login(&unique("acme"), None)]);
    args.as_object_mut().unwrap().remove(actors::ACTOR_ARG);
    let err = r.tool.execute(args).await.unwrap_err().to_string();
    assert!(err.contains("could not tell who is asking"), "{err}");
    // The caller cannot name another one.
    let mut other = call("bot", vec![login(&unique("acme"), None)]);
    other["who"] = json!("the owner");
    assert!(r.tool.execute(other).await.is_err());
}

#[tokio::test]
async fn without_a_web_server_it_says_so_in_plain_words() {
    test_logins::install();
    let db = Arc::new(Database::open_memory().unwrap());
    let tool = LockboxRequestTool::new(db.clone(), None);
    let err = tool
        .execute(call("bot", vec![login(&unique("acme"), None)]))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("cannot ask the owner from here"), "{err}");
    assert!(cards(&db).is_empty());
}

#[tokio::test]
async fn an_error_never_holds_what_the_owner_typed() {
    let r = rig();
    let name = unique("acme");
    let args = call("bot", vec![login(&name, Some("alice"))]);
    status(&r, args).await;
    let typed = canary();
    // The name turns up before the owner types: the store refuses, and says nothing of the value.
    let lockbox = hq_lockbox::installed().unwrap();
    let secret = hq_lockbox::Secret::new()
        .with("password", "x".to_string())
        .unwrap();
    let new = hq_lockbox::NewItem {
        name: name.clone(),
        label: "Mine".into(),
        kind: hq_lockbox::Kind::WebsiteLogin,
        origins: vec![SITE.into()],
        send_as: SendAs::Nowhere,
        on: true,
    };
    lockbox.put(&new, &secret, false).unwrap();
    let target = r.store.list_pending()[0].lockbox.clone().unwrap();
    let err = target
        .store(&lockbox, &[("password", typed.as_str())])
        .unwrap_err();
    assert!(!format!("{err} {err:?}").contains(&typed));
    let again = r
        .tool
        .execute(call("bot", vec![login(&name, Some("alice"))]))
        .await;
    assert!(!format!("{again:?}").contains(&typed));
}

#[test]
fn an_older_app_still_reads_the_target_and_a_new_one_reads_an_old_target() {
    let old = r#"{"name":"k","label":"K","sites":["https://a.example.com"],"send_as":"bearer"}"#;
    let target: LockboxTarget = serde_json::from_str(old).unwrap();
    assert!(target.account.is_none() && target.more.is_empty());
    // What an old reader sees: the same fields it always had, plus ones it ignores.
    let new = LockboxTarget {
        account: Some("alice".into()),
        more: vec![LockboxExtra {
            name: "j".into(),
            label: "J".into(),
            account: Some("bob".into()),
        }],
        send_as: SendAs::Nowhere,
        ..target
    };
    let text = serde_json::to_value(&new).unwrap();
    assert_eq!(text["name"], "k");
    assert_eq!(
        text["send_as"],
        serde_json::to_value(SendAs::Nowhere).unwrap()
    );
}

#[tokio::test]
async fn a_label_cannot_make_one_request_look_like_another() {
    let r = rig();
    let item = |name: &str, label: &str, account: &str| json!({"name": name, "label": label, "account": account});
    let two = vec![item("a", "b", "c"), item("d", "e", "f")];
    let one = vec![item("a", "b:c,d:e", "f")];
    status(&r, call("bot", two)).await;
    status(&r, call("bot", one)).await;
    assert_eq!(r.store.list_pending().len(), 2);
}
