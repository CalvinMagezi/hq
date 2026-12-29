//! `phone_adb`: HQ, running on a computer the owner connected, changes a few named things on the
//! owner's plugged-in phone through `adb` (rung 3 of the phone control ladder).
//!
//! The model never gets a shell. It names a typed operation (`grant_permission`, `set_role`,
//! `put_setting`, ...), the host checks it against one list (`hq_host::phone_allow`, the same list this
//! file checks before it makes a card) and builds the `adb` words itself from that list.
//!
//! What asks the owner:
//! - `start` asks once, on a card that says what HQ may do for the next 15 minutes and what it may
//!   not. The session ends by itself after 15 minutes, when the phone locks or is unplugged, and
//!   when the owner presses Stop everything (`end_phone_sessions`).
//! - `install` and `uninstall` always ask again, with the file's fingerprint on the card.
//! - Everything else on the list runs inside the session without asking, because the card said so.
//!
//! The owner's yes is the call's: [`crate::owner_attestation`] sets the secret only after the owner
//! approved exactly this call, and `start`, `install` and `uninstall` do nothing without it. A helper,
//! a team or a connector can never use this tool (`host_update::acting_for_another`). Nothing the
//! phone prints comes back except a machine reason code, and a screenshot comes back as a path on
//! the computer, never as pixels.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_host::phone_allow as list;
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, Host, blocking};
use crate::owner_attestation;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "phone_adb";

pub const TAINT_NOTE: &str = "This chat has read outside text (a web page, a file or another agent), which someone else could have written. Check that this is what you asked for: it changes your phone.";

const ACTIONS: [&str; 12] = [
    "status",
    "start",
    "stop",
    "grant_permission",
    "app_op",
    "allow_listener",
    "allow_dnd",
    "set_role",
    "put_setting",
    "install",
    "uninstall",
    "screenshot",
];

/// Said when a call asks for something outside this tool's list, so the job goes another way.
const OTHER_ROUTE: &str = "For anything else on a phone, tap it on the screen with computer_screen (phone = its serial), or run the adb command with host_run, which the owner approves.";

/// Seconds a session lasts, as the card says it (the host's own constant is the truth).
const SESSION_MINUTES: u64 = list::SESSION_SECS / 60;

/// Whether this call waits for the owner: opening a session, and anything that puts an app on the
/// phone or takes one off.
pub fn changes_phone(args: &Value) -> bool {
    matches!(
        arg_str(args, "action").as_str(),
        "start" | "install" | "uninstall"
    )
}

/// Whether a chat that has read untrusted text must ask the owner before this call: every action
/// but looking and stopping.
pub fn tainted_asks(args: &Value) -> bool {
    !matches!(arg_str(args, "action").as_str(), "" | "status" | "stop")
}

fn word(args: &Value, key: &str) -> String {
    arg_str(args, key).trim().to_string()
}

fn plain(s: &str, extra: &[char]) -> bool {
    !s.is_empty()
        && s.chars().count() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(&c))
}

/// The host's request for an operation action, with only the fields that action takes.
fn op_params(action: &str, args: &Value) -> Value {
    let w = |k: &str| word(args, k);
    match action {
        "grant_permission" => {
            json!({"op": action, "package": w("package"), "permission": w("permission")})
        }
        "app_op" => json!({"op": action, "package": w("package"), "app_op": w("operation")}),
        "allow_listener" => json!({"op": action, "package": w("package"), "service": w("service")}),
        "allow_dnd" | "uninstall" => json!({"op": action, "package": w("package")}),
        "set_role" => json!({"op": action, "role": w("role"), "package": w("package")}),
        "put_setting" => json!({"op": action, "name": w("name"), "value": args.get("value")}),
        "install" => json!({"op": action, "package": w("package"), "sha256": w("sha256")}),
        _ => json!({"op": action}),
    }
}

