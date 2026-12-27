use super::*;

fn offered(ids: &[&str]) -> Vec<PlanModel> {
    ids.iter()
        .map(|id| PlanModel {
            id: id.to_string(),
            name: id.to_string(),
        })
        .collect()
}

fn with_other() -> HqConfig {
    HqConfig {
        backends: serde_yaml::from_str(
            "primary: other\nbackends:\n  - name: other\n    kind: openrouter\n    model: x/y\n",
        )
        .unwrap(),
        ..HqConfig::default()
    }
}

#[test]
fn a_first_connect_answers_with_luna() {
    let mut config = HqConfig::default();
    connect(
        &mut config,
        &offered(&["gpt-6.1-sol", "gpt-6-luna"]),
        true,
        true,
    );
    assert_eq!(config.backends.primary, "chatgpt");
    assert_eq!(entry(&config).unwrap().model.as_deref(), Some("gpt-6-luna"));
    assert_eq!(config.default_model, "gpt-6-luna");
    assert!(config.backends.validate().is_ok());
}

#[test]
fn the_old_primary_stays_behind_the_plan() {
    let mut config = with_other();
    connect(&mut config, &[], true, false);
    assert_eq!(config.backends.primary, "chatgpt");
    assert_eq!(config.backends.fallbacks, ["other"]);
    assert!(!config.chatgpt.background);
}

#[test]
fn connecting_without_answering_leaves_the_chain_alone() {
    let mut config = with_other();
    connect(&mut config, &[], false, true);
    assert_eq!(config.backends.primary, "other");
    assert!(config.backends.fallbacks.is_empty());
    assert!(entry(&config).is_some());
}

#[test]
fn signing_in_again_keeps_the_model_that_was_picked() {
    let mut config = HqConfig::default();
    let list = offered(&["gpt-6-luna", "gpt-6.1-sol"]);
    connect(&mut config, &list, true, true);
    change(&mut config, Some("gpt-6.1-sol"), None, None).unwrap();
    connect(&mut config, &list, true, true);
    assert_eq!(
        entry(&config).unwrap().model.as_deref(),
        Some("gpt-6.1-sol")
    );
    assert_eq!(config.backends.backends.len(), 1);
}

#[test]
fn a_model_the_account_no_longer_offers_is_replaced() {
    let mut config = HqConfig::default();
    connect(&mut config, &offered(&["old-model"]), true, true);
    connect(&mut config, &offered(&["gpt-6-luna"]), true, true);
    assert_eq!(entry(&config).unwrap().model.as_deref(), Some("gpt-6-luna"));
}

#[test]
fn disconnecting_hands_back_to_the_model_before() {
    let mut config = with_other();
    connect(&mut config, &[], true, true);
    disconnect(&mut config);
    assert_eq!(config.backends.primary, "other");
    assert!(config.backends.fallbacks.is_empty());
    assert!(entry(&config).is_none());
    assert_ne!(config.default_model, "gpt-6-luna");
}

#[test]
fn disconnecting_the_only_model_leaves_no_chain() {
    let mut config = HqConfig::default();
    connect(&mut config, &[], true, true);
    disconnect(&mut config);
    assert!(!config.backends.is_configured());
    assert_eq!(config.default_model, HqConfig::default().default_model);
}

#[test]
fn answering_can_be_turned_off_and_on() {
    let mut config = with_other();
    connect(&mut config, &[], true, true);
    change(&mut config, None, Some(false), None).unwrap();
    assert_eq!(config.backends.primary, "other");
    assert!(config.backends.fallbacks.is_empty());
    change(&mut config, None, Some(true), Some(false)).unwrap();
    assert_eq!(config.backends.primary, "chatgpt");
    assert_eq!(config.backends.fallbacks, ["other"]);
    assert!(!config.chatgpt.background);
}

#[test]
fn nothing_changes_before_a_sign_in() {
    let mut config = with_other();
    assert!(change(&mut config, None, Some(true), None).is_err());
}
