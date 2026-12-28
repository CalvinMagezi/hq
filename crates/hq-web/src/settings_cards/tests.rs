use super::*;
use hq_core::config::{BackendEntry, BackendKind, BackendsConfig, HqConfig, WireApi};
use hq_core::settings_cards::{Applied, Card, Change, Control, Row};
use hq_tools::model_control::PickerList;
use serde_json::{Value, json};

fn entry(name: &str, model: &str, enabled: bool) -> BackendEntry {
    BackendEntry {
        name: name.into(),
        kind: BackendKind::OpenaiCompatible,
        endpoint: Some("https://api.example.com/v1".into()),
        credential_env: None,
        model: Some(model.into()),
        effort: None,
        wire: WireApi::ChatCompletions,
        enabled,
        unix_socket: None,
        prompted_tools: false,
    }
}

fn config(primary: &str, backends: Vec<BackendEntry>) -> HqConfig {
    HqConfig {
        backends: BackendsConfig {
            primary: primary.into(),
            backends,
            ..BackendsConfig::default()
        },
        ..HqConfig::default()
    }
}

fn list(copilot: Vec<Value>, note: Option<&str>) -> PickerList {
    PickerList {
        active_model: "alpha-model".into(),
        active_backend: "alpha".into(),
        fetched_at: None,
        stale: false,
        note: note.map(str::to_string),
        copilot,
        chatgpt: Vec::new(),
        chain: Vec::new(),
        background: serde_json::json!({"backend": "", "model": null, "scope": {}}),
    }
}

fn options(row: &Row) -> Vec<String> {
    match &row.control {
        Control::Choice { options } => options.iter().map(|o| o.value.clone()).collect(),
        other => panic!("not a choice: {other:?}"),
    }
}

#[test]
fn the_model_card_shows_the_active_model_first_and_what_it_is_called() {
    let cfg = config(
        "beta",
        vec![
            entry("alpha", "alpha-model", true),
            entry("beta", "beta-model", true),
        ],
    );
    let card = model::build(&cfg, &list(Vec::new(), None));
    let row = card.row("model").unwrap();
    assert_eq!(row.value, json!("beta"));
    assert_eq!(options(row), ["beta", "alpha"]);
    assert_eq!(row.detail.as_deref(), Some("Now: alpha-model"));
    assert_eq!(card.more, "hq://settings/keys");
    assert!(card.note.is_none());
}

#[test]
fn a_lent_model_leads_the_card_while_it_is_in_front_and_stays_offered_when_it_is_not() {
    let cfg = config("alpha", vec![entry("alpha", "alpha-model", true)]);
    let lent = |active: bool| {
        let mut l = list(Vec::new(), None);
        l.chain = vec![json!({
            "backend": "laptop", "model": "qwen3:8b", "lent": true, "active": active,
        })];
        l
    };
    let card = model::build(&cfg, &lent(true));
    let row = card.row("model").unwrap();
    assert_eq!(row.value, json!("laptop"));
    assert_eq!(options(row), ["laptop", "alpha"]);
    let card = model::build(&cfg, &lent(false));
    let row = card.row("model").unwrap();
    assert_eq!(row.value, json!("alpha"));
    assert_eq!(options(row), ["alpha", "laptop"]);
    match &row.control {
        Control::Choice { options } => assert_eq!(options[1].label, "qwen3:8b on laptop"),
        other => panic!("not a choice: {other:?}"),
    }
}

#[test]
fn a_disabled_backend_is_not_offered_and_the_list_is_capped() {
    let mut backends = vec![entry("off", "off-model", false)];
    for i in 0..4 {
        backends.push(entry(&format!("b{i}"), &format!("m{i}"), true));
    }
    let copilot: Vec<Value> = (0..10)
        .map(|i| json!({"id": format!("c{i}"), "name": format!("C {i}"), "declared": false}))
        .collect();
    let card = model::build(&config("b1", backends), &list(copilot, Some("stale list")));
    let row = card.row("model").unwrap();
    let opts = options(row);
    assert_eq!(opts.len(), 6, "{opts:?}");
    assert_eq!(opts[0], "b1");
    assert!(!opts.contains(&"off".to_string()));
    assert_eq!(card.note.as_deref(), Some("stale list"));
}