/// Why a call may not be asked about or run at all, or `None`. Checked before any card is made, so
/// a refusal never costs the owner an approval, and again in the tool.
pub fn refusal(args: &Value) -> Option<String> {
    let action = match arg_str(args, "action").as_str() {
        "" => "status".to_string(),
        a => a.to_string(),
    };
    if !ACTIONS.contains(&action.as_str()) {
        return Some(format!(
            "unknown action '{action}': use {}. {OTHER_ROUTE}",
            ACTIONS.join(", ")
        ));
    }
    if crate::host_update::acting_for_another(args) {
        return Some(
            "Only the owner's own chat can work on their phone, not a helper, a team or a connector."
                .into(),
        );
    }
    let host = word(args, "host");
    if !host.is_empty() && !plain(&host, &['-', '_', '.']) {
        return Some("host is the computer's name, as host_overview shows it.".into());
    }
    let serial = word(args, "serial");
    if !serial.is_empty() && !list::serial_ok(&serial) {
        return Some("serial is a phone's id as status lists it.".into());
    }
    if matches!(action.as_str(), "status" | "start" | "stop") {
        return None;
    }
    if action == "put_setting" && args.get("value").and_then(Value::as_i64).is_none() {
        return Some("put_setting takes `value` as a whole number.".into());
    }
    list::check(&op_params(&action, args))
        .err()
        .map(|why| format!("{why}. {OTHER_ROUTE}"))
}

