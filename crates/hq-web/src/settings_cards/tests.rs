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
        chain: Vec::new(),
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
    assert_eq!(off.summary, "Daily brief off");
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
    assert_eq!(again.summary, "Daily brief on");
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
    assert_eq!(HqConfig::load().unwrap().budgets.budgets[0].limit_usd, 2.0);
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
    assert_eq!(HqConfig::load().unwrap().budgets.budgets[0].limit_usd, 2.0);

    unsafe { std::env::remove_var("HQ_CONFIG_PATH") };
}

#[test]
fn every_row_a_card_offers_is_a_setting_the_chat_tool_may_also_change_or_an_owner_pref() {
    use hq_tools::config_edit::KEYS;
    for (key, _) in switches::SWITCHES {
        assert!(KEYS.iter().any(|k| k.path == *key), "{key} is not in KEYS");
    }
}