#[test]
fn an_undeclared_copilot_model_is_offered_by_its_id_and_a_declared_one_only_by_its_backend() {
    let cfg = config("alpha", vec![entry("alpha", "alpha-model", true)]);
    let copilot = vec![
        json!({"id": "alpha-model", "name": "Alpha", "declared": true}),
        json!({"id": "new-model", "name": "New one", "declared": false}),
    ];
    let card = model::build(&cfg, &list(copilot, None));
    let row = card.row("model").unwrap();
    assert_eq!(options(row), ["alpha", "new-model"]);
    let Control::Choice { options } = &row.control else {
        unreachable!()
    };
    assert_eq!(
        options[0].label, "Alpha",
        "the catalog's name for the model"
    );
    assert_eq!(options[1].label, "New one");
}

#[test]
fn a_card_the_phone_holds_has_no_server_side_and_an_unknown_one_is_not_found() {
    assert!(server_card("model").is_ok());
    assert!(server_card("nope").is_err());
    assert!(
        server_card("calendar").is_err(),
        "the phone holds the calendar choice"
    );
    assert!(server_card("").is_err());
}

#[tokio::test]
async fn a_change_to_a_row_the_card_does_not_have_or_with_no_model_is_refused_before_anything_is_read()
 {
    let dir = tempfile::tempdir().unwrap();
    let state = WsState::new(dir.path().to_path_buf(), None);
    let bad_row = Change {
        key: "other".into(),
        value: json!("x"),
        expect: None,
    };
    assert!(matches!(
        model::apply(&state, bad_row).await,
        Err(Refusal::UnknownRow)
    ));
    for value in [json!(""), json!(5), json!("a\nb"), json!("x".repeat(300))] {
        let change = Change {
            key: "model".into(),
            value,
            expect: None,
        };
        assert!(matches!(
            model::apply(&state, change).await,
            Err(Refusal::BadValue(_))
        ));
    }
}

fn change(key: &str, value: Value, expect: Option<Value>) -> Change {
    Change {
        key: key.into(),
        value,
        expect,
    }
}

fn ok(result: Result<Applied, Refusal>) -> Applied {
    match result {
        Ok(a) => a,
        Err(Refusal::UnknownRow) => panic!("unknown row"),
        Err(Refusal::BadValue(w)) | Err(Refusal::Failed(w)) => panic!("refused: {w}"),
        Err(Refusal::Changed(_)) => panic!("changed"),
    }
}

