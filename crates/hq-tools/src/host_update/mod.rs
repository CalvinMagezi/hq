//! `host_update`: HQ asks another computer's host to update its own `hq` build, from chat.
//!
//! The host pulls the release itself (signed channel pointer, signed manifest, SHA-256, a staged
//! `--version` check), keeps the old build, replaces its own file and exits for its service manager
//! to start the new one. HQ only signals "update now" and follows. Design, limits and what is
//! checked: "Updating a host from chat" in `docs/AGENT_HOST.md`.
//!
//! `check` and `status` read. An `apply` in the owner's chat needs no card ([`needs_no_card`]): it
//! only moves the host forward to the release its own channel offers, starts nothing while a helper
//! or a command runs there, and the host puts the old build back when the new one fails. With
//! `force`, which cuts helpers off, it waits for an approval card that names the computer and the
//! change. A turn with nobody to ask (Drive, a watch, a follow-up) never runs it. Either way the
//! governance layer sets [`MARKER_ARG`] to the call's argument digest, and `apply` does nothing
//! without it. Native sessions drop every `_hq_*` key a model sent and the MCP gateway drops every
//! `_hq_native_*` key a caller sent, so neither can forge it. HQ also does this by itself, with no
//! model involved: [`keep`].

mod follow;
pub mod keep;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, Host, UpdateOp, blocking};
pub use follow::{Outcome, Timing};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "host_update";
/// Set by the governance layer after the owner approved exactly this call; never by a caller.
pub const MARKER_ARG: &str = "_hq_native_host_update";
const MAX_FIELD_CHARS: usize = 80;

/// Whether this call changes a computer: only `apply` does.
pub fn changes_computer(args: &Value) -> bool {
    arg_str(args, "action") == "apply"
}

fn word(args: &Value, key: &str) -> String {
    arg_str(args, key).trim().to_string()
}

/// A host name or a version, one short plain word: nothing that could hide anything on a card.
fn plain_word(s: &str, extra: &[char]) -> bool {
    !s.is_empty()
        && s.chars().count() <= MAX_FIELD_CHARS
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(&c))
}

fn forced(args: &Value) -> bool {
    args.get("force").and_then(Value::as_bool).unwrap_or(false)
}

/// Whether the call was made on behalf of someone else: a helper, a connector, the handoff key or
/// a team all act for another party, and none of them may change a computer, whatever a marker
/// says.
pub(crate) fn acting_for_another(args: &Value) -> bool {
    let others = [
        crate::harness_session::FROM_SESSION_ARG,
        crate::harness_session::CALLER_SESSION_ARG,
        crate::harness_session::CONNECTOR_ARG,
        crate::harness_session::HANDOFF_SCOPE_ARG,
        crate::harness_session::TASKS_SCOPE_ARG,
        "team",
    ];
    others.iter().any(|k| {
        args.get(*k)
            .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.trim().is_empty()))
    })
}

/// Why an `apply` may not be asked about at all, or `None` when the owner may be asked. Checked
/// before any card is made and again in the tool, so a refusal never costs the owner an approval.
pub fn refusal(args: &Value) -> Option<String> {
    match arg_str(args, "action").as_str() {
        "" | "check" | "status" => return None,
        "apply" => {}
        other => {
            return Some(format!(
                "unknown action '{other}': use check, status or apply"
            ));
        }
    }
    if let Some(v) = args.get("force").filter(|v| !v.is_null())
        && !v.is_boolean()
    {
        return Some("force is true or false.".into());
    }
    if acting_for_another(args) {
        return Some(
            "Only the owner's own chat can update a computer, not a helper, a team or a connector."
                .into(),
        );
    }
    if !plain_word(&word(args, "host"), &['-', '_', '.']) {
        return Some("Name the computer to update (host), as `host_update` check shows it.".into());
    }
    for key in ["from", "to"] {
        if !plain_word(&word(args, key), &['-', '_', '.', '+']) {
            return Some(format!(
                "Give {key}: the version, as `host_update` check shows it (from is what the host runs now, to is what it would run). The owner approves that exact change."
            ));
        }
    }
    if word(args, "from") == word(args, "to") {
        return Some("from and to are the same version: there is nothing to update.".into());
    }
    None
}

