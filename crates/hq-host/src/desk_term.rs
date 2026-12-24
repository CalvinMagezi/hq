//! `desktop.term`: the way HQ reaches the shells and agents in the desktop app's own terminals.
//!
//! The app keeps its terminals in a host of its own (`~/.hq/desktop/terminals`, see
//! `hq-desktop`'s `own_host`), apart from the host that runs HQ's helpers, so that host's
//! sandbox stays on and the owner's shells stay unsandboxed. HQ only ever talks to the machine's
//! own host, over the gate or a socket. This method is the one bridge between the two: it takes
//! `{method, params}`, runs that one call against the terminals' host and returns its answer, so
//! `host_agents`, `host_read` and `host_send` work on the owner's terminals unchanged, with the
//! same cards and the same taint marks as everywhere else.
//!
//! Only a short list of calls goes through. Looking (list, get, read, pending, wait) and typing
//! (text, keys, a prompt, an answer). Nothing here starts, ends, resumes or removes a pane: a
//! pane is the owner's shell, and HQ may talk into it, not make or close it. A lockdown on the
//! machine's host refuses the typing calls, because lockdown is the one stop that must hold for
//! every way of reaching an agent.
//!
//! Each typing call leaves a stamp (`~/.hq/desktop/driven/<pane>.json`), which `desktop.look`
//! turns into `hq_input_secs_ago` on that pane, so the owner (and HQ) can tell a terminal HQ has
//! been typing into from one it has not touched. The stamp holds a time and nothing else.

use crate::client::{Client, ClientError};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Calls that only look.
const LOOKS: [&str; 9] = [
    "agent.list",
    "agent.get",
    "agent.read",
    "agent.read_since",
    "agent.pending",
    "agent.wait",
    "agent.head",
    "agent.files",
    "agent.image",
];

/// Calls that put something into a pane.
const TYPES: [&str; 5] = [
    "agent.send_text",
    "agent.paste",
    "agent.prompt",
    "agent.send_keys",
    "agent.answer",
];

/// How long a stamp counts as "HQ has been in this terminal", in `desktop.look`.
pub(crate) const DRIVEN_FOR_SECS: i64 = 3600;

/// Where the app's own terminals' host keeps its socket.
pub fn terminals_dir() -> PathBuf {
    hq_core::config::desktop_terminals_dir()
}

/// Where the typing stamps are kept.
pub fn driven_dir() -> PathBuf {
    crate::desk::desktop_dir().join("driven")
}

/// A stamp file name for a pane: its id with anything unusual dropped, so a pane id can never
/// name a path outside the folder.
fn stamp_name(pane: &str) -> String {
    let clean: String = pane
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(80)
        .collect();
    format!("{clean}.json")
}

/// Records that HQ typed into `pane` at `now`. Best effort: a stamp that cannot be written never
/// stops the typing it describes.
pub(crate) fn stamp(dir: &Path, pane: &str, now: i64) {
    if pane.is_empty() || std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let _ = std::fs::write(dir.join(stamp_name(pane)), json!({ "at": now }).to_string());
}

/// When HQ last typed into `pane`, if the stamp is still recent at `now`.
pub(crate) fn driven_secs_ago(dir: &Path, pane: &str, now: i64) -> Option<i64> {
    let text = std::fs::read_to_string(dir.join(stamp_name(pane))).ok()?;
    let at = serde_json::from_str::<Value>(&text)
        .ok()?
        .get("at")?
        .as_i64()?;
    let ago = (now - at).max(0);
    (ago <= DRIVEN_FOR_SECS).then_some(ago)
}

/// The error codes a caller on the other end tells apart; any other code of the terminals' host
/// comes back as `desk_error` with its own code and words in the message.
fn static_code(code: &str) -> &'static str {
    match code {
        "agent_not_found" => "agent_not_found",
        "invalid_keys" => "invalid_keys",
        "not_blocked" => "not_blocked",
        "no_pending" => "no_pending",
        _ => "desk_error",
    }
}

/// Answers `desktop.term`.
pub(crate) fn call(params: &Value, now: i64) -> Result<Value, (&'static str, String)> {
    let method = params
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let inner = params.get("params").cloned().unwrap_or_else(|| json!({}));
    if !inner.is_object() {
        return Err(("bad_params", "`params` must be a JSON object".into()));
    }
    let typing = TYPES.contains(&method);
    if !typing && !LOOKS.contains(&method) {
        return Err((
            "desk_refused",
            format!(
                "{method:?} is not something HQ may do in the desktop app's terminals: it can \
                 look, and type into a pane, but not start, stop, resume or remove one"
            ),
        ));
    }
    if typing && let Some(lock) = crate::lockdown::read(&hq_core::config::native_host_dir()) {
        return Err((
            "locked_down",
            format!(
                "this computer is locked down ({}); nothing is typed into any terminal until it \
                 is unlocked there",
                lock.reason
            ),
        ));
    }
    let dir = terminals_dir();
    let mut client = Client::connect(&dir).map_err(|_| {
        (
            "desk_unreachable",
            "the desktop app's terminals are not running; open the app on that computer once"
                .to_string(),
        )
    })?;
    client.set_timeout(Some(std::time::Duration::from_secs(60)));
    let reply = client.call(method, inner.clone());
    // Stamp after a typing call that reached the pane, not before, so a refused one leaves none.
    if typing && reply.is_ok() {
        let pane = inner
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        stamp(&driven_dir(), pane, now);
    }
    reply.map_err(|e| match e {
        ClientError::Remote { code, message } => {
            let known = static_code(&code);
            if known == "desk_error" {
                (known, format!("{code}: {message}"))
            } else {
                (known, message)
            }
        }
        other => ("desk_unreachable", other.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_id_cannot_name_a_path() {
        assert_eq!(stamp_name("../../etc/passwd"), "etcpasswd.json");
        assert_eq!(stamp_name("t-3_a"), "t-3_a.json");
    }

    #[test]
    fn a_stamp_is_read_back_until_it_is_old() {
        let dir = tempfile::tempdir().unwrap();
        stamp(dir.path(), "t1", 1_000);
        assert_eq!(driven_secs_ago(dir.path(), "t1", 1_090), Some(90));
        assert_eq!(
            driven_secs_ago(dir.path(), "t1", 1_000 + DRIVEN_FOR_SECS + 1),
            None
        );
        assert_eq!(driven_secs_ago(dir.path(), "t2", 1_090), None);
    }

    #[test]
    fn starting_and_ending_panes_are_refused_before_anything_is_connected() {
        for m in [
            "agent.spawn",
            "agent.kill",
            "agent.remove",
            "agent.resume",
            "host.exec",
            "host.terminal_open",
        ] {
            let err = call(&json!({"method": m, "params": {}}), 0).unwrap_err();
            assert_eq!(err.0, "desk_refused", "{m}");
        }
    }

    #[test]
    fn params_must_be_an_object() {
        let err = call(&json!({"method": "agent.list", "params": [1]}), 0).unwrap_err();
        assert_eq!(err.0, "bad_params");
    }
}