/// One test owns the process env (`HQ_CONFIG_PATH`) while it holds `TEST_ENV_LOCK`, as the setup test does. It walks every card
/// but the model through the one engine: a change, its Undo, an old card, and a refused value.
#[tokio::test]
async fn a_tap_changes_one_row_its_undo_puts_it_back_and_an_old_card_cannot_overwrite_a_newer_choice()
 {
    let _env = crate::setup_api::TEST_ENV_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.yaml");
    std::fs::write(
        &config_path,
        "daemon:\n  daily_brief: true\nbudgets:\n  background_run_usd: 1.0\n  budgets:\n    - name: Daily\n      scope: global\n      period: day\n      limit_usd: 2.5\n",
    )
    .unwrap();
    // SAFETY: every test that touches this variable holds TEST_ENV_LOCK.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", &config_path) };
    let state = WsState::new(dir.path().join("vault"), None);

    // A switch in the config file: change, Undo, and a stale Undo.
    let card = view_of(&state, Card::Switches).await.unwrap();
    assert_eq!(card.row("daemon.daily_brief").unwrap().value, json!(true));
    let off = ok(apply_to(
        &state,
        Card::Switches,
        change("daemon.daily_brief", json!(false), Some(json!(true))),
    )
    .await);
    assert_eq!(off.summary, "Daily briefs off");
    assert!(
        std::fs::read_to_string(&config_path)
            .unwrap()
            .contains("daily_brief: false")
    );
    let undo = off.undo.expect("a change can be undone");
    assert_eq!(
        (undo.value.clone(), undo.expect.clone()),
        (json!(true), json!(false))
    );
    // Someone else turns it back on first: the old Undo must not run, and the card comes back fresh.
    let again = ok(apply_to(
        &state,
        Card::Switches,
        change("daemon.daily_brief", json!(true), None),
    )
    .await);
    assert_eq!(again.summary, "Daily briefs on");
    match apply_to(
        &state,
        Card::Switches,
        change(&undo.key, undo.value, Some(undo.expect)),
    )
    .await
    {
        Err(Refusal::Changed(card)) => {
            assert_eq!(card.row("daemon.daily_brief").unwrap().value, json!(true));
        }
        _ => panic!("an old Undo must be refused"),
    }
    // The same value again changes nothing and offers no Undo.
    let same = ok(apply_to(
        &state,
        Card::Switches,
        change("daemon.daily_brief", json!(true), None),
    )
    .await);
    assert!(same.undo.is_none());

    // Refusals: a row the card does not have, a value of the wrong kind.
    assert!(matches!(
        apply_to(
            &state,
            Card::Switches,
            change("governance.bash.sandbox", json!(false), None)
        )
        .await,
        Err(Refusal::UnknownRow)
    ));
    assert!(matches!(
        apply_to(
            &state,
            Card::Switches,
            change("daemon.daily_brief", json!("yes"), None)
        )
        .await,
        Err(Refusal::BadValue(_))
    ));

    // Memory: two owner preferences and one config choice.
    let learn = ok(apply_to(
        &state,
        Card::Memory,
        change("memory.learning", json!(false), None),
    )
    .await);
    assert_eq!(learn.summary, "Save new notes off");
    assert!(!hq_db::owner_prefs::memory_learning_on(&state.db));
    ok(apply_to(
        &state,
        Card::Memory,
        change("daemon.memory_recall", json!("recent"), None),
    )
    .await);
    assert!(
        std::fs::read_to_string(&config_path)
            .unwrap()
            .contains("memory_recall: recent")
    );
    ok(apply_to(
        &state,
        Card::Memory,
        change("memory.consolidation", json!(true), None),
    )
    .await);

    // Topics: the switch, a choice and a stepper.
    ok(apply_to(
        &state,
        Card::Topics,
        change("topics.route", json!("shadow"), None),
    )
    .await);
    let fold = ok(apply_to(
        &state,
        Card::Topics,
        change("topics.fold_after_minutes", json!(90), None),
    )
    .await);
    assert_eq!(fold.summary, "Fold after: 90 minutes");
    assert_eq!(
        crate::topics_api::timings(&state).0,
        90,
        "a timing applies without a restart"
    );
    assert!(matches!(
        apply_to(
            &state,
            Card::Topics,
            change("topics.fold_after_minutes", json!(100_000), None)
        )
        .await,
        Err(Refusal::BadValue(_))
    ));
    ok(apply_to(
        &state,
        Card::Topics,
        change("topics.enabled", json!(true), None),
    )
    .await);
    assert!(crate::topics_api::enabled(&state));

    // Its rows speak to the owner, not in the model's words for the keys, and it says where topics are.
    let topics = view_of(&state, Card::Topics).await.unwrap();
    assert!(topics.note.as_deref().unwrap().contains("Topics tab"));
    for row in &topics.rows {
        let said = row.detail.as_deref().unwrap_or_default();
        assert!(!said.is_empty(), "{} says nothing", row.key);
        assert_ne!(
            Some(said),
            rows::what_of(&row.key).as_deref(),
            "{}",
            row.key
        );
    }

    let memory = view_of(&state, Card::Memory).await.unwrap();
    let recall = memory.row("daemon.memory_recall").unwrap();
    assert_ne!(recall.detail, rows::what_of(&recall.key));

    // Notifications: a kind is silenced and turned back on, a pause runs and ends.
    let tips = ok(apply_to(
        &state,
        Card::Notifications,
        change("kind.tips", json!(false), None),
    )
    .await);
    assert_eq!(tips.summary, "Tips and weekly notes off");
    assert_eq!(tips.card.row("kind.tips").unwrap().value, json!(false));
    ok(apply_to(
        &state,
        Card::Notifications,
        change("kind.tips", json!(true), None),
    )
    .await);
    let paused = ok(apply_to(
        &state,
        Card::Notifications,
        change("pause", json!("1h"), None),
    )
    .await);
    assert_eq!(paused.card.row("pause").unwrap().value, json!("paused"));
    let undo = paused.undo.expect("a pause can be put back");
    assert_eq!(undo.expect, json!("paused"));
    let resumed = ok(apply_to(
        &state,
        Card::Notifications,
        change(&undo.key, undo.value, Some(undo.expect)),
    )
    .await);
    assert_eq!(resumed.card.row("pause").unwrap().value, json!("off"));
    // Quiet hours: no answer reads "Standard", a window is stored and read back, Undo returns to
    // Standard, and a window outside the list is refused.
    let quiet = view_of(&state, Card::Notifications).await.unwrap();
    assert_eq!(quiet.row("quiet").unwrap().value, json!("default"));
    assert!(
        quiet
            .row("quiet")
            .unwrap()
            .detail
            .as_deref()
            .unwrap()
            .contains("time zone is not set"),
        "it says when the clock is the computer's"
    );
    let night = ok(apply_to(
        &state,
        Card::Notifications,
        change("quiet", json!("22:00-06:00"), Some(json!("default"))),
    )
    .await);
    assert_eq!(night.summary, "Quiet hours: 10 pm to 6 am");
    assert_eq!(
        hq_db::owner_prefs::quiet_hours(&state.db).as_deref(),
        Some("22:00-06:00")
    );
    let back = night.undo.expect("quiet hours can be put back");
    let standard = ok(apply_to(
        &state,
        Card::Notifications,
        change(&back.key, back.value, Some(back.expect)),
    )
    .await);
    assert_eq!(standard.card.row("quiet").unwrap().value, json!("default"));
    assert_eq!(hq_db::owner_prefs::quiet_hours(&state.db), None);
    ok(apply_to(
        &state,
        Card::Notifications,
        change("quiet", json!("off"), None),
    )
    .await);
    assert_eq!(
        hq_db::owner_prefs::quiet_hours(&state.db).as_deref(),
        Some("")
    );
    assert!(matches!(
        apply_to(
            &state,
            Card::Notifications,
            change("quiet", json!("03:00-04:00"), None)
        )
        .await,
        Err(Refusal::BadValue(_))
    ));
    ok(apply_to(
        &state,
        Card::Notifications,
        change("quiet", json!("default"), None),
    )
    .await);
    assert!(matches!(
        apply_to(
            &state,
            Card::Notifications,
            change("kind.hq", json!(false), None)
        )
        .await,
        Err(Refusal::UnknownRow)
    ));

    // Spending: a limit can be lowered, never raised, and a lowered one has no Undo.
    let spend = view_of(&state, Card::Spending).await.unwrap();
    let daily = spend.row("limit.Daily").unwrap();
    assert_eq!(daily.value, json!(3), "2.50 shows as 3, rounded up");
    assert!(
        matches!(&daily.control, Control::Stepper { max: 3, .. }),
        "the stepper stops at the limit"
    );
    assert!(spend.row("background_run").is_some());
    let lowered = ok(apply_to(
        &state,
        Card::Spending,
        change("limit.Daily", json!(2), Some(json!(3))),
    )
    .await);
    assert!(lowered.undo.is_none());
    assert_eq!(lowered.card.row("limit.Daily").unwrap().value, json!(2));
    assert_eq!(
        HqConfig::load_cached().unwrap().budgets.budgets[0].limit_usd,
        2.0
    );
    assert!(matches!(
        apply_to(
            &state,
            Card::Spending,
            change("limit.Daily", json!(5), None)
        )
        .await,
        Err(Refusal::BadValue(_))
    ));
    assert!(matches!(
        apply_to(
            &state,
            Card::Spending,
            change("limit.Daily", json!(0), None)
        )
        .await,
        Err(Refusal::BadValue(_))
    ));
    assert_eq!(
        HqConfig::load_cached().unwrap().budgets.budgets[0].limit_usd,
        2.0
    );

    unsafe { std::env::remove_var("HQ_CONFIG_PATH") };
}

