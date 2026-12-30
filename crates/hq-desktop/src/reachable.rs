//! Keeping this Mac reachable while the app is open, so a power cut does not leave it out of
//! reach. Two parts:
//!
//! - While the switch is on and the app runs, macOS is told not to sleep when idle
//!   (`caffeinate -i`): on mains always, on battery down to the level the person picked
//!   (`settings::REACH_FLOORS`), so it stays reachable over a phone's hotspot. No password. Closing the lid still sleeps it.
//! - Waking when the charger comes back is a system setting (`pmset`), so it takes the Mac's
//!   password once, typed into macOS's own dialog. The app never sees it.
//!
//! Below the floor the Mac sleeps as usual: a long cut must not drain it flat, because a Mac
//! that shut down waits at its login screen for someone to type the password.

use crate::words::word;
use anyhow::{Result, bail};
use hq_host::KeepAwake;
use serde::Serialize;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const PMSET: &str = "/usr/bin/pmset";
const CAFFEINATE: &str = "/usr/bin/caffeinate";
const OSASCRIPT: &str = "/usr/bin/osascript";
/// What AppleScript exits with when the person closes the password dialog.
const CANCELLED: &str = "(-128)";
/// How often the power source is looked at. Under the minute after which macOS naps an idle
/// Mac, so the hold is back before one that just woke sleeps again.
pub const LOOK_EVERY: Duration = Duration::from_secs(20);

/// The hold on idle sleep. It ends with this app, however the app ends (`-w`).
pub struct Keeper {
    hold: Mutex<KeepAwake>,
    closed: AtomicBool,
}

impl Keeper {
    pub fn new(app_pid: u32) -> Self {
        Self::with_command(
            [CAFFEINATE, "-i", "-w", &app_pid.to_string()]
                .map(String::from)
                .to_vec(),
        )
    }

    fn with_command(argv: Vec<String>) -> Self {
        Self {
            hold: Mutex::new(KeepAwake::new(argv)),
            closed: AtomicBool::new(false),
        }
    }

    /// Takes or lets go of the hold. True while it is held.
    pub fn set(&self, on: bool) -> bool {
        let mut hold = self.hold.lock().unwrap_or_else(|p| p.into_inner());
        hold.update(on && !self.closed.load(Ordering::SeqCst))
    }

    /// Lets go for good: the app is quitting, and a late look must not take it again.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.set(false);
    }

    pub fn held(&self) -> bool {
        self.hold.lock().unwrap_or_else(|p| p.into_inner()).held()
    }
}

/// Whether this Mac will wake when the charger comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Wake {
    /// It wakes on the charger and may sleep on battery.
    Ready,
    /// One of the two is not so, and the password would set it.
    NeedsSetup,
    /// This Mac has no wake-on-charger setting, and nothing else needs changing.
    NotOffered,
    /// The settings could not be read.
    Unknown,
}

/// `pmset -g batt`: whether idle sleep should be held off with the power as it is.
fn should_hold(batt: &str, floor: u8) -> bool {
    batt.contains("'AC Power'")
        || batt
            .split_whitespace()
            .find_map(|w| w.strip_suffix("%;")?.parse::<u8>().ok())
            .is_some_and(|percent| percent > floor)
}

/// Whether the battery is too low to be held awake, as the Mac stands. Blocking; reads only.
/// False when the power cannot be read.
pub fn battery_low(floor: u8) -> bool {
    pmset(&["-g", "batt"]).is_some_and(|batt| !should_hold(&batt, floor))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    /// False off macOS, where the app offers neither part.
    pub supported: bool,
    /// The person's switch.
    pub on: bool,
    /// Idle sleep is being held off right now.
    pub holding: bool,
    /// The battery is at or under the floor, so the Mac is let sleep.
    pub battery_low: bool,
    pub floor_percent: u8,
    pub wake: Wake,
}

/// `pmset -g cap`: whether this Mac has the `acwake` setting.
fn offers_acwake(cap: &str) -> bool {
    cap.lines().any(|l| l.trim() == "acwake")
}

/// The value of `key` on every line that names it, whatever the spacing.
fn values<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines().filter_map(move |line| {
        let mut words = line.split_whitespace();
        (words.next() == Some(key)).then(|| words.next()).flatten()
    })
}

/// Reads the three `pmset` answers: capabilities, the settings per power source, and what is in
/// force now (where `SleepDisabled` shows).
fn wake(cap: &str, custom: &str, live: &str) -> Wake {
    let offered = offers_acwake(cap);
    // Both power sources: the Mac is on battery at the moment the charger goes back in.
    let wakes = values(custom, "acwake").count() > 0 && values(custom, "acwake").all(|v| v == "1");
    let never_sleeps = values(live, "SleepDisabled").any(|v| v == "1");
    if never_sleeps || (offered && !wakes) {
        Wake::NeedsSetup
    } else if offered {
        Wake::Ready
    } else {
        Wake::NotOffered
    }
}

