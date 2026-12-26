//! The phone a lane runs on. The worker does the talking (`phone.cjs`); this finds the phone and the test
//! browser on it, refuses a phone that is locked or taken, and leaves it as it was when the lane ends, also
//! when the worker was killed.

use super::Failure;
use crate::phone_adb;
use hq_screen::{Adb, AdbProgram, phones};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

/// Browser apps a lane may use, first come, and what the owner calls each. They are for tests and hold
/// nothing of the owner's. Never `com.android.chrome`: a debugger connected to a browser reaches every tab
/// and cookie in it.
const TEST_BROWSERS: [(&str, &str); 3] = [
    ("com.chrome.dev", "Chrome Dev"),
    ("com.chrome.canary", "Chrome Canary"),
    ("org.chromium.chrome", "Chromium"),
];
const FLAGS_FILE: &str = "/data/local/tmp/chrome-command-line";
/// The first word of a flags file that a lane wrote.
const OURS: &str = "hq-test-browser";

/// The phones a lane is on, or is about to be on.
static TAKEN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

fn taken() -> MutexGuard<'static, HashSet<String>> {
    TAKEN.lock().unwrap_or_else(|p| p.into_inner())
}

/// A phone for one lane: nobody else gets it until this is dropped.
pub(super) struct Phone {
    adb: PathBuf,
    pub serial: String,
    pub name: String,
    app: &'static str,
    /// The number Android gives the test browser.
    uid: u64,
    /// Where the worker writes what it is about to change on the phone.
    note: PathBuf,
}

impl Drop for Phone {
    fn drop(&mut self) {
        taken().remove(&self.serial);
    }
}

/// The first test browser on the phone, and the number Android gives it.
fn test_browser(adb: &AdbProgram, serial: &str) -> Option<(&'static str, &'static str, u64)> {
    let out = adb
        .run(&["-s", serial, "shell", "pm list packages -e -U"])
        .ok()?;
    let out = String::from_utf8_lossy(&out);
    TEST_BROWSERS.iter().find_map(|&(app, label)| {
        let uid = out.lines().find_map(|l| {
            let of = l.trim().strip_prefix("package:")?.strip_prefix(app)?;
            let digits = of.strip_prefix(" uid:")?;
            digits.split(',').next()?.trim().parse().ok()
        })?;
        Some((app, label, uid))
    })
}

/// The phones plugged in here that take orders: what the owner calls each, its id, and the browser for
/// tests that is on it.
pub(super) fn ready(adb: Option<PathBuf>) -> Vec<Value> {
    let Some(adb) = adb.map(AdbProgram) else {
        return Vec::new();
    };
    phones(&adb)
        .iter()
        .filter(|p| p["state"] == json!("ready"))
        .map(|p| {
            let browser = test_browser(&adb, p["serial"].as_str().unwrap_or_default());
            let browser = browser.map(|(app, label, _)| json!({ "app": app, "name": label }));
            json!({ "name": p["model"], "id": p["serial"], "browser": browser })
        })
        .collect()
}

impl Phone {
    /// The phone with this id, when it is unlocked, free, and `app` is the test browser on it. `notes` is
    /// where what is changed on phones is written down.
    pub fn find(adb: Option<PathBuf>, id: &str, app: &str, notes: &Path) -> Result<Self, Failure> {
        let adb = adb.ok_or((
            "adb_missing",
            "adb is not installed on that computer (brew install android-platform-tools)"
                .to_string(),
        ))?;
        let program = AdbProgram(adb.clone());
        let name = phones(&program)
            .iter()
            .find(|p| p["serial"] == json!(id) && p["state"] == json!("ready"))
            .map(|p| p["model"].as_str().unwrap_or_default().to_string())
            .ok_or((
                "no_phone",
                "that phone is not plugged in with USB debugging allowed".to_string(),
            ))?;
        let (app, _, uid) = test_browser(&program, id)
            .filter(|(found, ..)| *found == app)
            .ok_or((
                "no_phone",
                "the browser for tests on that phone is not the one that was asked for: ask again"
                    .to_string(),
            ))?;
        if !taken().insert(id.to_string()) {
            return Err((
                "phone_busy",
                "another test is running on that phone: finish it first".into(),
            ));
        }
        let phone = Self {
            adb,
            serial: id.to_string(),
            name,
            app,
            uid,
            note: notes.join(format!("{}.json", id.replace(':', "_"))),
        };
        std::fs::create_dir_all(notes)
            .map_err(|e| ("phone_failed", format!("nothing can be written there: {e}")))?;
        phone.put_back();
        let says = |what: &str| phone.shell(&format!("dumpsys {what}")).unwrap_or_default();
        if !phone_adb::is_open(&says("power"), &says("window policy")) {
            return Err((
                "phone_locked",
                "the phone is locked or its screen is off: unlock it, then ask again".into(),
            ));
        }
        Ok(phone)
    }

    fn adb(&self, words: &[&str]) -> Option<String> {
        let words = [&["-s", self.serial.as_str()], words].concat();
        let out = AdbProgram(self.adb.clone()).run(&words).ok()?;
        Some(String::from_utf8_lossy(&out).trim().to_string())
    }

    fn shell(&self, line: &str) -> Option<String> {
        self.adb(&["shell", line])
    }

    /// What the worker needs to know.
    pub fn for_worker(&self) -> Value {
        json!({ "adb": self.adb, "serial": self.serial, "app": self.app, "uid": self.uid, "note": self.note })
    }

    /// Ends the test browser, and with it the private context and its sign-in.
    pub fn stop(&self) {
        self.shell(&format!("am force-stop {}", self.app));
        self.put_back();
    }

    /// Undoes what a worker wrote down and may not have come to undo itself. A phone that is not there
    /// keeps its note, for the next run on it.
    fn put_back(&self) {
        let Ok(text) = std::fs::read_to_string(&self.note) else {
            return;
        };
        let was: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if self.undo(&was).is_some() {
            let _ = std::fs::remove_file(&self.note);
        }
    }

    fn undo(&self, was: &Value) -> Option<()> {
        let app = was["app"].as_str().unwrap_or_default();
        if TEST_BROWSERS.iter().any(|(known, _)| *known == app) {
            self.shell(&format!("am force-stop {app}"))?;
            if self.shell("settings get global debug_app")? == app {
                let before = was["debugged"].as_str().unwrap_or_default();
                let named = before.contains('.')
                    && before
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
                self.shell(&if named {
                    format!("settings put global debug_app {before}")
                } else {
                    "settings delete global debug_app".to_string()
                })?;
            }
        }
        let flags = self.shell(&format!("cat {FLAGS_FILE} 2>/dev/null || true"))?;
        if flags.starts_with(OURS) {
            self.shell(&format!("rm -f {FLAGS_FILE}"))?;
        }
        if let Some(port) = was["door"].as_u64() {
            // It fails when it is gone already, as after the cable was out.
            self.adb(&["reverse", "--remove", &format!("tcp:{port}")]);
        }
        Some(())
    }
}