#[test]
fn every_row_a_card_offers_is_a_setting_the_chat_tool_may_also_change_or_an_owner_pref() {
    use hq_tools::config_edit::KEYS;
    for (key, _) in switches::SWITCHES {
        assert!(KEYS.iter().any(|k| k.path == *key), "{key} is not in KEYS");
    }
}

/// The rules rows of the Memory card: a suggestion is not in use until Keep, Keep writes the pinned
/// note as the owner, and taking a rule back leaves the note without it.
#[tokio::test]
async fn keeping_a_suggested_rule_writes_the_pinned_note_and_dropping_it_takes_it_out() {
    let dir = tempfile::tempdir().unwrap();
    let state = WsState::new(dir.path().join("vault"), None);
    let now = chrono::Utc::now().timestamp();
    let (a, b) = state
        .db
        .with_conn(|c| {
            let a = hq_db::standing_rules::insert(c, "Always use UGX.", "ugx", false, true, now)?;
            let b = hq_db::standing_rules::insert(
                c,
                "Never use bullet lists.",
                "bullet list",
                true,
                true,
                now,
            )?;
            // A candidate has not come up twice yet and is never shown.
            hq_db::standing_rules::insert(c, "Avoid emoji.", "emoji", true, false, now)?;
            Ok((a, b))
        })
        .unwrap();
    let key = |id: &str| format!("rule:{id}");
    let note = state.vault_path.join(hq_memory::rules::NOTE_PATH);

    let rows = rules::rows(&state);
    assert_eq!(rows.len(), 2, "the candidate is not shown");
    assert!(rows.iter().all(|r| r.value == json!("suggested")));
    assert!(!note.exists(), "a suggestion writes nothing HQ reads");

    rules::write(&state, &key(&a.id), &json!("kept")).unwrap();
    let raw = std::fs::read_to_string(&note).unwrap();
    assert!(raw.contains("pinned: true") && raw.contains("- Always use UGX."));
    assert!(
        !raw.contains("bullet lists"),
        "the other is still only a suggestion"
    );
    let rows = rules::rows(&state);
    assert_eq!(rows[0].value, json!("kept"), "kept rules come first");
    let who = state
        .db
        .with_conn(|c| hq_db::provenance::pin_suggested_by(c, hq_memory::rules::NOTE_PATH, &raw))
        .unwrap();
    assert_eq!(who, None, "written as the owner, so HQ trusts the pin");

    // Dropping the other changes nothing HQ reads; taking the kept one back unpins the note.
    rules::write(&state, &key(&b.id), &json!("dropped")).unwrap();
    assert_eq!(std::fs::read_to_string(&note).unwrap(), raw);
    rules::write(&state, &key(&a.id), &json!("suggested")).unwrap();
    let raw = std::fs::read_to_string(&note).unwrap();
    assert!(raw.contains("pinned: false") && !raw.contains("UGX"));

    // A dropped rule stays on the card for a day so its Undo works, and is not offered again.
    let rows = rules::rows(&state);
    let dropped = rows.iter().find(|r| r.key == key(&b.id)).unwrap();
    assert_eq!(dropped.value, json!("dropped"));
    assert!(rules::write(&state, "rule:nope", &json!("kept")).is_err());
    assert!(rules::write(&state, &key(&a.id), &json!("maybe")).is_err());
    assert!(rules::write(&state, "daemon.x", &json!("kept")).is_err());
}

