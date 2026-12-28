//! The one list of what HQ may ask `adb` to do to the owner's phone. Portable (no unix calls), so
//! the chat side checks a request against the very same list before it ever asks the owner.
//!
//! Nothing here takes a command from the caller. An [`Op`] is a typed request ("grant this
//! permission to this app"), every name in it must be on a list below, and the words `adb` gets are
//! built from the list entry, never from the caller's text. `adb shell` hands its words to a shell on
//! the phone, so each value that does reach it is also held to a short, plain alphabet. Adding a
//! capability means adding an entry here, in one reviewed place, and a test for it.

use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// How long a phone session lasts. Fixed: no argument changes it.
pub const SESSION_SECS: u64 = 15 * 60;

/// A phone's id is letters, digits and `. : _ -` (a wireless phone is `192.0.2.7:5555`). It becomes
/// a `-s` argument, so nothing else passes.
pub fn serial_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '_' | '-'))
}

/// Apps HQ may grant to, give a role to, install and remove. The three packages HQ ships.
pub const OWN_PACKAGES: &[&str] = &[
    "online.agenthq.app",
    "online.agenthq.home",
    "online.agenthq.keys",
];

/// Runtime and special permissions `pm grant` may give one of those apps. Nothing about messages,
/// contacts, location, the microphone or the camera is here on purpose.
pub const PERMISSIONS: &[&str] = &[
    // Lets the app change system settings the owner turned on a mode for; the keystone of the ladder.
    "android.permission.WRITE_SECURE_SETTINGS",
    "android.permission.POST_NOTIFICATIONS",
    "android.permission.READ_CALENDAR",
];

/// App operations `appops set <app> <op> allow` may switch on.
pub const APP_OPS: &[&str] = &["GET_USAGE_STATS", "WRITE_SETTINGS"];

/// Roles an app may be made the holder of, by short name.
pub const ROLES: &[(&str, &str)] = &[
    ("home", "android.app.role.HOME"),
    ("assistant", "android.app.role.ASSISTANT"),
];

/// A setting HQ may change, its table, and what values it takes.
pub struct SettingRule {
    pub name: &'static str,
    pub table: &'static str,
    pub low: i64,
    pub high: i64,
    /// When set, only these values (inside `low..=high`).
    pub only: Option<&'static [i64]>,
}

/// Settings `settings put` may change. A mode's quiet hours and screen light, nothing that
/// installs, trusts or exposes anything (accessibility, adb itself, unknown sources, locks).
pub const SETTINGS: &[SettingRule] = &[
    SettingRule {
        name: "zen_mode",
        table: "global",
        low: 0,
        high: 3,
        only: None,
    },
    SettingRule {
        name: "screen_brightness",
        table: "system",
        low: 1,
        high: 255,
        only: None,
    },
    SettingRule {
        name: "screen_brightness_mode",
        table: "system",
        low: 0,
        high: 1,
        only: None,
    },
    SettingRule {
        name: "screen_off_timeout",
        table: "system",
        low: 15_000,
        // Five minutes at most: a longer timeout would keep an unlocked screen up well past a
        // session. The settings stay as set after the session ends; HQ does not undo them.
        high: 300_000,
        only: None,
    },
];

/// How big an APK `install` takes, in bytes.
pub const MAX_APK_BYTES: u64 = 200 * 1024 * 1024;

/// What an operation asks of the owner when it comes up in the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Covered by the one approval that opened the session.
    Change,
    /// Puts an app on the phone or takes one off. Asks again, every time.
    Install,
}

/// One typed request. `deny_unknown_fields`: a field this list does not know is a refusal, not a
/// field quietly ignored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    GrantPermission {
        package: String,
        permission: String,
    },
    AppOp {
        package: String,
        app_op: String,
    },
    AllowListener {
        package: String,
        /// The service's class name inside that package, such as `example.hq.notifs.Listener`.
        service: String,
    },
    AllowDnd {
        package: String,
    },
    SetRole {
        role: String,
        package: String,
    },
    PutSetting {
        name: String,
        value: i64,
    },
    Install {
        package: String,
        /// The SHA-256 of the file the owner approved, in hex. The file is checked against it.
        sha256: String,
    },
    Uninstall {
        package: String,
    },
    Screenshot {},
}

impl Op {
    pub fn class(&self) -> Class {
        match self {
            Op::Install { .. } | Op::Uninstall { .. } => Class::Install,
            _ => Class::Change,
        }
    }

