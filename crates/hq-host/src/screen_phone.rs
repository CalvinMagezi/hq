//! The phones this computer reaches through `adb`, as screens: `screen.phone_look`,
//! `screen.phone_ui` and `screen.phone_act`, and the `phones` list in `screen.status`. The work is `hq_screen`'s; this
//! finds `adb`, checks the serial and decides which apps HQ is kept out of.

use std::path::{Path, PathBuf};

use hq_screen::{Adb, AdbProgram, call_phone, phones};
use serde_json::{Value, json};

use crate::{phone_adb, phone_allow, screen_phone_pair, screen_phone_unlock};

type Fail = (&'static str, String);

/// Why HQ may not see or touch what is in front, from the phone's own focus lines.
fn keep_out(front: &str) -> Result<(), String> {
    let apps = phone_adb::front_apps(front);
    if apps.is_empty() {
        return Err("HQ cannot tell which app is on the phone (the lock screen and the notification shade look like this). If the phone is locked and its entry says unlock, use action unlock. Otherwise press homescreen, or ask the owner to unlock it.".into());
    }
    if apps.iter().any(|app| phone_allow::drive_denied(app)) {
        return Err("HQ keeps out of money, password and code apps, and HQ's own app, on a phone. The owner can use them from the Screens page; press homescreen to carry on.".into());
    }
    Ok(())
}

/// Where this host keeps what it knows of the phone it runs on.
pub(crate) fn self_dir() -> PathBuf {
    hq_core::config::HqConfig::hq_dir().join("phone")
}

/// The serial of the phone this host runs on, when the owner has said it runs on one: the file
/// `self` holds the port `adb` listens on there, after `adb tcpip <port>` was run on that phone.
pub(crate) fn self_serial(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join("self"))
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .filter(|p| *p != 0)
        .map(|port| format!("127.0.0.1:{port}"))
}

/// Joins `adb` here to the phone this host runs on. `adb` forgets a network phone when its server
/// restarts, so this runs before each use.
fn join_self(adb: &dyn Adb, dir: &Path) {
    if let Some(serial) = self_serial(dir) {
        // A phone that restarted no longer listens: it is then simply not in the list.
        let _ = adb.run(&["connect", &serial]);
    }
}

/// Adds the phones plugged in here to a `screen.status` answer.
pub(crate) fn add_to_status(status: &mut Value) {
    if let Some(adb) = phone_adb::adb_program()
        && status.is_object()
    {
        let adb = AdbProgram(adb);
        let dir = self_dir();
        join_self(&adb, &dir);
        let mut listed = phones(&adb);
        for phone in &mut listed {
            let serial = phone["serial"].as_str().unwrap_or_default();
            if screen_phone_unlock::can_unlock(serial, &dir) {
                phone["unlock"] = json!(true);
            }
        }
        status["phones"] = json!(listed);
        // A phone can be added here with no cable (`screen.phone_pair`).
        status["adb"] = json!(true);
    }
}

fn serial_of(params: &Value) -> Result<&str, Fail> {
    params
        .get("phone")
        .and_then(Value::as_str)
        .filter(|s| phone_allow::serial_ok(s))
        .ok_or(("invalid", "name the phone by its serial".to_string()))
}

fn no_adb() -> Fail {
    (
        "adb_missing",
        "adb is not installed on that computer (brew install android-platform-tools)".to_string(),
    )
}

fn call_with(adb: Option<PathBuf>, method: &str, params: &Value) -> Result<Value, Fail> {
    let serial = serial_of(params)?;
    let adb = adb.ok_or_else(no_adb)?;
    // Kept out unless the caller says it is the owner: a caller that forgets gets the guard.
    let owner = params.get("owner").and_then(Value::as_bool) == Some(true);
    let guard: Option<hq_screen::Guard<'_>> = if owner { None } else { Some(&keep_out) };
    call_phone(&AdbProgram(adb), serial, method, params, guard)
}