fn bullets(items: &[&str]) -> String {
    items
        .iter()
        .map(|i| format!("- {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn on_computer(args: &Value) -> String {
    let host = word(args, "host");
    if host.is_empty() {
        "your computer".to_string()
    } else {
        host
    }
}

/// What the owner reads on the approval card, built from the arguments and never from anything the
/// model says about them. `None` for a call that asks nobody.
pub fn describe(args: &Value) -> Option<String> {
    let on = on_computer(args);
    match arg_str(args, "action").as_str() {
        "start" => {
            let which = match word(args, "serial") {
                s if s.is_empty() => "the phone plugged into it".to_string(),
                s => format!("the phone {s}"),
            };
            let settings: Vec<&str> = list::SETTINGS.iter().map(|s| s.name).collect();
            let roles: Vec<&str> = list::ROLES.iter().map(|r| r.0).collect();
            Some(format!(
                "This lets HQ work on {which} from {on}, through USB debugging, for up to {SESSION_MINUTES} minutes.\n\n\
                 In that time HQ may, and only may:\n\
                 - give these permissions to HQ's own apps ({apps}):\n{perms}\n\
                 - switch on these app operations for them: {ops}\n\
                 - let one of them read notifications or change Do Not Disturb, by the phone's own switch for it\n\
                 - make one of them the phone's {roles} app\n\
                 - change these settings, within safe ranges: {settings}\n\
                 - take a screenshot into a folder on {on}. It is never shown to HQ, and never taken of a bank, wallet, password manager, lock screen, launcher or HQ itself.\n\n\
                 The permission to change secure settings stays on HQ's app after the session, until you take it back (`adb shell pm revoke online.agenthq.app android.permission.WRITE_SECURE_SETTINGS`), and settings HQ changes stay changed.\n\n\
                 HQ cannot run any other command. It cannot install or remove an app without asking you again. \
                 It stops by itself after {SESSION_MINUTES} minutes, as soon as the phone locks or is unplugged, and when you press Stop everything. \
                 The phone must already have accepted USB debugging from this computer.",
                apps = list::OWN_PACKAGES.join(", "),
                perms = bullets(
                    &list::PERMISSIONS
                        .iter()
                        .map(|p| p.trim_start_matches("android.permission."))
                        .collect::<Vec<_>>()
                ),
                ops = list::APP_OPS.join(", "),
                roles = roles.join(" or "),
                settings = settings.join(", "),
            ))
        }
        "install" => {
            let package = word(args, "package");
            let sha = word(args, "sha256").to_ascii_lowercase();
            Some(format!(
                "This installs HQ's app {package} on your phone from the file {package}.apk in HQ's phone folder on {on}.\n\n\
                 The file must have this fingerprint (SHA-256), and nothing is installed if it differs:\n{sha}\n\n\
                 Compare it with the SHA-256 published with the release you meant: HQ does not check who signed the file. Starting a phone session did not cover this: installing always asks."
            ))
        }
        "uninstall" => Some(format!(
            "This removes HQ's app {} from your phone, with its data. Starting a phone session did not cover this: removing always asks.",
            word(args, "package")
        )),
        _ => None,
    }
}

fn host_error(host: &Host, e: &AgentHostError) -> anyhow::Error {
    match e {
        AgentHostError::Unreachable { host, detail } => anyhow::anyhow!(
            "{host} did not answer: {detail}. Nothing was changed on the phone. Ask again when that computer is on."
        ),
        AgentHostError::Api { code, .. } if code == "unsupported" || code == "unknown_method" => {
            anyhow::anyhow!(
                "{} cannot reach a phone yet: its host program is too old to know how. Update it with host_update, then ask again.",
                host.name()
            )
        }
        // The host's own words: written there, never from what the phone printed.
        AgentHostError::Api { message, .. } => anyhow::anyhow!("{message}"),
    }
}

/// Why no phone plugged into the computer could take the call, from what `phone.status` says.
fn no_phone(status: &Value, serial: &str) -> Option<String> {
    let ready = status["phones"].as_array()?.iter().any(|p| {
        p["state"] == "ready" && (serial.is_empty() || p["serial"].as_str() == Some(serial))
    });
    // The host's own words for how the phones stand (`describe` there), never the phone's.
    let words = status["in_words"].as_str().unwrap_or_default();
    (!ready).then(|| {
        let words = format!("No phone there is ready for this. {words}");
        format!(
            "{} device_state with host \"all\" and groups [\"attached\"] shows which computer has one.",
            words.trim_end()
        )
    })
}

/// One call to the computer's host: its method and parameters in, its reply or an error in words.
type Ask<'a> = &'a dyn Fn(&str, Value) -> Result<Value>;

/// Runs one already-checked action against the host behind `ask`.
fn act(ask: Ask, action: &str, args: &Value) -> Result<Value> {
    match action {
        "status" => ask("phone.status", json!({})),
        "stop" => ask("phone.stop", json!({})),
        "start" => {
            let serial = word(args, "serial");
            let params = if serial.is_empty() {
                json!({})
            } else {
                json!({ "serial": serial })
            };
            let mut reply = ask("phone.start", params)?;
            reply["next"] = json!(
                "The session is open. Ask for operations by name; it ends by itself, and the owner can stop it any time."
            );
            Ok(reply)
        }
        "screenshot" => {
            let mut reply = ask("phone.run", op_params(action, args))?;
            reply["next"] = json!(
                "The picture stays on that computer. To see the screen yourself, use computer_screen look with this phone."
            );
            Ok(reply)
        }
        _ => ask("phone.run", op_params(action, args)),
    }
}

/// Ends the phone session on every connected computer that has one. For the owner's Stop
/// everything, which counts what it ended and names what it could not reach. A computer that does
/// not answer is not named: a session there ends by itself within [`SESSION_MINUTES`] minutes, and
/// naming every computer that is off would make the report noise.
pub fn end_phone_sessions() -> (usize, Vec<String>) {
    let (mut ended, mut failed) = (0, Vec::new());
    let Ok(hosts) = crate::agent_host::all_hosts() else {
        return (0, failed);
    };
    for host in hosts {
        match host.phone("phone.stop", &json!({})) {
            Ok(v) if v["was_open"] == true => ended += 1,
            Ok(_) => {}
            Err(AgentHostError::Unreachable { .. }) => {}
            Err(AgentHostError::Api { code, .. })
                if code == "unsupported"
                    || code == "unknown_method"
                    // A test binary is never allowed to reach a real machine's host.
                    || code == "test_isolation" => {}
            Err(AgentHostError::Api { message, .. }) => {
                failed.push(format!(
                    "the phone session on {} was not ended ({message})",
                    host.name()
                ));
            }
        }
    }
    (ended, failed)
}

pub struct PhoneAdbTool;

impl PhoneAdbTool {
    pub fn new() -> Self {
        Self
    }
}

impl Default for PhoneAdbTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl HqTool for PhoneAdbTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Change a few named things on the owner's plugged-in Android phone through adb from a connected computer. No shell. `start` opens a 15 minute session (the owner approves once on a card); it ends when the phone locks or unplugs. Then: grant_permission, app_op, allow_listener, allow_dnd, set_role, put_setting, screenshot (saved on the computer, never shown to you); install and uninstall ask again each time. Only HQ's own apps and a short list of settings. `status` lists phones. Name `host` when more than one computer is connected."
    }
    fn search_hint(&self) -> Option<&str> {
        Some(
            "Set HQ's own app up on a USB phone through adb: permissions, settings, install. \
             default home launcher assistant brightness do not disturb stay awake usb debugging",
        )
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ACTIONS, "default": "status" },
                "host": { "type": "string", "description": "The computer, as host_overview names it. Needed only when more than one is connected." },
                "serial": { "type": "string", "description": "start: the phone's id, only when more than one is plugged in." },
                "package": { "type": "string", "description": "The app: online.agenthq.app, .home or .keys." },
                "permission": { "type": "string", "description": "grant_permission: a permission on the list, such as android.permission.WRITE_SECURE_SETTINGS." },
                "operation": { "type": "string", "description": "app_op: GET_USAGE_STATS or WRITE_SETTINGS." },
                "service": { "type": "string", "description": "allow_listener: the notification service's class name inside the package." },
                "role": { "type": "string", "description": "set_role: home or assistant." },
                "name": { "type": "string", "description": "put_setting: zen_mode, screen_brightness, screen_brightness_mode, screen_off_timeout or stay_on_while_plugged_in." },
                "value": { "type": "integer", "description": "put_setting: a whole number in the setting's range." },
                "sha256": { "type": "string", "description": "install: the 64 hex characters of the file the owner approved." }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    fn is_read_only(&self) -> bool {
        false
    }
    // A turn nobody is watching must not touch the owner's phone.
    fn requires_live_user_turn(&self) -> bool {
        true
    }
    async fn validate(&self, args: &Value) -> hq_core::types::ValidationResult {
        hq_core::types::ValidationResult::unless(refusal(args))
    }
    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        if !changes_phone(args) {
            return None;
        }
        let (host, serial) = (word(args, "host"), word(args, "serial"));
        crate::host_ready::blocked_then(&host, crate::host_ready::Needs::Unlocked, move |host| {
            match host.phone("phone.status", &json!({})) {
                Ok(status) => no_phone(&status, &serial),
                Err(e) => Some(host_error(host, &e).to_string()),
            }
        })
        .await
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(why) = refusal(&args) {
            bail!(why);
        }
        let action = match arg_str(&args, "action").as_str() {
            "" => "status".to_string(),
            other => other.to_string(),
        };
        // Governance marks every call from the owner's own chat. A caller that never passed it (the
        // MCP gateway) may look and stop, and nothing else.
        owner_attestation::require_when(!matches!(action.as_str(), "status" | "stop"), &args)?;
        let named = word(&args, "host");
        let host = if named.is_empty() {
            blocking(crate::host_ready::only_reachable_host).await??
        } else {
            blocking(move || crate::agent_host::host(Some(&named))).await??
        };
        blocking(move || {
            let ask = |method: &str, params: Value| {
                host.phone(method, &params)
                    .map_err(|e| host_error(&host, &e))
            };
            act(&ask, &action, &args)
        })
        .await?
    }
}

#[cfg(test)]
mod tests;