    /// The list entry this names, as a fixed word for the audit line (`-` when it is not on the
    /// list or has none). A `&'static str` taken from the lists, so no caller text can reach it.
    pub fn entry(&self) -> &'static str {
        fn find(list: &[&'static str], v: &str) -> &'static str {
            list.iter().copied().find(|k| *k == v).unwrap_or("-")
        }
        match self {
            Op::GrantPermission { permission, .. } => find(PERMISSIONS, permission),
            Op::AppOp { app_op, .. } => find(APP_OPS, app_op),
            Op::AllowListener { package, .. }
            | Op::AllowDnd { package }
            | Op::Install { package, .. }
            | Op::Uninstall { package } => find(OWN_PACKAGES, package),
            Op::SetRole { role, .. } => ROLES
                .iter()
                .find(|(short, _)| short == role)
                .map_or("-", |(short, _)| short),
            Op::PutSetting { name, .. } => SETTINGS
                .iter()
                .find(|r| r.name == name)
                .map_or("-", |r| r.name),
            Op::Screenshot {} => "-",
        }
    }

    /// A short word for the audit line and the replies: what kind of thing this was, never its values.
    pub fn kind(&self) -> &'static str {
        match self {
            Op::GrantPermission { .. } => "grant_permission",
            Op::AppOp { .. } => "app_op",
            Op::AllowListener { .. } => "allow_listener",
            Op::AllowDnd { .. } => "allow_dnd",
            Op::SetRole { .. } => "set_role",
            Op::PutSetting { .. } => "put_setting",
            Op::Install { .. } => "install",
            Op::Uninstall { .. } => "uninstall",
            Op::Screenshot {} => "screenshot",
        }
    }
}

fn own_package(p: &str) -> Result<&'static str, String> {
    OWN_PACKAGES
        .iter()
        .copied()
        .find(|k| *k == p)
        .ok_or_else(|| {
            format!(
                "{p:?} is not one of the apps HQ may change on the phone ({})",
                OWN_PACKAGES.join(", ")
            )
        })
}

