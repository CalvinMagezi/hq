//! The same engine against a fake `adb` program, started the way the real one is (`exec`, no shell
//! on this side, a short environment), so what is checked here includes the words crossing the
//! process boundary. The fake logs every call and answers by the contents of a `mode` file.

use super::*;
use runner::RealAdb;
use std::os::unix::fs::PermissionsExt;

const SCRIPT: &str = r#"#!/bin/sh
dir=$(dirname "$0")
echo "$@" >> "$dir/log"
mode=$(cat "$dir/mode" 2>/dev/null || echo ready)
if [ "$1" = "devices" ]; then
  echo "List of devices attached"
  case "$mode" in
    unauth) printf 'ABC123\tunauthorized\n' ;;
    two) printf 'ABC123\tdevice\nDEF456\tdevice\n' ;;
    none) ;;
    *) printf 'ABC123\tdevice usb:1-1\n' ;;
  esac
  exit 0
fi
shift 2
case "$1" in
  shell)
    shift
    case "$*" in
      "dumpsys power") echo "  mWakefulness=Awake" ;;
      "dumpsys window policy") echo "  showing=false" ;;
      "getprop ro.product.model") echo "Fake Phone" ;;
      "dumpsys window | grep -E 'mCurrentFocus|mFocusedApp'") echo "  mCurrentFocus=Window{1 u0 com.example.calc/.Main}" ;;
      *)
        if [ "$mode" = "offline_mid" ]; then echo "error: device offline" >&2; exit 1; fi
        ;;
    esac
    ;;
  install) echo Success ;;
esac
exit 0
"#;

struct Bin {
    dir: tempfile::TempDir,
    engine: Engine,
}

fn bin() -> Bin {
    let dir = tempfile::tempdir().unwrap();
    let adb = dir.path().join("adb");
    std::fs::write(&adb, SCRIPT).unwrap();
    std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths([
        dir.path(),
        std::path::Path::new("/usr/bin"),
        std::path::Path::new("/bin"),
    ])
    .unwrap();
    let work = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Box::new(RealAdb::with_path(path)),
        Box::new(|| 5_000),
        work.keep(),
    );
    Bin { dir, engine }
}

impl Bin {
    fn mode(&self, m: &str) {
        std::fs::write(self.dir.path().join("mode"), m).unwrap();
    }
    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

#[test]
fn a_session_and_a_grant_through_a_real_process() {
    let b = bin();
    let s = b.engine.call("phone.start", &json!({})).unwrap();
    assert_eq!(s["open"], true);
    b.engine
        .call(
            "phone.run",
            &json!({"op":"grant_permission","package":"online.agenthq.app","permission":"android.permission.WRITE_SECURE_SETTINGS"}),
        )
        .unwrap();
    assert!(
        b.log().iter().any(|l| l == "-s ABC123 shell pm grant online.agenthq.app android.permission.WRITE_SECURE_SETTINGS"),
        "{:?}",
        b.log()
    );
}

#[test]
fn an_unauthorised_phone_is_reported_in_words_not_as_an_adb_error() {
    let b = bin();
    b.mode("unauth");
    let (c, m) = b.engine.call("phone.start", &json!({})).unwrap_err();
    assert_eq!(c, "unauthorized");
    assert!(m.contains("Allow"), "{m}");
    assert!(!m.contains("unauthorized usb"), "{m}");
}

#[test]
fn two_phones_need_one_named() {
    let b = bin();
    b.mode("two");
    assert_eq!(
        b.engine.call("phone.start", &json!({})).unwrap_err().0,
        "several_devices"
    );
    b.engine
        .call("phone.start", &json!({"serial":"DEF456"}))
        .unwrap();
    assert!(
        b.log().iter().any(|l| l.starts_with("-s DEF456 ")),
        "{:?}",
        b.log()
    );
    assert!(
        !b.log().iter().any(|l| l.starts_with("-s ABC123 ")),
        "{:?}",
        b.log()
    );
}

#[test]
fn the_phone_dropping_off_mid_operation_ends_the_session() {
    let b = bin();
    b.engine.call("phone.start", &json!({})).unwrap();
    b.mode("offline_mid");
    let (c, _) = b
        .engine
        .call(
            "phone.run",
            &json!({"op":"put_setting","name":"zen_mode","value":1}),
        )
        .unwrap_err();
    assert_eq!(c, "device_gone");
    b.mode("ready");
    assert_eq!(
        b.engine
            .call(
                "phone.run",
                &json!({"op":"put_setting","name":"zen_mode","value":1})
            )
            .unwrap_err()
            .0,
        "no_session"
    );
}

#[test]
fn an_operation_off_the_list_never_starts_the_program() {
    let b = bin();
    b.engine.call("phone.start", &json!({})).unwrap();
    let before = b.log().len();
    for op in [
        json!({"op":"shell","command":"id"}),
        json!({"op":"put_setting","name":"adb_enabled","value":1}),
        json!({"op":"grant_permission","package":"online.agenthq.app","permission":"android.permission.CAMERA"}),
    ] {
        assert_eq!(
            b.engine.call("phone.run", &op).unwrap_err().0,
            "not_allowed",
            "{op}"
        );
    }
    assert_eq!(b.log().len(), before);
}

#[test]
fn adb_missing_from_the_search_path_is_said_plainly() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Box::new(RealAdb::with_path(dir.path().as_os_str().to_owned())),
        Box::new(|| 0),
        dir.path().to_path_buf(),
    );
    assert_eq!(
        engine.call("phone.status", &json!({})).unwrap_err().0,
        "adb_missing"
    );
}
