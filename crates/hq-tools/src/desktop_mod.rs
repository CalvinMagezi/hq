//! `desktop_mod`: HQ changes the owner's desktop window from chat, with a mod file.
//!
//! A mod is data only (theme, buttons that type a command, panels), checked by `hq-mods`. The
//! owner approves a `put` on a card that says in plain sentences what the file does, then shows the
//! whole file. The file is written on the owner's computer by its host (`desktop.mod_put`), which
//! checks it again and keeps the old one for Undo. `list`, `off`, `remove` and `undo` only take
//! something away or put back what the owner already had, so they ask nobody.
//!
//! The owner's yes is the call's: [`crate::owner_attestation`] sets the secret only after the owner
//! approved exactly this call, and `put` does nothing without it. A helper, a team or a connector
//! can never make one (`host_update::acting_for_another`). What `list` returns carries no label or
//! command from a file, so a file someone else dropped in the folder cannot talk to the model
//! through it. Design: `docs/DESKTOP_MODS.md`.

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, Host, blocking};
use crate::owner_attestation;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
#[cfg(test)]
use std::sync::Arc;

pub const TOOL: &str = "desktop_mod";

/// Arguments and the file on one card: a card that cut the file would not be a review.
pub const CARD_CHARS: usize = 12_000;
/// A mod is at most 32 KB (`hq_mods::MAX_BYTES`); one HQ writes for a card stays far under it.
const MAX_TEXT_CHARS: usize = 8_000;
const MAX_FIELD_CHARS: usize = 80;

pub const TAINT_NOTE: &str = "This chat has read outside text (a web page, a file or another agent), which someone else could have written. Read every button's command below: it is typed into your own terminal when you press it.";

/// Whether this call changes the window and so waits for the owner: only `put`.
pub fn changes_desktop(args: &Value) -> bool {
    arg_str(args, "action") == "put"
}

fn word(args: &Value, key: &str) -> String {
    arg_str(args, key).trim().to_string()
}

fn plain_word(s: &str, extra: &[char]) -> bool {
    !s.is_empty()
        && s.chars().count() <= MAX_FIELD_CHARS
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(&c))
}

/// Why a call may not be asked about or run at all, or `None`. Checked before any card is made, so
/// a refusal never costs the owner an approval, and again in the tool.
pub fn refusal(args: &Value) -> Option<String> {
    let action = arg_str(args, "action");
    match action.as_str() {
        "" | "list" | "put" | "off" | "remove" | "undo" => {}
        other => {
            return Some(format!(
                "unknown action '{other}': use list, put, off, remove or undo"
            ));
        }
    }
    if crate::host_update::acting_for_another(args) {
        return Some(
            "Only the owner's own chat can change their desktop, not a helper, a team or a connector."
                .into(),
        );
    }
    let host = word(args, "host");
    if !host.is_empty() && !plain_word(&host, &['-', '_', '.']) {
        return Some("host is the computer's name, as host_overview shows it.".into());
    }
    if matches!(action.as_str(), "" | "list") {
        return None;
    }
    if action == "put" {
        let text = arg_str(args, "text");
        if text.trim().is_empty() {
            return Some("Give the whole mod file as text.".into());
        }
        if text.chars().count() > MAX_TEXT_CHARS {
            return Some(format!(
                "That mod is over {MAX_TEXT_CHARS} characters. Make it smaller: the owner reads all of it on one card."
            ));
        }
        if let Err(problems) = hq_mods::parse(text.as_bytes()) {
            return Some(format!(
                "That is not a valid mod: {}. Fix it and ask again; the owner has not been asked.",
                problems
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        return None;
    }
    if !plain_word(&word(args, "id"), &['-']) {
        return Some("Give the mod's id, as list shows it.".into());
    }
    if action == "undo" && !plain_word(&word(args, "digest"), &[]) {
        return Some("Give the digest that put returned: undo works only on that version.".into());
    }
    None
}

/// What the owner reads on the approval card, built from the file itself and never from anything
/// the model says about it. `None` for a call that changes nothing.
pub fn describe(args: &Value) -> Option<String> {
    if !changes_desktop(args) {
        return None;
    }
    let text = arg_str(args, "text");
    let m = hq_mods::parse(text.as_bytes()).ok()?;
    let host = word(args, "host");
    let on = if host.is_empty() {
        "your computer's desktop window".to_string()
    } else {
        format!("the desktop window on {host}")
    };
    let effects = hq_mods::summary(&m)
        .into_iter()
        .map(|s| format!("- {s}"))
        .collect::<Vec<_>>()
        .join("\n");
    Some(format!(
        "This adds the mod \"{}\" ({}) to {on} and turns it on. If a mod with that name is already there, it is replaced, and Undo brings the old one back.\n\n\
         What it does, and nothing else:\n{effects}\n\n\
         A mod is data, not a program: it cannot run anything by itself. A button types its command into your own terminal only when you press it. \
         You can turn it off, or remove it, in the window at any time, and HQ can undo this from the chat.\n\n\
         The whole file is shown with this request.",
        m.name, m.id
    ))
}

fn brief(e: &AgentHostError) -> String {
    match e {
        AgentHostError::Unreachable { host, detail } => format!(
            "{host} did not answer: {detail}. Nothing was changed. Ask again when that computer is on."
        ),
        AgentHostError::Api { code, message } => format!("{code}: {message}"),
    }
}

fn host_error(host: &Host, e: &AgentHostError) -> anyhow::Error {
    match e {
        AgentHostError::Api { code, .. } if code == "unsupported" || code == "unknown_method" => {
            anyhow::anyhow!(
                "{} cannot take desktop mods yet: its host program is too old to know how. Update it with host_update, then ask again.",
                host.name()
            )
        }
        AgentHostError::Api { code, message } if code == "bad_mod" || code == "cannot_undo" => {
            anyhow::anyhow!("{message}")
        }
        _ => anyhow::anyhow!("{}", brief(e)),
    }
}

/// One call to the computer's host: its method and parameters in, its reply or an error in words.
type Ask<'a> = &'a dyn Fn(&str, Value) -> Result<Value>;

/// What `list` hands the model: ids and how each stands, never a name, label or command, so a file
/// someone else dropped in the folder cannot carry words to the model.
fn plain_list(reply: &Value) -> Value {
    let rows = reply["mods"].as_array().cloned().unwrap_or_default();
    let mods: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r["id"],
                "standing": r["standing"],
                "effects": r["summary"].as_array().map_or(0, Vec::len),
                "problems": r["problems"].as_array().map_or(0, Vec::len),
            })
        })
        .collect();
    json!({
        "mods": mods,
        "too_many": reply["too_many"],
        "standing_words": "on: applied. off: turned off by the owner. new: waiting for the owner to press Turn on. changed: waiting for the owner to look again. broken: not a mod.",
    })
}