#[tokio::test]
async fn no_more_than_ten_rules_can_be_kept() {
    let dir = tempfile::tempdir().unwrap();
    let state = WsState::new(dir.path().join("vault"), None);
    let now = chrono::Utc::now().timestamp();
    let ids: Vec<String> = state
        .db
        .with_conn(|c| {
            (0..=hq_memory::rules::MAX_KEPT)
                .map(|i| {
                    Ok(hq_db::standing_rules::insert(
                        c,
                        &format!("Always do thing {i}."),
                        &format!("thing{i}"),
                        false,
                        true,
                        now,
                    )?
                    .id)
                })
                .collect()
        })
        .unwrap();
    for id in &ids[..hq_memory::rules::MAX_KEPT] {
        rules::write(&state, &format!("rule:{id}"), &json!("kept")).unwrap();
    }
    let refused = rules::write(
        &state,
        &format!("rule:{}", ids[hq_memory::rules::MAX_KEPT]),
        &json!("kept"),
    );
    assert!(refused.unwrap_err().contains("Drop one first"));
    let last = state
        .db
        .with_conn(|c| hq_db::standing_rules::get(c, &ids[hq_memory::rules::MAX_KEPT]))
        .unwrap()
        .unwrap();
    assert_eq!(last.status, hq_db::standing_rules::Status::Suggested);
}

