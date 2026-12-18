//! Reading what `adb` and the phone say, and turning it into a few plain facts.
//!
//! Everything the phone prints is untrusted text. This module takes from it only what the host
//! decides with (is the phone listed, is it authorised, is the screen on and unlocked, which app is
//! in front) and never hands a line of it on as it came.

/// How `adb devices` lists one phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub serial: String,
    pub state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Authorised and answering.
    Ready,
    /// Plugged in, but the owner has not accepted "Allow USB debugging" for this computer.
    Unauthorized,
    /// Listed but not answering: a cable, a sleeping adb server or a crashed adbd.
    Offline,
    /// Anything else (`authorizing`, `no permissions`, `recovery`, `sideload`).
    Other,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Ready => "ready",
            State::Unauthorized => "unauthorized",
            State::Offline => "offline",
            State::Other => "not_usable",
        }
    }
}

pub use crate::phone_allow::serial_ok;

/// The phones in `adb devices -l` (or plain `adb devices`) output. A line that is not a phone, or
/// whose serial is not plain, is left out: it cannot become a `-s` argument.
pub fn devices(out: &str) -> Vec<Listed> {
    out.lines()
        .filter(|l| !l.starts_with("List of devices") && !l.starts_with('*'))
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let serial = words.next()?;
            let state = words.next()?;
            if !serial_ok(serial) {
                return None;
            }
            let state = match state {
                "device" => State::Ready,
                "unauthorized" => State::Unauthorized,
                "offline" => State::Offline,
                _ => State::Other,
            };
            Some(Listed {
                serial: serial.to_string(),
                state,
            })
        })
        .collect()
}

/// What the phone's screen is doing, from `dumpsys power` and `dumpsys window policy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// On and unlocked: the only state in which HQ acts.
    Open,
    /// Off, dozing or locked.
    Locked,
    /// The phone's answer did not say. Treated as locked: HQ does not guess.
    Unknown,
}

/// Decides from the two dumps. `power` has `mWakefulness=Awake|Asleep|Dozing`; `policy` has the
/// keyguard's own line `showing=true|false`.
pub fn screen(power: &str, policy: &str) -> Screen {
    let wake = power
        .lines()
        .find_map(|l| l.trim().strip_prefix("mWakefulness="))
        .map(str::trim);
    let keyguard = policy.lines().find_map(|l| match l.trim() {
        "showing=true" => Some(true),
        "showing=false" => Some(false),
        _ => None,
    });
    match (wake, keyguard) {
        (Some("Awake"), Some(false)) => Screen::Open,
        (Some("Awake"), Some(true)) => Screen::Locked,
        (Some("Asleep" | "Dozing"), _) => Screen::Locked,
        _ => Screen::Unknown,
    }
}

/// The package of the app in front, from `dumpsys window | grep mCurrentFocus` (or the resumed
/// activity line of `dumpsys activity activities`): the first line that names the focused window, and the `u0 <package>/` inside it. `None` when it cannot be read.
pub fn foreground(dump: &str) -> Option<String> {
    let line = dump.lines().find(|l| {
        let t = l.trim_start();
        t.starts_with("mCurrentFocus=")
            || t.starts_with("topResumedActivity=")
            || t.starts_with("mResumedActivity:")
    })?;
    let after = line.split(" u0 ").nth(1)?;
    let package = after.split('/').next()?.trim();
    let plain = !package.is_empty()
        && package.len() <= 120
        && package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
    plain.then(|| package.to_string())
}

/// Keeps a line of the phone's own text short and plain before it goes into a reply: printable
/// ASCII only, one line, cut at `max`.
pub fn plain_line(text: &str, max: usize) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .take(max)
        .collect()
}

/// Whether a failed adb call says the phone is no longer there. Only adb's own wording counts
/// (`error: device offline`, `error: device 'X' not found`, `error: closed`): the phone's text
/// about a package that is missing is a different failure.
pub fn says_device_gone(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    [
        "error: device offline",
        "error: device unauthorized",
        "error: no devices/emulators found",
        "error: closed",
        "error: protocol fault",
    ]
    .iter()
    .any(|m| t.contains(m))
        || (t.contains("error: device '") && t.contains("not found"))
}

/// Whether text from the phone reads as a failure even though the process exited cleanly (`pm`
/// prints an exception and some versions still exit 0).
pub fn says_failed(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    [
        "exception",
        "failure",
        "error:",
        "unknown permission",
        "not allowed",
        "securityexception",
    ]
    .iter()
    .any(|m| t.contains(m))
}

/// The one machine word that says why the phone refused: an exception class (`SecurityException`)
/// or an install code (`INSTALL_FAILED_VERSION_DOWNGRADE`). Nothing else the phone printed comes
/// back, so a line it was made to print cannot reach the model.
pub fn cause(text: &str) -> Option<String> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .find(|w| {
            w.len() <= 80
                && ((w.ends_with("Exception") && *w != "Exception")
                    || w.starts_with("INSTALL_FAILED_")
                    || w.starts_with("INSTALL_PARSE_FAILED_")
                    || w.starts_with("DELETE_FAILED_"))
        })
        .map(str::to_string)
}