/// Whether HQ may keep the owner's other computers up to date without asking.
pub fn keeps_others_current() -> bool {
    hq_core::config::HqConfig::load_cached().is_ok_and(|c| c.agent_host.update.keep_others_current)
}

/// Whether this `apply` runs with no card in the owner's own chat: it interrupts nothing there and
/// the host can put it back, so it is not the owner's to decide each time. `on` is the setting.
pub fn needs_no_card(args: &Value, on: bool) -> bool {
    on && changes_computer(args) && !forced(args) && refusal(args).is_none()
}

/// Whether governance let exactly this call through: the marker it sets carries the digest of
/// the arguments it saw.
pub fn authorised(args: &Value) -> bool {
    args.get(MARKER_ARG)
        .and_then(Value::as_str)
        .is_some_and(|m| m == hq_core::approval_key::args_digest(args))
}

/// The card's account of what an update does, built from the arguments, never from anything the
/// model says about itself. `None` for a call that changes nothing.
pub fn describe(args: &Value) -> Option<String> {
    if !changes_computer(args) {
        return None;
    }
    let (host, from, to) = (word(args, "host"), word(args, "from"), word(args, "to"));
    let helpers = if forced(args) {
        "You said to go ahead although helpers are working: any that are will be stopped by the restart, and HQ resumes them once the host is back."
    } else {
        "It does not start if a helper on that computer is working or waiting for an answer."
    };
    Some(format!(
        "This updates the HQ host on {host} from {from} to {to}.\n\n\
         The host downloads the release itself from HQ's signed release channel and checks its signature and SHA-256 before it uses it. \
         It keeps its current build as a backup, replaces its own program file and restarts through its service manager. \
         {helpers}\n\n\
         If the new build does not start, or HQ cannot confirm it within a few minutes, the host puts the old build back by itself. \
         Only that host's program file changes: other copies of hq on that computer (the app, the bridge, the daemon) are not touched. \
         HQ tells you in the chat inbox how it ended."
    ))
}

fn brief(e: &AgentHostError) -> String {
    match e {
        AgentHostError::Unreachable { host, detail } => format!("{host} did not answer: {detail}"),
        AgentHostError::Api { code, message } => format!("{code}: {message}"),
    }
}

fn host_error(host: &Host, e: &AgentHostError) -> anyhow::Error {
    match e {
        AgentHostError::Api { code, .. } if code == "unsupported" || code == "unknown_method" => {
            anyhow::anyhow!(
                "{} cannot update itself yet: its host program is too old to know how. Install a release build with host updates there once (install.sh), and it can be updated from chat from then on.",
                host.name()
            )
        }
        // `check` turns this into a next step; here it is an error with the host's own reason.
        AgentHostError::Api { code, message } if code == "update_unavailable" => {
            anyhow::anyhow!(
                "{} cannot update itself: {message}. Run host_update with action check: it names the one command HQ can run there (the owner approves it on a card) to move that host to a release build.",
                host.name()
            )
        }
        _ => anyhow::anyhow!("{}", brief(e)),
    }
}

fn host_call(host: &Host, op: UpdateOp, params: &Value) -> Result<Value> {
    host.update_call(op, params)
        .map_err(|e| host_error(host, &e))
}

/// A path that is safe to put on a command line unquoted: no space, quote or shell character.
fn plain_path(p: &str) -> bool {
    p.starts_with('/')
        && p.len() <= 300
        && p.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c))
}

