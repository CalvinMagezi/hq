use super::*;
use hq_core::config::{BackendEntry, BackendKind, BackendsConfig, HqConfig, WireApi};
use hq_core::settings_cards::{Control, Row};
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
