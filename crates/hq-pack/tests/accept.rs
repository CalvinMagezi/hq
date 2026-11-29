mod common;

use common::{accepted, dir_with, fixture_copy, manifest};
use hq_pack::{FirstRunStep, Mode, TOKEN_NAMES, ViewText, load_dir, stock, validate_text};

#[test]
fn light_example_validates_and_resolves_every_token() {
    let pack = load_dir(fixture_copy("light-example").path()).expect("fixture validates");
    let view = &pack.view;
    assert_eq!(view.mode, Mode::Light);
    assert_eq!(view.app_name.as_deref(), Some("Example Field"));
    assert_eq!(
        view.first_run,
        Some(vec![FirstRunStep::Chat, FirstRunStep::Notifications])
    );
    assert_eq!(view.tokens.len(), TOKEN_NAMES.len());
    // Set by the pack:
    assert_eq!(view.tokens["surface_000"], "#F9F9F9");
    assert_eq!(view.tokens["accent"], "#006B1A");
    // Unset ones take the light stock values.
    for (name, rgb) in stock(Mode::Light) {
        let hex = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
        assert_eq!(view.tokens[name], hex, "{name}");
    }
    assert_eq!(view.strings.len(), 2);
    assert!(view.strings["state_connected"].args.is_empty());
    assert_eq!(view.strings["document_title"].args, ["place"]);
}

#[test]
fn a_bare_manifest_is_the_stock_dark_look() {
    let pack = load_dir(fixture_copy("dark-minimal").path()).expect("fixture validates");
    assert_eq!(pack.view.mode, Mode::Dark);
    assert_eq!(pack.view.app_name, None);
    assert_eq!(pack.view.tokens["surface_000"], "#000000");
    assert!(pack.keeps_category("anything") && pack.keeps_builtin_skill("anything"));
    assert_eq!(pack.defaults, serde_json::json!({}));
}

#[test]
fn the_view_serializes_to_exactly_the_public_keys() {
    let pack = load_dir(fixture_copy("light-example").path()).expect("fixture validates");
    let v = serde_json::to_value(&pack.view).expect("json");
    let mut keys: Vec<_> = v.as_object().expect("object").keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "app_name",
            "first_run",
            "mode",
            "name",
            "strings",
            "tokens",
            "version"
        ]
    );
    assert_eq!(
        v["strings"]["state_connected"]["text"],
        "Connected to Example Field"
    );
    assert_eq!(
        v["strings"]["document_title"]["args"],
        serde_json::json!(["place"])
    );
}

#[test]
fn narrowing_lists_are_kept_and_asked_about() {
    let pack = accepted("tools:\n  categories: [tasks, vault]\nskills:\n  builtin: [hq-tasks]");
    assert!(pack.keeps_category("tasks") && !pack.keeps_category("web"));
    assert!(pack.keeps_builtin_skill("hq-tasks") && !pack.keeps_builtin_skill("hq-vault"));
}

#[test]
fn every_allowed_default_builds_a_nested_object() {
    let pack = accepted(
        "defaults:\n  default_model: relay\n  chat_turn_timeout_secs: 90\n  mobile.data_saver: true\n  governance.background_review: false",
    );
    assert_eq!(
        pack.defaults,
        serde_json::json!({
            "default_model": "relay",
            "chat_turn_timeout_secs": 90,
            "mobile": { "data_saver": true },
            "governance": { "background_review": false },
        })
    );
}

#[test]
fn a_plural_override_keeps_its_forms_and_may_drop_the_count_from_one() {
    let pack =
        accepted("strings:\n  moved_notes:\n    one: \"A single note\"\n    other: \"{n} notes\"");
    let s = &pack.view.strings["moved_notes"];
    assert_eq!(s.args, ["n"]);
    assert!(matches!(&s.text, ViewText::Plural { forms } if forms.len() == 2));
}

#[test]
fn a_sentence_may_move_its_placeholders() {
    accepted("strings:\n  document_title: \"Example · {place}\"");
}

#[test]
fn the_manifest_without_a_trailing_newline_or_with_one_validates_the_same() {
    let text = manifest("");
    assert!(validate_text(text.trim_end()).is_ok());
    assert!(load_dir(dir_with(text.as_bytes()).path()).is_ok());
}