pub(crate) fn call(method: &str, params: &Value) -> Result<Value, Fail> {
    let adb = phone_adb::adb_program();
    if let Some(adb) = &adb {
        join_self(&AdbProgram(adb.clone()), &self_dir());
    }
    if method == "screen.phone_pair" {
        let adb = AdbProgram(adb.ok_or_else(no_adb)?);
        return screen_phone_pair::pair(&adb, params, &self_dir(), &std::thread::sleep);
    }
    if method == "screen.phone_unlock" {
        let serial = serial_of(params)?;
        let adb = AdbProgram(adb.ok_or_else(no_adb)?);
        return screen_phone_unlock::unlock(&adb, serial, &self_dir(), &std::thread::sleep);
    }
    call_with(adb, method, params)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn front(package: &str) -> String {
        format!("  mCurrentFocus=Window{{1f u0 {package}/.Main}}\n")
    }

    #[test]
    fn hq_moves_about_the_phone_but_keeps_out_of_money_and_secrets() {
        for open in [
            "com.android.chrome",
            "com.sec.android.app.launcher",
            "online.agenthq.home",
            "com.android.systemui",
        ] {
            assert!(keep_out(&front(open)).is_ok(), "{open}");
        }
        for shut in [
            "com.example.bank",
            "com.mtn.momo.app",
            "com.x8bit.bitwarden",
            "com.google.android.apps.authenticator2",
            "online.agenthq.app",
            "online.agenthq.keys",
        ] {
            assert!(keep_out(&front(shut)).is_err(), "{shut}");
        }
        assert!(keep_out("  mCurrentFocus=Window{1f u0 NotificationShade}\n").is_err());
        assert!(keep_out("").is_err());
    }

    #[test]
    fn a_serial_that_is_not_plain_and_a_computer_with_no_adb_are_refused() {
        for bad in [json!({}), json!({"phone": "-s"}), json!({"phone": "a b"})] {
            assert_eq!(
                call_with(None, "screen.phone_look", &bad).unwrap_err().0,
                "invalid"
            );
        }
        let ok = json!({"phone": "R58AB12"});
        assert_eq!(
            call_with(None, "screen.phone_look", &ok).unwrap_err().0,
            "adb_missing"
        );
    }

    #[test]
    fn a_host_on_a_phone_joins_it_only_when_the_owner_named_a_port() {
        #[derive(Default)]
        struct Asked(std::cell::RefCell<Vec<String>>);
        impl Adb for Asked {
            fn run(&self, args: &[&str]) -> Result<Vec<u8>, Fail> {
                self.0.borrow_mut().push(args.join(" "));
                Ok(Vec::new())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("self");
        let adb = Asked::default();
        join_self(&adb, dir.path());
        for bad in ["", "0", "70000", "5555; reboot", "example.com:5555"] {
            std::fs::write(&marker, bad).unwrap();
            join_self(&adb, dir.path());
        }
        assert!(adb.0.borrow().is_empty());
        std::fs::write(&marker, "5555\n").unwrap();
        join_self(&adb, dir.path());
        assert_eq!(*adb.0.borrow(), ["connect 127.0.0.1:5555"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_tap_goes_to_adb_for_the_owner_and_hq_is_guarded_unless_told_otherwise() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("asked");
        let adb = dir.path().join("adb");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$*\" in\n*'window displays') echo 'cur=1001x2001';;\n*mCurrentFocus*) echo '  mCurrentFocus=Window{{1 u0 com.example.bank/.M}}';;\nesac\n",
            log.display()
        );
        std::fs::write(&adb, script).unwrap();
        std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
        let tap = |owner: bool| {
            let params = json!({"phone": "S1", "owner": owner,
                "actions": [{"type": "click", "x": 0.5, "y": 0.5}]});
            call_with(Some(adb.clone()), "screen.phone_act", &params)
        };
        assert_eq!(tap(false).unwrap_err().0, "screen_denied");
        assert!(!std::fs::read_to_string(&log).unwrap().contains("input tap"));
        tap(true).unwrap();
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .contains("-s S1 shell input tap 500 1000")
        );
    }
}
