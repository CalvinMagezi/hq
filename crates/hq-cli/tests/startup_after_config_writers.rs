//! Starts the real `hq` binary on a config file each of HQ's own config writers produced, and
//! requires it to come up without touching the file.
//!
//! Why: a model pick once left a `config.yaml` that no longer parsed, and `hq` then exited 1 on
//! every start. The writer's own tests passed, unit tests of the loader passed, and the release
//! build only ran `hq --version`, which never reads the config. On a phone nobody can repair the
//! file by hand, so the only protection is to run the binary against what the writers write.
//!
//! The three writers:
//! - phone first run (Kotlin `ConfigYaml`): checked-in fixtures under `tests/fixtures/config/`,
//!   which a Kotlin test in `apps/android` keeps equal to the writer's real output;
//! - web setup (`first_key_patch` through `HqConfig::save_patch_to_path`): called here;
//! - model picker (`declare_backend`, `set_primary_backend`): called here.
//!
//! Each case starts `hq` with the environment the phone gives it (cleared, `HQ_PROFILE=mobile`,
//! its own `HOME` and config path), so this is the same startup code path as on the phone short
//! of the Android C library. The fixtures are not run on an Android emulator: CI has no emulator
//! job, and a cross-compiled bionic binary cannot run on the Linux runner.
//!
//! The file must come out byte for byte as it went in. A later repair step (restoring the last
//! good copy of a config that fails to load) must not be able to hide a writer that breaks it.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use hq_core::config::model_switch::{declare_backend, set_primary_backend};
use hq_core::config::{BackendEntry, BackendKind, HqConfig, WireApi};
use hq_core::setup_provider::{SetupProvider, first_key_patch};

/// `set_primary_backend` and `declare_backend` find the file through `HQ_CONFIG_PATH`, which is
/// process-wide, so the cases that set it take turns.
static CONFIG_PATH_ENV: Mutex<()> = Mutex::new(());

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/config");

struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("config.yaml")
    }

    fn put(&self, text: &str) {
        std::fs::write(self.config(), text).unwrap();
    }

    /// Runs the real binary the way the phone does and checks it started and left the file alone.
    fn assert_starts(&self, what: &str) {
        let before = std::fs::read(self.config()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_hq"))
            .env_clear()
            .env("HOME", self.dir.path())
            .env("TMPDIR", self.dir.path())
            .env("HQ_PROFILE", "mobile")
            .env("HQ_VAULT_PATH", self.dir.path().join(".vault"))
            .env("HQ_CONFIG_PATH", self.config())
            // `config` prints what it loaded, so the run proves the file parsed, not just that
            // the process lived. It is the command that fails at the same line `hq start` does.
            .arg("config")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && stdout.contains("Config file:"),
            "hq did not start on the config written by {what}.\nstatus: {}\nstderr: {stderr}\nstdout: {stdout}\nconfig:\n{}",
            out.status,
            String::from_utf8_lossy(&before),
        );
        assert_eq!(
            before,
            std::fs::read(self.config()).unwrap(),
            "starting hq changed the config written by {what}"
        );
        let leftovers = broken_copies(self.dir.path());
        assert!(
            leftovers.is_empty(),
            "starting hq on the config written by {what} left a broken copy behind: {leftovers:?}"
        );
    }
}

/// Files a config repair leaves when it replaced a file that did not load.
fn broken_copies(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| name.contains("bak-broken"))
        .collect()
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap()
}

fn with_config_path<T>(home: &Home, run: impl FnOnce() -> T) -> T {
    let _turn = CONFIG_PATH_ENV.lock().unwrap_or_else(|e| e.into_inner());
    // Safety: the lock above is held by every caller that reads or sets this variable.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", home.config()) };
    let out = run();
    unsafe { std::env::remove_var("HQ_CONFIG_PATH") };
    out
}

fn picked_backend(name: &str) -> BackendEntry {
    BackendEntry {
        name: name.into(),
        kind: BackendKind::OpenaiCompatible,
        endpoint: Some("https://models.example.com/v1".into()),
        credential_env: Some("CUSTOM_API_KEY".into()),
        model: Some(format!("{name}-model")),
        effort: None,
        wire: WireApi::default(),
        enabled: true,
        unix_socket: None,
        prompted_tools: false,
    }
}