#[tokio::test]
async fn the_memory_card_names_a_kept_rule_that_hq_is_not_reading() {
    let dir = tempfile::tempdir().unwrap();
    let state = WsState::new(dir.path().join("vault"), None);
    let now = chrono::Utc::now().timestamp();
    let id = state
        .db
        .with_conn(|c| {
            Ok(hq_db::standing_rules::insert(c, "Always use UGX.", "ugx", false, true, now)?.id)
        })
        .unwrap();
    assert!(rules::unread_note(&state).is_none(), "nothing kept yet");
    // Ten notes pinned ahead of it do not crowd it out: it has a place of its own.
    let notebooks = state.vault_path.join("Notebooks");
    std::fs::create_dir_all(&notebooks).unwrap();
    for i in 0..hq_vault::system::PINNED_CAP {
        std::fs::write(
            notebooks.join(format!("p{i}.md")),
            "---\npinned: true\n---\nnote",
        )
        .unwrap();
    }
    rules::write(&state, &format!("rule:{id}"), &json!("kept")).unwrap();
    assert!(rules::unread_note(&state).is_none());
    // With its pin gone, the card says so.
    std::fs::write(state.vault_path.join(hq_memory::rules::NOTE_PATH), "rules").unwrap();
    assert!(
        rules::unread_note(&state)
            .unwrap()
            .contains("not reading your rules note")
    );
}

/// A tap on a rule goes through the same engine as every other row: a summary, an Undo that puts
/// the old choice back, and a refusal for an old card.
#[tokio::test]
async fn a_rule_row_takes_a_tap_an_undo_and_refuses_a_stale_card() {
    let dir = tempfile::tempdir().unwrap();
    let state = WsState::new(dir.path().join("vault"), None);
    let now = chrono::Utc::now().timestamp();
    let id = state
        .db
        .with_conn(|c| {
            Ok(hq_db::standing_rules::insert(c, "Always use UGX.", "ugx", false, true, now)?.id)
        })
        .unwrap();
    let key = format!("rule:{id}");
    let kept = ok(apply_to(
        &state,
        Card::Memory,
        change(&key, json!("kept"), Some(json!("suggested"))),
    )
    .await);
    assert_eq!(kept.summary, "Always use UGX.: Keep");
    let undo = kept.undo.expect("keeping can be undone");
    assert_eq!(
        (undo.value.clone(), undo.expect.clone()),
        (json!("suggested"), json!("kept"))
    );
    let dropped = ok(apply_to(
        &state,
        Card::Memory,
        change(&key, json!("dropped"), Some(json!("kept"))),
    )
    .await);
    assert_eq!(dropped.card.row(&key).unwrap().value, json!("dropped"));
    match apply_to(
        &state,
        Card::Memory,
        change(&key, undo.value, Some(undo.expect)),
    )
    .await
    {
        Err(Refusal::Changed(card)) => assert_eq!(card.row(&key).unwrap().value, json!("dropped")),
        _ => panic!("an Undo from before the drop must be refused"),
    }
    let back = dropped.undo.expect("a drop can be undone within the day");
    ok(apply_to(
        &state,
        Card::Memory,
        change(&back.key, back.value, Some(back.expect)),
    )
    .await);
    let now_rule = state
        .db
        .with_conn(|c| hq_db::standing_rules::get(c, &id))
        .unwrap()
        .unwrap();
    assert_eq!(now_rule.status, hq_db::standing_rules::Status::Kept);
}

/// A newer note that may replace an older one is a row: a tap replaces, and Undo brings the older
/// note back.
#[tokio::test]
async fn a_changed_note_row_retires_the_old_note_only_on_a_tap() {
    let dir = tempfile::tempdir().unwrap();
    let state = WsState::new(dir.path().join("vault"), None);
    let add = |text: &str| -> i64 {
        state
            .db
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO memories (content, summary, source, created_at, origin)
                     VALUES (?1, ?1, 'chat-turn', '2026-12-01T00:00:00+00:00', 'owner')",
                    [text],
                )?;
                Ok(c.last_insert_rowid())
            })
            .unwrap()
    };
    let old = add("Delivery is on Thursdays");
    let new = add("Delivery is on Fridays");
    state
        .db
        .with_conn(|c| hq_db::memory_changes::ask(c, new, old))
        .unwrap();
    let status = || -> String {
        state
            .db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT status FROM memories WHERE id = ?1", [old], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap()
    };

    let key = format!("change:{new}:{old}");
    let card = view_of(&state, Card::Memory).await.unwrap();
    let row = card.row(&key).unwrap();
    assert_eq!(row.label, "Delivery is on Fridays");
    assert!(
        row.detail
            .as_deref()
            .unwrap()
            .contains("Delivery is on Thursdays")
    );
    assert_eq!(row.value, json!("asked"));
    assert_eq!(status(), "active", "showing the question changes nothing");

    let done = ok(apply_to(
        &state,
        Card::Memory,
        change(&key, json!("replaced"), Some(json!("asked"))),
    )
    .await);
    assert_eq!(status(), "superseded");
    let undo = done.undo.expect("replacing can be undone");
    ok(apply_to(
        &state,
        Card::Memory,
        change(&undo.key, undo.value, Some(undo.expect)),
    )
    .await);
    assert_eq!(status(), "active");
}