/// The one command that moves a host that cannot update itself (a source build with no release
/// key, say) onto a release build: the signed installer, over the file it runs from, then a
/// restart through its service manager. HQ never runs it by itself: it goes to `host_run`, whose
/// card shows the full command, the folder and the computer, and the owner approves exactly it.
/// `None` when the host's file is not a plain `.../hq` path, or no restart is known: then HQ says
/// what is left to do instead.
fn install_command(host: &str, off: &Value, channel: &str) -> Option<Value> {
    let exe = off["exe"].as_str()?;
    let dir = exe.strip_suffix("/hq").filter(|d| !d.is_empty())?;
    if !plain_path(exe) || !plain_path(dir) {
        return None;
    }
    // Detached, so the answer to this command is not lost with the host it restarts. A host that
    // can reload keeps its terminals, whoever started it; the launchd label is the one
    // `hq host install` writes.
    let reloads = off["reload"].as_bool().unwrap_or(false);
    let launchd = off["service_managed"].as_bool().unwrap_or(false) && exe.starts_with("/Users/");
    let kickstart = "launchctl kickstart -k gui/$(id -u)/com.hq.host";
    let again = match (reloads, launchd) {
        (true, true) => Some(format!("{exe} host reload || {kickstart}")),
        (true, false) => Some(format!("{exe} host reload")),
        (false, true) => Some(kickstart.to_string()),
        (false, false) => None,
    };
    let restart = again
        .map(|c| format!(" && {{ (sleep 2; {c}) >/dev/null 2>&1 & }}"))
        .unwrap_or_default();
    let script = format!(
        "curl -fsSL https://agent-hq.online/install.sh | bash -s -- --channel {channel} --prefix {dir} --no-web{restart}"
    );
    Some(json!({
        "host": host,
        "cwd": dir,
        "argv": ["sh", "-c", script],
        "timeout_secs": 300,
        "restarts_the_host": !restart.is_empty(),
    }))
}

/// What HQ tells the owner when a host cannot update itself: why, and the next step HQ can take
/// (never "run these commands yourself").
fn cannot_update_itself(host: &Host, why: &str, off: Option<&Value>) -> Value {
    let name = host.name();
    let install = off.and_then(|o| install_command(name, o, "main"));
    let next = match &install {
        Some(cmd) => format!(
            "{name} cannot update itself ({why}). HQ can still bring it to the current release: call host_run with exactly host_run_args below. The owner approves that one command on a card (it downloads the signed release installer, which checks its signature before it replaces the hq file){}. Then call host_update check again to confirm the version.{}",
            if cmd["restarts_the_host"].as_bool().unwrap_or(false) {
                " and the host restarts by itself a few seconds later"
            } else {
                ""
            },
            if cmd["restarts_the_host"].as_bool().unwrap_or(false) {
                ""
            } else {
                " The host must then be restarted: this build cannot reload and nothing HQ knows of starts it again, so say that plainly to the owner and ask them to restart it (or the computer)."
            }
        ),
        None => format!(
            "{name} cannot update itself ({why}). HQ cannot find a plain path for its hq file, so install a release build over the file it runs from (host_run with the installer https://agent-hq.online/install.sh, which the owner approves on a card), then restart the host."
        ),
    };
    json!({
        "host": name,
        "can_update": false,
        "cannot_because": why,
        "host_run_args": install,
        "next": next,
    })
}

/// A build from before HQ could update a host that was started by hand says it wants a service.
/// No build since says those words.
fn needs_a_service(found: &Value) -> bool {
    found["update_available"].as_bool().unwrap_or(false)
        && found["cannot_because"]
            .as_str()
            .is_some_and(|w| w.contains("started by hand"))
}

/// The one-time step for such a build: install over its file, then restart its host.
fn too_old_for_by_hand(host: &Host, found: &Value) -> Value {
    let name = host.name();
    let channel = found["channel"]
        .as_str()
        .filter(|c| plain_path(&format!("/{c}")));
    let channel = channel.unwrap_or("main");
    let why = "its build is from before HQ could update a host that was started by hand";
    json!({
        "host": name,
        "current": found["current"], "latest": found["latest"], "channel": found["channel"],
        "update_available": true,
        "can_update": false,
        "cannot_because": why,
        "next": format!(
            "{name} needs one reinstall by another route, and no service. First find the folder of the hq file its host runs (host_run, for example `command -v hq`). Then host_run, which the owner approves on a card: `curl -fsSL https://agent-hq.online/install.sh | bash -s -- --channel {channel} --prefix <that folder> --no-web`. Its host then has to be restarted once, which stops its helpers (they resume): restarting the computer does it if the host starts at boot. After that it updates from chat however it was started."
        ),
    })
}