/// The AppleScript that asks for the password and applies the settings. Every part is fixed
/// text, so nothing from outside reaches the root shell.
fn setup_script(offers_acwake: bool) -> String {
    let wake = if offers_acwake { " acwake 1" } else { "" };
    let prompt = word("hub_wake_prompt")
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!(
        "do shell script \"{PMSET} -a{wake} disablesleep 0\" with prompt \"{prompt}\" with administrator privileges"
    )
}

fn pmset(args: &[&str]) -> Option<String> {
    let out = Command::new(PMSET).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The wake setting as it stands. Blocking; reads only.
pub fn read_wake() -> Wake {
    match (
        pmset(&["-g", "cap"]),
        pmset(&["-g", "custom"]),
        pmset(&["-g"]),
    ) {
        (Some(cap), Some(custom), Some(live)) => wake(&cap, &custom, &live),
        _ => Wake::Unknown,
    }
}

/// Shows macOS's password dialog and applies the settings. Blocking until the person answers.
/// The error is `cancelled` when they close the dialog.
pub fn set_up_wake() -> Result<()> {
    let offered = pmset(&["-g", "cap"]).is_some_and(|cap| offers_acwake(&cap));
    let out = Command::new(OSASCRIPT)
        .args(["-e", &setup_script(offered)])
        .output()?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    if said.contains(CANCELLED) {
        bail!("cancelled");
    }
    bail!("{}", said.trim());
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAP: &str =
        "Capabilities for AC Power:\n displaysleep\n sleep\n womp\n acwake\n lidwake\n";
    const NO_CAP: &str = "Capabilities for AC Power:\n displaysleep\n sleep\n lidwake\n";

    fn custom(battery: u8, ac: u8) -> String {
        format!(
            "Battery Power:\n sleep                1\n acwake               {battery}\nAC Power:\n sleep                1\n acwake               {ac}\n"
        )
    }

    const SLEEPS: &str =
        "System-wide power settings:\nCurrently in use:\n sleep                1\n";
    const NEVER: &str =
        "System-wide power settings:\n SleepDisabled\t\t1\nCurrently in use:\n sleep  1\n";

    #[test]
    fn ready_only_when_both_power_sources_wake_and_sleep_is_allowed() {
        assert_eq!(wake(CAP, &custom(1, 1), SLEEPS), Wake::Ready);
        assert_eq!(wake(CAP, &custom(0, 1), SLEEPS), Wake::NeedsSetup);
        assert_eq!(wake(CAP, &custom(1, 0), SLEEPS), Wake::NeedsSetup);
        assert_eq!(
            wake(CAP, "Battery Power:\n sleep 1\n", SLEEPS),
            Wake::NeedsSetup
        );
        assert_eq!(wake(CAP, &custom(1, 1), NEVER), Wake::NeedsSetup);
    }

    #[test]
    fn a_mac_without_the_setting_only_needs_sleep_back_on_battery() {
        let custom = "Battery Power:\n sleep 1\n";
        assert_eq!(wake(NO_CAP, custom, SLEEPS), Wake::NotOffered);
        assert_eq!(wake(NO_CAP, custom, NEVER), Wake::NeedsSetup);
    }

    #[test]
    fn the_password_step_changes_only_what_this_mac_has() {
        let with = setup_script(true);
        assert!(
            with.starts_with("do shell script \"/usr/bin/pmset -a acwake 1 disablesleep 0\" "),
            "{with}"
        );
        assert!(with.ends_with(" with administrator privileges"));
        let without = setup_script(false);
        assert!(
            without.contains("/usr/bin/pmset -a disablesleep 0\""),
            "{without}"
        );
        assert!(!without.contains("acwake"));
    }

    #[test]
    fn held_on_mains_and_on_battery_only_above_the_floor() {
        let batt = |from: &str, percent: u8| {
            format!(
                "Now drawing from '{from}'\n -InternalBattery-0 (id=1)\t{percent}%; discharging; 3:02 remaining present: true\n"
            )
        };
        assert!(should_hold(&batt("AC Power", 5), 30));
        assert!(
            should_hold("Now drawing from 'AC Power'\n", 30),
            "no battery at all"
        );
        assert!(should_hold(&batt("Battery Power", 31), 30));
        assert!(!should_hold(&batt("Battery Power", 30), 30));
        assert!(should_hold(&batt("Battery Power", 11), 10));
        assert!(!should_hold(&batt("Battery Power", 50), 50));
        assert!(
            !should_hold("Now drawing from 'Battery Power'\n", 10),
            "level unknown"
        );
    }

    #[test]
    fn a_closed_hold_is_not_taken_again() {
        let keeper = Keeper::with_command(vec!["sleep".into(), "30".into()]);
        assert!(keeper.set(true));
        keeper.close();
        assert!(!keeper.held());
        assert!(!keeper.set(true));
    }

    #[test]
    fn the_hold_is_taken_and_let_go() {
        let keeper = Keeper::with_command(vec!["sleep".into(), "30".into()]);
        assert!(!keeper.held());
        assert!(keeper.set(true));
        assert!(keeper.held());
        assert!(!keeper.set(false));
        assert!(!keeper.held());
    }
}
