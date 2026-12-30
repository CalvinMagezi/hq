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

/// Whether the lock screen asks for nothing: the keyguard's own line in `dumpsys window policy`
/// says `secure=false`. A dump that does not say so is taken as asking for something.
pub fn lock_asks_nothing(policy: &str) -> bool {
    let mut said = policy
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("secure="))
        .peekable();
    said.peek().is_some() && said.all(|l| l == "secure=false")
}

/// The packages named by the focused window and the focused app, from
/// `dumpsys window | grep -E 'mCurrentFocus|mFocusedApp'`. Every line that names one gives its
/// `u0 <package>/`; a line that names none (`mCurrentFocus=null`, the notification shade) gives
/// nothing, and so does a line whose package is not plain. The caller refuses when the list is
/// empty or any package is denied.
pub fn foreground(dump: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in dump.lines() {
        let t = line.trim_start();
        if !(t.starts_with("mCurrentFocus=") || t.starts_with("mFocusedApp=")) {
            continue;
        }
        let package = t
            .split(" u0 ")
            .nth(1)
            .and_then(|after| after.split('/').next())
            .map(str::trim)
            .filter(|p| {
                !p.is_empty()
                    && p.len() <= 120
                    && p.chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
            });
        match package {
            Some(p) => found.push(p.to_string()),
            // A line that names a window or an app but not a package is one it cannot read: say so
            // by returning nothing at all rather than the part it could.
            None => return Vec::new(),
        }
    }
    found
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

/// Exception classes whose name may come back as a reason. Anything else the phone printed, such
/// as a class it made up, is left out: only these words and install codes ever reach the model.
const KNOWN_EXCEPTIONS: &[&str] = &[
    "SecurityException",
    "IllegalArgumentException",
    "IllegalStateException",
    "NullPointerException",
    "RemoteException",
    "UnsupportedOperationException",
    "NameNotFoundException",
];

/// The one machine word that says why the phone refused: a known exception class or an install
/// code (`INSTALL_FAILED_VERSION_DOWNGRADE`). Nothing else the phone printed comes back, so a line
/// it was made to print cannot reach the model.
pub fn cause(text: &str) -> Option<String> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .find_map(|w| {
            let last = w.rsplit('.').next().unwrap_or(w);
            if KNOWN_EXCEPTIONS.contains(&last) {
                return Some(last.to_string());
            }
            let code = ["INSTALL_FAILED_", "INSTALL_PARSE_FAILED_", "DELETE_FAILED_"]
                .iter()
                .any(|p| w.starts_with(p))
                && w.len() <= 60
                && w.chars().all(|c| c.is_ascii_uppercase() || c == '_');
            code.then(|| w.to_string())
        })
}