/// A Mac whose build is too old to ever see another Mac build. Only a Mac can be missing from a
/// release (Linux builds are published with it), and only a build this old reads the list that has
/// none.
fn stranded_mac(found: &Value) -> bool {
    found["platform_published"] == false
        && found["update_available"] == true
        && found["current"]["version"]
            .as_str()
            .and_then(crate::host_builds::main_build)
            .is_some_and(|n| n < crate::host_builds::FIRST_MAC_POINTER_BUILD)
}

/// The one reinstall that gets a stranded Mac updating again, as a command for `host_run`.
fn stranded(host: &Host, current: &str) -> Value {
    let name = host.name();
    let args = json!({
        "host": name,
        "cwd": "/private/tmp",
        "argv": ["sh", "-c", "curl -fsSL https://agent-hq.online/install.sh | bash -s -- --channel main --no-web && { (sleep 2; launchctl kickstart -k gui/$(id -u)/com.hq.host) >/dev/null 2>&1 & }"],
        "timeout_secs": 300,
        "restarts_the_host": true,
    });
    json!({
        "host": name,
        "can_update": false,
        "cannot_because": format!("{current} looks for updates in a list that no longer has Mac builds, so it will never see one"),
        "host_run_args": args,
        "next": format!("{name} needs one reinstall, then it updates itself again. Call host_run with exactly host_run_args: the owner approves that one command on a card, the installer checks its signature, and the host restarts. Then call host_update check again."),
    })
}