fn put(ask: Ask, computer: &str, args: &Value) -> Result<Value> {
    let r = ask(
        "desktop.mod_put",
        json!({ "text": arg_str(args, "text"), "on": true }),
    )?;
    Ok(json!({
        "put": true,
        "id": r["id"],
        "digest": r["digest"],
        "replaced": r["replaced"],
        "tell_the_owner": format!(
            "The mod is on {computer}'s desktop and turned on. To take it back, say so: HQ undoes it with desktop_mod undo (id {}, digest {}).",
            r["id"].as_str().unwrap_or("?"), r["digest"].as_str().unwrap_or("?")
        ),
    }))
}

/// Runs one already-checked action against the host behind `ask`.
fn act(ask: Ask, computer: &str, action: &str, args: &Value) -> Result<Value> {
    match action {
        "put" => put(ask, computer, args),
        "off" => ask(
            "desktop.mod_set",
            json!({ "id": word(args, "id"), "on": false }),
        )
        .map(|r| json!({ "off": word(args, "id"), "now": plain_list(&r) })),
        "remove" => ask("desktop.mod_remove", json!({ "id": word(args, "id") })),
        "undo" => ask(
            "desktop.mod_undo",
            json!({ "id": word(args, "id"), "digest": word(args, "digest") }),
        ),
        _ => ask("desktop.mod_list", json!({})).map(|r| plain_list(&r)),
    }
}

pub struct DesktopModTool;

impl DesktopModTool {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DesktopModTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl HqTool for DesktopModTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Change how the owner's desktop window looks and what buttons it has, from chat, with a mod: one small JSON file (schema 1: id, name, optional theme with colors #RRGGBB and font_size, up to 12 actions that each have an id, label, optional key like \"cmd+shift+u\", folder under ~, and a `run` command typed into the owner's terminal when they press it, and up to 4 panels). It is data, so it cannot run anything by itself. `put` takes the whole file as `text`; the owner approves it once on a card that says in plain sentences what it does and shows the file, and HQ never writes one without that. A colors-only change is the safest first mod. It returns the digest: `undo` (id and digest) puts back the file that was there before, or removes a new mod. `off` turns a mod off and `remove` deletes it; neither asks. `list` shows each mod's id and how it stands. Name `host` when more than one computer is connected."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["list", "put", "off", "remove", "undo"], "default": "list" },
                "host": { "type": "string", "description": "The computer, as host_overview names it. Needed only when more than one is connected." },
                "text": { "type": "string", "description": "put: the whole mod file as JSON text." },
                "id": { "type": "string", "description": "off, remove, undo: the mod's id." },
                "digest": { "type": "string", "description": "undo: the digest put returned." }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    fn is_read_only(&self) -> bool {
        false
    }
    // A turn nobody is watching must not change the owner's window.
    fn requires_live_user_turn(&self) -> bool {
        true
    }
    async fn validate(&self, args: &Value) -> hq_core::types::ValidationResult {
        hq_core::types::ValidationResult::unless(refusal(args))
    }
    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        if !changes_desktop(args) {
            return None;
        }
        let host = word(args, "host");
        crate::host_ready::blocked_then(&host, crate::host_ready::Needs::Unlocked, |host| {
            let asked = host.desk_mod("desktop.mod_list", &json!({})).err();
            // A host too old to know how says so to any call, so a look finds out.
            asked
                .filter(crate::host_ready::too_old)
                .map(|e| host_error(host, &e).to_string())
        })
        .await
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(why) = refusal(&args) {
            bail!(why);
        }
        let action = match arg_str(&args, "action").as_str() {
            "" => "list".to_string(),
            other => other.to_string(),
        };
        owner_attestation::require_when(action == "put", &args)?;
        let named = word(&args, "host");
        let host = if named.is_empty() {
            blocking(crate::host_ready::only_reachable_host).await??
        } else {
            blocking(move || crate::agent_host::host(Some(&named))).await??
        };
        blocking(move || {
            let ask = |method: &str, params: Value| {
                host.desk_mod(method, &params)
                    .map_err(|e| host_error(&host, &e))
            };
            act(&ask, host.name(), &action, &args)
        })
        .await?
    }
}

#[cfg(test)]
mod tests;