fn listed<'a>(what: &str, value: &str, list: &'a [&'a str]) -> Result<&'a str, String> {
    list.iter().copied().find(|k| *k == value).ok_or_else(|| {
        format!(
            "{value:?} is not a {what} HQ may set on the phone. It may use: {}",
            list.join(", ")
        )
    })
}

/// A class name inside an app: letters, digits, dots and underscores. No `$`: the phone's shell
/// would read it as a variable.
fn service_name(s: &str) -> Result<&str, String> {
    let ok = !s.is_empty()
        && s.len() <= 120
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains("..");
    if ok {
        Ok(s)
    } else {
        Err("service is a class name made of letters, digits, dots and underscores".into())
    }
}

/// The words to hand to `adb shell` for a change that runs on the phone (not install, uninstall or
/// screenshot, which have their own steps). Every word is from a list or already checked.
pub fn shell_words(op: &Op) -> Result<Vec<String>, String> {
    let s = |v: &str| v.to_string();
    Ok(match op {
        Op::GrantPermission {
            package,
            permission,
        } => vec![
            s("pm"),
            s("grant"),
            s(own_package(package)?),
            s(listed("permission", permission, PERMISSIONS)?),
        ],
        Op::AppOp { package, app_op } => vec![
            s("appops"),
            s("set"),
            s(own_package(package)?),
            s(listed("app operation", app_op, APP_OPS)?),
            s("allow"),
        ],
        Op::AllowListener { package, service } => vec![
            s("cmd"),
            s("notification"),
            s("allow_listener"),
            format!("{}/{}", own_package(package)?, service_name(service)?),
        ],
        Op::AllowDnd { package } => vec![
            s("cmd"),
            s("notification"),
            s("allow_dnd"),
            s(own_package(package)?),
        ],
        Op::SetRole { role, package } => {
            let full = ROLES
                .iter()
                .find(|(short, _)| short == role)
                .map(|(_, full)| *full)
                .ok_or_else(|| {
                    format!(
                        "{role:?} is not a role HQ may set. It may use: {}",
                        ROLES.iter().map(|r| r.0).collect::<Vec<_>>().join(", ")
                    )
                })?;
            vec![
                s("cmd"),
                s("role"),
                s("add-role-holder"),
                s("--user"),
                s("0"),
                s(full),
                s(own_package(package)?),
                s("0"),
            ]
        }
        Op::PutSetting { name, value } => {
            let rule = SETTINGS.iter().find(|r| r.name == name).ok_or_else(|| {
                format!(
                    "{name:?} is not a setting HQ may change. It may change: {}",
                    SETTINGS
                        .iter()
                        .map(|r| r.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
            let allowed = (rule.low..=rule.high).contains(value)
                && rule.only.is_none_or(|only| only.contains(value));
            if !allowed {
                return Err(format!(
                    "{name} takes a value from {} to {}{}",
                    rule.low,
                    rule.high,
                    rule.only
                        .map(|o| format!(", and only {o:?}"))
                        .unwrap_or_default()
                ));
            }
            vec![
                s("settings"),
                s("put"),
                s(rule.table),
                s(rule.name),
                value.to_string(),
            ]
        }
        Op::Install { .. } | Op::Uninstall { .. } | Op::Screenshot {} => {
            return Err("this operation has its own steps".into());
        }
    })
}

/// Checks everything about an install or uninstall that needs no phone: the package is on the list
/// and the digest is well formed.
pub fn check_package_op(op: &Op) -> Result<(), String> {
    match op {
        Op::Install { package, sha256 } => {
            own_package(package)?;
            let ok = sha256.len() == 64 && sha256.chars().all(|c| c.is_ascii_hexdigit());
            if ok {
                Ok(())
            } else {
                Err("sha256 is the 64 hex characters of the file the owner approved".into())
            }
        }
        Op::Uninstall { package } => own_package(package).map(|_| ()),
        _ => Ok(()),
    }
}

/// Where an app file waits to be installed: one fixed folder, one file per app, so a name never
/// comes from the caller.
pub fn apk_path(dir: &Path, package: &str) -> Result<PathBuf, String> {
    Ok(dir
        .join("apks")
        .join(format!("{}.apk", own_package(package)?)))
}

/// Whether the first word of a name in a denied app list matches the phone's current screen.
/// The words are the voice assistant's deny list (`ScreenContext.kt`): a test in this module
/// reads that file and fails when the two differ, so there is one list and not two.
pub const DENIED_WORDS: &[&str] = &[
    "bank",
    "wallet",
    "momo",
    "money",
    "pay",
    "finance",
    "bitwarden",
    "keepass",
    "lastpass",
    "1password",
    "agilebits",
    "dashlane",
    "authenticator",
    "proton.android.pass",
    // Banks, mobile money and money apps whose package names say none of the words above.
    "dfcu",
    "absa",
    "stanbic",
    "stanchart",
    "standardchartered",
    "centenary",
    "equity",
    "kcb",
    "pesa",
    "airtel",
    "mtn1app",
    "wendi",
    "nssf",
    "chipper",
    "eversend",
    "squareup",
    "cash",
    "transferwise",
    "revolut",
    "remitly",
    "sendwave",
    "robinhood",
    "binance",
    "coinbase",
    "kraken",
    "bybit",
    "kucoin",
    "metamask",
    "crypto",
    "invest",
    "loan",
    "credit",
    "oneauth",
    "okta",
    "authy",
    "duosecurity",
    "twofas",
    "aegis",
    "nordpass",
    "enpass",
    "roboform",
    "callpod",
    "samsungpass",
    "securefolder",
    "launcher",
    "systemui",
    "keyguard",
    "lockscreen",
];

/// Whether an app on the screen is one HQ never looks at: the deny list, and HQ's own apps (whose
/// screens show the owner's chat).
pub fn screen_denied(package: &str) -> bool {
    let p = package.to_ascii_lowercase();
    OWN_PACKAGES
        .iter()
        .any(|own| p == *own || p.starts_with(&format!("{own}.")))
        || DENIED_WORDS.iter().any(|w| p.contains(w))
}

/// The words of [`DENIED_WORDS`] that name parts of Android rather than somebody's secrets. A
/// screen HQ is driving has to pass through them.
const WAY_THROUGH: &[&str] = &["launcher", "systemui", "keyguard", "lockscreen"];

/// Whether HQ is kept out of an app while it drives the phone's screen: the money, password and
/// code words of the deny list, and HQ's own app and key store (where approvals and keys are).
pub fn drive_denied(package: &str) -> bool {
    let p = package.to_ascii_lowercase();
    ["online.agenthq.app", "online.agenthq.keys"]
        .iter()
        .any(|own| p == *own || p.starts_with(&format!("{own}.")))
        || DENIED_WORDS
            .iter()
            .filter(|w| !WAY_THROUGH.contains(w))
            .any(|w| p.contains(w))
}

/// The apps the owner added to the deny list themselves, one package a line.
const KEEP_OUT_FILE: &str = "keep_out";

/// Whether the owner told HQ, on this computer, to stay out of `package`.
pub fn owner_keeps_out(dir: &Path, package: &str) -> bool {
    std::fs::read_to_string(dir.join(KEEP_OUT_FILE))
        .is_ok_and(|list| list.lines().any(|l| l.trim().eq_ignore_ascii_case(package)))
}

/// Adds `package` to the owner's list. There is no remote way to take one off: that is done by
/// editing the file on the computer.
pub fn add_keep_out(dir: &Path, package: &str) -> std::io::Result<()> {
    use std::io::Write;
    if owner_keeps_out(dir, package) {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(KEEP_OUT_FILE))?;
    writeln!(file, "{package}")
}

/// Reads and checks one request the way the host will, without a phone: it parses as exactly one
/// typed operation, every name is on a list, every value is in range. The chat side runs this
/// before it makes an approval card, so the owner is never asked about a request that cannot run.
pub fn check(params: &Value) -> Result<Op, String> {
    let op: Op = serde_json::from_value(params.clone())
        .map_err(|e| format!("that is not an operation HQ may run on the phone: {e}"))?;
    match op {
        Op::Install { .. } | Op::Uninstall { .. } => check_package_op(&op)?,
        Op::Screenshot {} => {}
        _ => {
            shell_words(&op)?;
        }
    }
    Ok(op)
}