/// What the host says about its build and the channel, shaped for the owner's chat.
pub fn check(host: &Host) -> Result<Value> {
    let found = match host.update_call(UpdateOp::Check, &json!({})) {
        // A host that cannot update itself says why; HQ turns that into a step it can take.
        Err(AgentHostError::Api { code, message }) if code == "update_unavailable" => {
            let off = host
                .update_call(UpdateOp::Status, &json!({}))
                .ok()
                .and_then(|s| {
                    let mut off = s["update_off"].as_object()?.clone();
                    off.insert("reload".into(), s["reload"].clone());
                    Some(Value::Object(off))
                });
            return Ok(cannot_update_itself(host, &message, off.as_ref()));
        }
        Ok(found) => found,
        Err(e) => return Err(host_error(host, &e)),
    };
    let version = |side: &str| {
        found[side]
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let (current, latest) = (version("current"), version("latest"));
    if stranded_mac(&found) {
        return Ok(stranded(host, current.as_deref().unwrap_or("?")));
    }
    if needs_a_service(&found) {
        return Ok(too_old_for_by_hand(host, &found));
    }
    let can = found["can_update"].as_bool().unwrap_or(false);
    let next = if can {
        format!(
            "{} runs {} and the {} channel has {}. To update it, call host_update with action apply, host, from and to.",
            host.name(),
            current.as_deref().unwrap_or("?"),
            found["channel"].as_str().unwrap_or("release"),
            latest.as_deref().unwrap_or("?")
        )
    } else if found["update_available"].as_bool().unwrap_or(false) {
        format!(
            "A newer release exists but {} cannot take it now: {}",
            host.name(),
            found["cannot_because"].as_str().unwrap_or("unknown reason")
        )
    } else {
        format!("{} is up to date.", host.name())
    };
    Ok(json!({
        "host": host.name(),
        "current": found["current"], "latest": found["latest"], "channel": found["channel"],
        "update_available": found["update_available"], "can_update": can,
        "cannot_because": found["cannot_because"], "note": found["note"],
        "busy": found["busy"],
        "next": next,
    }))
}

/// The host's own account of an update in progress or the last one.
pub fn status(host: &Host) -> Result<Value> {
    let found = host_call(host, UpdateOp::Status, &json!({}))?;
    Ok(json!({
        "host": host.name(),
        "host_version": found["host_version"], "build_sha": found["build_sha"],
        "update": found["update"],
    }))
}

/// Pulls, swaps and restarts `host`, after the owner approved exactly `args`. Returns once the host
/// has started; a background follower confirms the new build, resumes helpers and leaves an
/// inbox note (see [`follow`]).
pub async fn apply(db: &Arc<Database>, host: Host, args: &Value) -> Result<Value> {
    if let Some(why) = refusal(args) {
        bail!(why);
    }
    if !authorised(args) {
        bail!(
            "Updating a computer needs the owner's approval of exactly this call, which only the owner's own chat in its normal permission mode can get. Nothing was changed. Ask the owner."
        );
    }
    let (from, to, force) = (word(args, "from"), word(args, "to"), forced(args));
    let name = host.name().to_string();
    let guard = follow::Guard::take(&name)?;
    let link = follow::Live::new(host, db.clone());
    let started = {
        let (link, from, to) = (link.clone(), from.clone(), to.clone());
        blocking(move || follow::begin(&link, &from, &to, force)).await??
    };
    let (note_db, host_name) = (db.clone(), name.clone());
    tokio::spawn(async move {
        let _guard = guard;
        let landed = crate::host_builds::Build {
            version: to.clone(),
            git_sha: started.to_sha.clone(),
        };
        let outcome = blocking(move || follow::follow(&link, &started, &Timing::default()))
            .await
            .unwrap_or_else(|e| Outcome::Failed(e.to_string()));
        // The turn line should not call the host behind until the next look.
        if matches!(outcome, Outcome::Updated { .. }) {
            crate::host_builds::record(
                &note_db,
                &host_name,
                &crate::host_builds::Reading::Build(landed),
                chrono::Utc::now().timestamp(),
            );
        }
        follow::announce(&note_db, &host_name, &from, &to, &outcome);
    });
    Ok(json!({
        "started": true, "host": name, "from": word(args, "from"), "to": word(args, "to"),
        "tell_the_owner": format!("{name} is updating to {}. It downloads the release, restarts and comes back in a few minutes; if the new build does not come up it goes back to the old one by itself. HQ confirms it, resumes any helpers and leaves a note in the inbox. Look at host_update status to follow it.", word(args, "to")),
    }))
}

pub struct HostUpdateTool {
    db: Arc<Database>,
}

impl HostUpdateTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for HostUpdateTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Update the hq build a computer's host runs, for example the owner's laptop while HQ runs on their phone. `check` asks the host what it runs, what the release channel offers, whether it can update now and what is busy (no changes, no approval). `apply` makes the host pull the release itself, verify its signature and checksum, keep the old build as a backup, swap and restart, and puts back the old build if the new one fails; it needs no card. `apply` needs host, from and to exactly as `check` showed them, and refuses when a helper there is working or waiting unless the owner said to go ahead anyway (force, which the owner approves on a card). It returns at once; HQ confirms the new build, resumes helpers and leaves an inbox note when it ends. `status` shows an update under way or the last one. Always `check` first. HQ also updates a computer that is far behind by itself once nothing is working there."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["check", "apply", "status"], "default": "check" },
                "host": { "type": "string", "description": "The computer, as host_overview names it" },
                "from": { "type": "string", "description": "apply: the version the host runs now, from check" },
                "to": { "type": "string", "description": "apply: the version to install, from check" },
                "force": { "type": "boolean", "default": false, "description": "apply: only when the owner said to go ahead although helpers there are working; they are stopped by the restart and resumed after it" }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    async fn validate(&self, args: &Value) -> hq_core::types::ValidationResult {
        // Before any card: an update that could never run is not put to the owner.
        hq_core::types::ValidationResult::unless(refusal(args))
    }
    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        if !changes_computer(args) {
            return None;
        }
        crate::host_ready::blocked(&word(args, "host"), crate::host_ready::Needs::Answering).await
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(why) = refusal(&args) {
            bail!(why);
        }
        let action = match arg_str(&args, "action").as_str() {
            "" => "check".to_string(),
            other => other.to_string(),
        };
        let named = word(&args, "host");
        let host = if named.is_empty() {
            blocking(crate::host_ready::only_reachable_host).await??
        } else {
            blocking(move || crate::agent_host::host(Some(&named))).await??
        };
        match action.as_str() {
            "check" => blocking(move || check(&host)).await?,
            "status" => blocking(move || status(&host)).await?,
            _ => apply(&self.db, host, &args).await,
        }
    }
}
