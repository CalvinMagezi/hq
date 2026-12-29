//! What belongs beside a computer's screen in `screen.status`, so nobody is surprised after
//! saying yes to HQ using it: its power, how soon it will sleep, and who unlocked it from afar.
//!
//! The record of unlocks is kept here, on the computer that was unlocked, so it can be told apart
//! from someone at the keyboard: an unlock that is not listed was not HQ's.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::facts::{parse_pmset_batt, power_from_sysfs};

const CMD_TIMEOUT: Duration = Duration::from_secs(3);
const OUTPUT_CAP: usize = 64 * 1024;
/// Unlocks kept on disk, and told in a status.
const KEPT: usize = 50;
const TOLD: usize = 5;
/// Longest name kept for who unlocked.
const MAX_FROM_CHARS: usize = 60;

/// One change of the file at a time.
static LOG: Mutex<()> = Mutex::new(());

fn log_file() -> PathBuf {
    hq_core::config::HqConfig::hq_dir().join("screen-unlocks.json")
}

fn run(argv: &[&str]) -> Option<String> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    crate::quota::run_capture(&argv, None, CMD_TIMEOUT, OUTPUT_CAP)
        .ok()
        .map(|c| c.stdout)
}

/// Seconds until an idle Mac sleeps by itself, from `pmset -g` and how long it has sat idle.
/// `None` when it will not (sleep is off, or something holds it awake) or the text does not say.
///
/// A Mac with its display on lists `powerd` as preventing sleep, and lets go when the display
/// goes dark, so there it sleeps once it has been idle for both timers.
fn sleeps_in(pmset: &str, idle: u64) -> Option<u64> {
    // `key   value (… prevented by a, b)`: the minutes and, when held, by whom.
    let setting = |key: &str| -> Option<(u64, Option<&str>)> {
        pmset.lines().find_map(|line| {
            let rest = line.trim_start().strip_prefix(key)?;
            let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
            let minutes = rest.split_whitespace().next()?.parse().ok()?;
            let holders = rest
                .split_once("prevented by ")
                .map(|(_, by)| by.trim_end_matches(')'));
            Some((minutes, holders))
        })
    };
    let (sleep, held_by) = setting("sleep")?;
    if sleep == 0 {
        return None;
    }
    let mut display_holds = false;
    for holder in held_by.into_iter().flat_map(|by| by.split(',')) {
        if holder.trim() != "powerd" {
            return None;
        }
        display_holds = true;
    }
    let mut after = sleep;
    if display_holds {
        let (display, display_held) = setting("displaysleep")?;
        // A display that never turns off never lets the Mac sleep.
        if display == 0 || display_held.is_some() {
            return None;
        }
        after = after.max(display);
    }
    Some(after.saturating_mul(60).saturating_sub(idle))
}

fn power() -> Option<Value> {
    let power = if cfg!(target_os = "macos") {
        parse_pmset_batt(&run(&["/usr/bin/pmset", "-g", "batt"])?)
    } else {
        power_from_sysfs(Path::new("/sys/class/power_supply"))
    };
    serde_json::to_value(power?).ok()
}

/// Adds this computer's power, its time to sleep and the latest unlocks to a `screen.status`
/// answer from `hq_screen`.
pub(crate) fn add_to_status(status: &mut Value) {
    let Some(fields) = status.as_object_mut() else {
        return;
    };
    // Only the screen crate and this file use it.
    let idle = fields.remove("idle_secs").and_then(|v| v.as_u64());
    // A Windows PC's screen is answered from the Windows side: these readings are the Linux
    // side's and would be of the wrong system.
    if fields.get("platform").and_then(Value::as_str) != Some("windows") {
        if let Some(power) = power() {
            fields.insert("power".into(), power);
        }
        if cfg!(target_os = "macos")
            && let Some(secs) =
                idle.and_then(|idle| sleeps_in(&run(&["/usr/bin/pmset", "-g"])?, idle))
        {
            fields.insert("sleeps_in_secs".into(), json!(secs));
        }
    }
    let latest = read(&log_file());
    if !latest.is_empty() {
        let told: Vec<&Value> = latest.iter().rev().take(TOLD).collect();
        fields.insert("unlocks".into(), json!(told));
    }
}