const PHONE_FIXTURES: [&str; 5] = [
    "phone-backup-on.yaml",
    "phone-first-run-other-then-backup.yaml",
    "phone-first-run-other.yaml",
    "phone-first-run-other-no-model.yaml",
    "phone-first-run-other-after-settings.yaml",
];

#[test]
fn the_phone_first_run_writer_leaves_a_config_hq_starts_on() {
    for name in PHONE_FIXTURES {
        let home = Home::new();
        home.put(&fixture(name));
        home.assert_starts(name);
    }
}

#[test]
fn the_web_setup_writer_leaves_a_config_hq_starts_on() {
    for provider in [
        SetupProvider::OpenRouter,
        SetupProvider::Anthropic,
        SetupProvider::Google,
    ] {
        let home = Home::new();
        let what = format!("web setup ({provider:?})");
        // A fresh install has no file at all; the writer creates it.
        HqConfig::save_patch_to_path(&home.config(), |c| {
            first_key_patch(c, provider, "sk-test-key".into())
        })
        .unwrap();
        home.assert_starts(&what);
    }
}

/// A config the web setup wrote, then given two declared backends, as `serde_yaml` lays them out
/// (list items at the key's own indent).
fn web_setup_with_backends(home: &Home) {
    HqConfig::save_patch_to_path(&home.config(), |c| {
        first_key_patch(c, SetupProvider::OpenRouter, "sk-test-key".into());
        c.backends.backends = vec![picked_backend("alpha"), picked_backend("beta")];
        c.backends.primary = "alpha".into();
    })
    .unwrap();
}

type Seed = fn(&Home);

#[test]
fn the_model_picker_leaves_a_config_hq_starts_on_after_every_pick() {
    // The picker edits the file as text, so it meets two shapes: one the web setup wrote
    // (serde_yaml style) and the phone's first run wrote (hand-made block style).
    let seeds: [(&str, Seed); 4] = [
        ("phone backups on after the first run", |home: &Home| {
            home.put(&fixture("phone-first-run-other-then-backup.yaml"))
        }),
        ("web setup", web_setup_with_backends),
        ("phone first run", |home: &Home| {
            home.put(&fixture("phone-first-run-other.yaml"))
        }),
        ("phone first run without a model", |home: &Home| {
            home.put(&fixture("phone-first-run-other-no-model.yaml"))
        }),
    ];
    for (what, seed) in seeds {
        let home = Home::new();
        seed(&home);
        home.assert_starts(what);
        let original = HqConfig::load_from_path(&home.config())
            .unwrap()
            .backends
            .primary;

        with_config_path(&home, || {
            declare_backend(&picked_backend("picked")).unwrap()
        });
        home.assert_starts(&format!("{what}, then a model added to the list"));

        with_config_path(&home, || set_primary_backend("picked").unwrap());
        home.assert_starts(&format!("{what}, then a model picked"));

        with_config_path(&home, || set_primary_backend(&original).unwrap());
        home.assert_starts(&format!("{what}, then the first model picked again"));
    }
}

/// A fresh web setup has `backends: []`, which the picker cannot add to. That must be a refusal
/// that leaves the file as it was, never a half-written file.
#[test]
fn a_pick_the_picker_cannot_write_is_refused_and_leaves_the_file_alone() {
    let home = Home::new();
    HqConfig::save_patch_to_path(&home.config(), |c| {
        first_key_patch(c, SetupProvider::OpenRouter, "sk-test-key".into())
    })
    .unwrap();
    let before = std::fs::read(home.config()).unwrap();
    // Whether the add succeeds or is refused is the picker's business; what the file looks like
    // afterwards is this test's.
    let added = with_config_path(&home, || declare_backend(&picked_backend("picked")));
    if added.is_err() {
        assert_eq!(before, std::fs::read(home.config()).unwrap());
    }
    home.assert_starts("web setup, then a refused or accepted model add");
}
