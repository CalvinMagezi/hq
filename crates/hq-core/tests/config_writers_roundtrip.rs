//! Every writer of `config.yaml` in hq-core, run on the file the previous writer left, and each
//! result loaded by the real loader. No hand-written YAML is the starting point: the first file is
//! `save_patch`'s own output. Its own test binary because the writers that take no path read
//! `HQ_CONFIG_PATH`, a process-wide variable, so the tests take turns.

use hq_core::config::{
    BackendEntry, BackendKind, HqConfig, WireApi,
    model_switch::{declare_backend, set_primary_backend},
};
use hq_core::setup_provider::{SetupProvider, first_key_patch};

fn backend(name: &str, model: &str) -> BackendEntry {
    BackendEntry {
        name: name.into(),
        kind: BackendKind::OpenaiCompatible,
        endpoint: Some("https://example.com/v1".into()),
        credential_env: None,
        model: Some(model.into()),
        effort: None,
        wire: WireApi::Responses,
        enabled: true,
        unix_socket: None,
        prompted_tools: false,
    }
}

#[test]
fn each_writer_leaves_a_file_the_loader_accepts() {
    let _turn = ENV_TURN.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    // SAFETY: held under `ENV_TURN`, which every test that reads the variable takes first.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", &path) };

    // save_patch: the typed writer.
    HqConfig::save_patch_to_path(&path, |c| {
        c.backends.backends = vec![backend("alpha", "alpha-1"), backend("beta", "beta-1")];
        c.backends.primary = "alpha".into();
        c.backends.fallbacks = vec!["beta".into()];
    })
    .unwrap();
    let loaded = HqConfig::load_from_path(&path).unwrap();
    assert_eq!(loaded.backends.primary, "alpha");

    // set_primary_backend: the line editor behind the model picker.
    let (model, realigned) = set_primary_backend("beta").unwrap();
    assert_eq!(model.as_deref(), Some("beta-1"));
    assert!(realigned);
    let loaded = HqConfig::load_from_path(&path).unwrap();
    assert_eq!(loaded.backends.primary, "beta");
    assert_eq!(loaded.backends.fallbacks, ["alpha"]);
    assert_eq!(loaded.default_model, "beta-1");

    // declare_backend: adds an entry to the list in place.
    declare_backend(&backend("gamma", "gamma-1")).unwrap();
    let loaded = HqConfig::load_from_path(&path).unwrap();
    assert!(loaded.backends.backends.iter().any(|b| b.name == "gamma"));
    assert_eq!(loaded.backends.primary, "beta", "the rest is untouched");

    // set_key: the scalar line editor behind `hq config <key> <value>`.
    HqConfig::set_key("default_model", "custom-model").unwrap();
    let loaded = HqConfig::load_from_path(&path).unwrap();
    assert_eq!(loaded.default_model, "custom-model");
    assert_eq!(loaded.backends.backends.len(), 3);

    HqConfig::set_key("ws_port", "5700").unwrap();
    HqConfig::set_key("local_only", "false").unwrap();
    HqConfig::set_key("default_model", "a \"quoted\" name").unwrap();
    let loaded = HqConfig::load_from_path(&path).unwrap();
    assert_eq!((loaded.ws_port, loaded.local_only), (5700, false));
    assert_eq!(loaded.default_model, "a \"quoted\" name");
    HqConfig::set_key("default_model", "custom-model").unwrap();

    // A name HQ does not know changes nothing.
    let before = std::fs::read_to_string(&path).unwrap();
    assert!(HqConfig::set_key("name", "Bob").is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

    // A write the loader would reject (a word for a port number) is refused, and the file stays.
    let before = std::fs::read_to_string(&path).unwrap();
    let err = HqConfig::set_key("ws_port", "not-a-number").unwrap_err();
    assert!(err.to_string().contains("would not load"), "{err}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

    // Every write kept the file before it and the newest good copy.
    let prev = std::fs::read_to_string(path.with_extension("yaml.bak-prev")).unwrap();
    assert!(
        prev.contains("beta-1"),
        "bak-prev is the file before the last good write"
    );
    let last_good = std::fs::read_to_string(path.with_extension("yaml.bak-last-good")).unwrap();
    assert_eq!(last_good, std::fs::read_to_string(&path).unwrap());
}

/// The first-run file the Android app writes, checked in for the startup tests in hq-cli (a Kotlin
/// test keeps them equal to the app's real output). The picker edits these as text.
fn phone_fixture(name: &str) -> String {
    let path = format!(
        "{}/../hq-cli/tests/fixtures/config/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(path).unwrap()
}

/// Every starting shape the model picker meets, edited by each of its operations and loaded after
/// each step. The web-setup file is the real output of `save_patch` with no backends declared:
/// on it the picker used to refuse with "the edited config would not parse".
#[test]
fn the_model_picker_works_on_every_shape_a_config_starts_in() {
    let shapes: Vec<(&str, String)> = vec![
        ("web setup", {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("c.yaml");
            HqConfig::save_patch_to_path(&path, |c| {
                first_key_patch(c, SetupProvider::OpenRouter, "sk-test-key".into())
            })
            .unwrap();
            std::fs::read_to_string(path).unwrap()
        }),
        (
            "phone first run",
            phone_fixture("phone-first-run-other.yaml"),
        ),
        (
            "phone no model",
            phone_fixture("phone-first-run-other-no-model.yaml"),
        ),
        (
            "phone after settings",
            phone_fixture("phone-first-run-other-after-settings.yaml"),
        ),
    ];
    for (what, text) in shapes {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, text).unwrap();
        let original = HqConfig::load_from_path(&path).unwrap().backends.primary;
        // SAFETY: held under `ENV_TURN`, which every test that reads the variable takes first.
        let _turn = ENV_TURN.lock().unwrap_or_else(|e| e.into_inner());
        unsafe { std::env::set_var("HQ_CONFIG_PATH", &path) };

        declare_backend(&backend("picked", "picked-model"))
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        let loaded = HqConfig::load_from_path(&path).unwrap();
        assert!(
            loaded.backends.backends.iter().any(|b| b.name == "picked"),
            "{what}"
        );
        assert_eq!(
            loaded.backends.primary, original,
            "{what}: adding does not switch"
        );

        set_primary_backend("picked").unwrap_or_else(|e| panic!("{what}: {e}"));
        let loaded = HqConfig::load_from_path(&path).unwrap();
        assert_eq!(loaded.backends.primary, "picked", "{what}");
        assert_eq!(loaded.default_model, "picked-model", "{what}");
    }
}

static ENV_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