fn read(file: &Path) -> Vec<Value> {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The name of who asked, as it may be shown: one short line. HQ's own words when it sent none.
fn name_of(from: Option<&str>) -> String {
    let name: String = from
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_FROM_CHARS)
        .collect();
    match name.trim() {
        "" => "HQ".into(),
        name => name.to_string(),
    }
}

fn append(file: &Path, at: u64, from: Option<&str>, phone: Option<&str>) -> std::io::Result<()> {
    let _turn = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read(file);
    let mut entry = json!({ "at": at, "from": name_of(from) });
    if let Some(phone) = phone {
        entry["phone"] = json!(phone);
    }
    all.push(entry);
    let skip = all.len().saturating_sub(KEPT);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    hq_core::fs_atomic::write_atomic(file, &serde_json::to_vec(&all[skip..])?)
}

/// Records an unlock that opened a locked screen. `asked` is the request's parameters and
/// `answer` what came of it; a screen that was already open is not an unlock.
pub(crate) fn note_unlock(asked: &Value, answer: &Value) {
    if answer["was_locked"] != true {
        return;
    }
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let from = asked["from"].as_str();
    // The screen is already open: a record that cannot be written is said, not turned into a
    // failed unlock.
    if let Err(e) = append(&log_file(), at, from, asked["phone"].as_str()) {
        eprintln!("hq host: could not record that the screen was unlocked: {e}");
    } else {
        eprintln!("hq host: the screen was unlocked from {}", name_of(from));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pmset -g` as a laptop with its display on prints it.
    fn pmset(sleep: &str, display: &str) -> String {
        format!(
            "System-wide power settings:\nCurrently in use:\n standby              1\n \
             Sleep On Power Button 1\n disksleep            10\n sleep                {sleep}\n \
             hibernatemode        3\n displaysleep         {display}\n tcpkeepalive         1\n"
        )
    }

    #[test]
    fn an_idle_mac_sleeps_after_its_timer() {
        assert_eq!(sleeps_in(&pmset("10", "2"), 0), Some(600));
        assert_eq!(sleeps_in(&pmset("10", "2"), 540), Some(60));
        assert_eq!(sleeps_in(&pmset("1", "2"), 900), Some(0));
    }

    #[test]
    fn a_lit_display_holds_it_until_the_display_timer() {
        assert_eq!(
            sleeps_in(&pmset("1 (sleep prevented by powerd)", "5"), 60),
            Some(240)
        );
        assert_eq!(
            sleeps_in(&pmset("1 (sleep prevented by powerd)", "0"), 60),
            None
        );
        assert_eq!(
            sleeps_in(
                &pmset(
                    "1 (sleep prevented by powerd)",
                    "5 (display sleep prevented by caffeinate)"
                ),
                60
            ),
            None
        );
    }

    #[test]
    fn nothing_is_predicted_while_held_awake_or_with_sleep_off() {
        for sleep in [
            "0",
            "1 (sleep prevented by caffeinate)",
            "1 (sleep prevented by powerd, bluetoothd)",
        ] {
            assert_eq!(sleeps_in(&pmset(sleep, "2"), 30), None, "{sleep}");
        }
        assert_eq!(sleeps_in("no settings here", 30), None);
    }

    #[test]
    fn unlocks_are_kept_in_order_and_cut_at_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("unlocks.json");
        for at in 0..(KEPT as u64 + 3) {
            append(&file, at, Some("a phone"), None).unwrap();
        }
        let all = read(&file);
        assert_eq!(all.len(), KEPT);
        assert_eq!(all[0]["at"], 3);
        assert_eq!(all[KEPT - 1]["from"], "a phone");
        append(&file, 99, None, Some("127.0.0.1:5555")).unwrap();
        let last = read(&file).pop().unwrap();
        assert_eq!(
            last,
            json!({"at": 99, "from": "HQ", "phone": "127.0.0.1:5555"})
        );
    }

    #[test]
    fn a_name_is_one_short_line() {
        assert_eq!(name_of(Some("  ")), "HQ");
        assert_eq!(name_of(Some("my\nphone")), "myphone");
        assert_eq!(name_of(Some(&"x".repeat(200))).len(), MAX_FROM_CHARS);
    }

    #[test]
    fn a_status_loses_the_idle_reading_and_keeps_the_rest() {
        let mut status = json!({"platform": "windows", "idle_secs": 3, "locked": true});
        add_to_status(&mut status);
        assert_eq!(status["locked"], true);
        assert!(status.get("idle_secs").is_none() && status.get("power").is_none());
    }
}