#[test]
fn the_model_card_offers_a_background_model_and_its_switches_only_once_one_is_set() {
    let mut cfg = config(
        "alpha",
        vec![
            entry("alpha", "alpha-model", true),
            entry("cheap", "cheap-model", true),
        ],
    );
    let card = model::build(&cfg, &list(Vec::new(), None));
    let bg = card.row("background_model").unwrap();
    assert_eq!(bg.value, json!(""));
    assert_eq!(options(bg)[0], "");
    assert!(card.row("background_compaction").is_none());
    cfg.backends.background = "cheap".into();
    let card = model::build(&cfg, &list(Vec::new(), None));
    assert_eq!(card.row("background_model").unwrap().value, json!("cheap"));
    assert_eq!(
        card.row("background_compaction").unwrap().value,
        json!(true)
    );
    assert_eq!(card.row("background_turns").unwrap().value, json!(true));
    assert_eq!(
        card.row("background_hq_started").unwrap().value,
        json!(false)
    );
}

#[tokio::test]
async fn the_briefs_card_shows_the_default_times_and_changes_one_row_with_undo() {
    let dir = tempfile::tempdir().unwrap();
    let state = WsState::new(dir.path().join("vault"), None);
    // One morning message is the default, so the card asks only for its time.
    let card = view_of(&state, Card::Briefs).await.unwrap();
    assert_eq!(card.row("briefs.style").unwrap().value, json!("message"));
    assert_eq!(card.row("briefs.morning").unwrap().value, json!("07:30"));
    assert!(card.row("briefs.midday").is_none());
    let cards = ok(apply_to(
        &state,
        Card::Briefs,
        change("briefs.style", json!("cards"), Some(json!("message"))),
    )
    .await);
    assert_eq!(
        cards.undo.expect("it can be undone").value,
        json!("message")
    );

    let card = view_of(&state, Card::Briefs).await.unwrap();
    assert_eq!(card.row("briefs.morning").unwrap().value, json!("07:30"));
    assert_eq!(card.row("briefs.midday").unwrap().value, json!("12:30"));
    assert_eq!(card.row("briefs.evening").unwrap().value, json!("18:30"));
    assert_eq!(card.row("briefs.suggest_work").unwrap().value, json!(true));
    assert_eq!(card.row("briefs.say_nothing").unwrap().value, json!(false));

    let moved = ok(apply_to(
        &state,
        Card::Briefs,
        change("briefs.morning", json!("08:00"), Some(json!("07:30"))),
    )
    .await);
    assert_eq!(
        hq_db::owner_prefs::get(&state.db, "briefs.morning")
            .unwrap()
            .as_deref(),
        Some("08:00")
    );
    let undo = moved.undo.expect("a time change can be undone");
    assert_eq!(undo.value, json!("07:30"));

    let off = ok(apply_to(
        &state,
        Card::Briefs,
        change("briefs.midday", json!("off"), None),
    )
    .await);
    assert!(off.undo.is_some());
    assert_eq!(
        view_of(&state, Card::Briefs)
            .await
            .unwrap()
            .row("briefs.midday")
            .unwrap()
            .value,
        json!("off")
    );

    // Refusals: not a time, the wrong kind of value, a row this card does not have.
    for (key, value) in [
        ("briefs.evening", json!("25:99")),
        ("briefs.evening", json!(true)),
        ("briefs.suggest_work", json!("yes")),
        ("briefs.nothing", json!(true)),
    ] {
        assert!(
            apply_to(&state, Card::Briefs, change(key, value, None))
                .await
                .is_err(),
            "{key} should be refused"
        );
    }
}
