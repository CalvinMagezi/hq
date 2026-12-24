//! `host_fix`: HQ fixes a computer it looks after from chat, one approved step at a time.
//!
//! `look` asks the host which of HQ's own services run there, which processes HQ started are still
//! running (a server a helper left behind, a build that hangs) and whether the computer can sleep
//! or restart and be reached again. It changes nothing and needs no card. The other actions each
//! do one thing from that look: restart one of HQ's services, stop processes HQ started, sleep, or
//! restart the computer.
//!
//! Every one of those is in the always-ask class (`hq-agent`'s `always_ask_reason`): in the
//! owner's chat it waits for a card that says in plain words what will happen and what it costs,
//! bound to the exact arguments. A helper, a connector, a team or a turn with nobody to ask never
//! runs one. After a spent approval the governance layer sets [`MARKER_ARG`] to the digest of the
//! approved arguments and nothing changes without it. The host then works its list out again and
//! acts only on what is still on it.

pub mod left_running;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::machine_ops::{
    self as shape, MAX_STOP, Op, OpsLook, OpsReport, Outcome, SERVICE_IDS, describe_proc,
    parse_proc_id, service_words,
};
use hq_db::Database;
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, Host, blocking};
use crate::host_clean::{ids_of, plain_host};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "host_fix";
/// Set by the governance layer after the owner approved exactly this call; never by a caller.
pub const MARKER_ARG: &str = "_hq_native_host_fix";

const RESTART_SERVICE: &str = "restart_service";
const STOP_PROCESS: &str = "stop_process";
const SLEEP: &str = "sleep";
const RESTART_COMPUTER: &str = "restart_computer";

/// Whether this call changes a computer: everything but `look` does.
pub fn changes_computer(args: &Value) -> bool {
    !matches!(arg_str(args, "action").as_str(), "" | "look")
}

fn flag(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool) == Some(true)
}

fn host_word(args: &Value) -> String {
    arg_str(args, "host").trim().to_string()
}

/// The one change a call asks for, or why it cannot be asked about.
fn op_of(args: &Value) -> Result<Op, String> {
    match arg_str(args, "action").as_str() {
        RESTART_SERVICE => {
            let service = arg_str(args, "service").trim().to_string();
            if !SERVICE_IDS.contains(&service.as_str()) {
                return Err(format!(
                    "Name the service to restart (service): one of {}, as `host_fix` look shows it.",
                    SERVICE_IDS.join(", ")
                ));
            }
            Ok(Op::RestartService {
                service,
                even_if_busy: flag(args, "even_if_busy"),
            })
        }
        STOP_PROCESS => {
            let ids = ids_of(args);
            if ids.is_empty() || ids.len() > MAX_STOP {
                return Err(format!(
                    "Give between 1 and {MAX_STOP} process ids (ids) from a `host_fix` look."
                ));
            }
            if ids.iter().any(|i| parse_proc_id(i).is_none()) {
                return Err(
                    "An id is not one from a look. Process ids look like <name>:<number>:<start>."
                        .into(),
                );
            }
            Ok(Op::StopProcesses { ids })
        }
        SLEEP => Ok(Op::Sleep {}),
        RESTART_COMPUTER => Ok(Op::RestartComputer {
            even_if_busy: flag(args, "even_if_busy"),
            ok_if_it_stays_off: flag(args, "ok_if_it_stays_off"),
        }),
        other => Err(format!(
            "unknown action '{other}': use look, {RESTART_SERVICE}, {STOP_PROCESS}, {SLEEP} or {RESTART_COMPUTER}"
        )),
    }
}

/// Why a call may not be asked about at all, or `None`. Checked before any card is made and again
/// in the tool, so a refusal never costs the owner an approval.
pub fn refusal(args: &Value) -> Option<String> {
    if !changes_computer(args) {
        return None;
    }
    if crate::host_update::acting_for_another(args) {
        return Some(
            "Only the owner's own chat can change a computer this way, not a helper, a team or a connector."
                .into(),
        );
    }
    if !plain_host(&host_word(args)) {
        return Some(
            "Name the computer (host), as `host_fix` look or host_overview shows it.".into(),
        );
    }
    op_of(args).err()
}

/// Whether the owner approved exactly this call.
pub fn authorised(args: &Value) -> bool {
    args.get(MARKER_ARG)
        .and_then(Value::as_str)
        .is_some_and(|m| m == hq_core::approval_key::args_digest(args))
}

fn busy_line(even_if_busy: bool) -> &'static str {
    if even_if_busy {
        "Helpers that are working or waiting for an answer there are cut off."
    } else {
        "If a helper there is working or waiting for an answer, the computer refuses."
    }
}

/// The card's account of what a call does, built from the arguments alone, never from anything
/// the model says about itself. `None` for a call that changes nothing.
pub fn describe(args: &Value) -> Option<String> {
    if !changes_computer(args) {
        return None;
    }
    let host = host_word(args);
    Some(match op_of(args).ok()? {
        Op::RestartService {
            service,
            even_if_busy,
        } => {
            let what = service_words(&service);
            let cost = match service.as_str() {
                "host" => format!(
                    "Coding helpers there stop, and the ones that can resume start again. {}",
                    busy_line(even_if_busy)
                ),
                "bridge" => "HQ and your devices lose that computer for a few seconds.".into(),
                _ => "If HQ itself runs on that computer, chat pauses for a few seconds.".into(),
            };
            format!("This restarts {what} on {host}. {cost}")
        }
        Op::StopProcesses { ids } => {
            let list: Vec<String> = ids
                .iter()
                .map(|id| format!("- {}", describe_proc(id)))
                .collect();
            format!(
                "This stops these programs HQ started on {host}:\n\n{}\n\n\
                 Each is asked to end and forced after a few seconds, so anything it had not saved \
                 is lost. The computer checks each one again and leaves anything HQ did not start.",
                list.join("\n")
            )
        }
        Op::Sleep {} => format!(
            "This puts {host} to sleep. HQ cannot wake it: it stays out of reach, and helpers there \
             pause, until someone opens it or presses a key."
        ),
        Op::RestartComputer {
            even_if_busy,
            ok_if_it_stays_off,
        } => {
            let back = if ok_if_it_stays_off {
                "HQ may NOT be able to reach it afterwards: if it stops at a login screen or a disk \
                 password, someone has to type it there."
            } else {
                "The computer refuses if it would not come back within HQ's reach by itself."
            };
            format!(
                "This restarts the whole computer {host}. Everything open there closes and unsaved \
                 work is lost. {} {back}",
                busy_line(even_if_busy)
            )
        }
    })
}

fn brief(e: &AgentHostError) -> String {
    match e {
        AgentHostError::Unreachable { host, detail } => format!("{host} did not answer: {detail}"),
        AgentHostError::Api { code, message } => format!("{code}: {message}"),
    }
}

fn host_error(name: &str, e: &AgentHostError) -> anyhow::Error {
    match e {
        AgentHostError::Api { code, .. } if code == "unsupported" || code == "unknown_method" => {
            anyhow::anyhow!(
                "{name} cannot be fixed from here yet: its host program is too old. Update it with host_update, then try again."
            )
        }
        _ => anyhow::anyhow!("{}", brief(e)),
    }
}

/// What the tool asks of a computer. `Host` is the real one; a test supplies its own.
pub trait Link {
    fn name(&self) -> &str;
    fn look(&self) -> Result<Value, AgentHostError>;
    fn apply(&self, op: &Value) -> Result<Value, AgentHostError>;
}

impl Link for Host {
    fn name(&self) -> &str {
        (**self).name()
    }
    fn look(&self) -> Result<Value, AgentHostError> {
        (**self).ops_look()
    }
    fn apply(&self, op: &Value) -> Result<Value, AgentHostError> {
        (**self).ops_apply(op)
    }
}

fn unreadable(name: &str) -> anyhow::Error {
    anyhow::anyhow!("{name} answered with something HQ cannot read")
}

/// What the owner's chat gets back from a look.
pub fn look_reply(name: &str, look: &OpsLook) -> Value {
    let left_over = look.processes.iter().filter(|p| p.left_over).count();
    let down: Vec<&str> = look
        .services
        .iter()
        .filter(|s| !s.running)
        .map(|s| s.id.as_str())
        .collect();
    json!({
        "host": name,
        "services": look.services.iter().map(|s| json!({
            "service": s.id,
            "what": service_words(&s.id),
            "running": s.running,
            "can_restart": s.can_restart,
            "why_not": s.why_not,
        })).collect::<Vec<_>>(),
        "processes_hq_started": look.processes.iter().map(|p| json!({
            "id": p.id,
            "program": p.name,
            "from": p.from,
            "left_over": p.left_over,
            "cpu_percent": p.cpu_percent.round(),
            "memory_mb": p.memory_bytes / (1024 * 1024),
            "running_for_minutes": p.age_secs / 60,
        })).collect::<Vec<_>>(),
        "processes_not_listed": look.processes_left_out,
        "helpers_busy": look.helpers_busy,
        "can_sleep": look.power.sleep.allowed,
        "can_restart_computer": look.power.restart.allowed,
        "comes_back_after_a_restart": look.power.comes_back,
        "why_not_come_back": look.power.comes_back_why_not,
        "summary": format!(
            "{name}: {} service(s) down, {left_over} program(s) left over from finished helpers.",
            down.len()
        ),
        "next": "Tell the owner what looks wrong in plain words. To fix something, call host_fix with action restart_service (service), stop_process (ids), sleep or restart_computer, and host; each asks the owner once on a card. Disk space is host_clean, an old hq build is host_update.",
    })
}

/// The look, shaped for the owner's chat.
pub fn look(link: &dyn Link) -> Result<Value> {
    let raw = link.look().map_err(|e| host_error(link.name(), &e))?;
    let look: OpsLook = serde_json::from_value(raw).map_err(|_| unreadable(link.name()))?;
    if look.schema > shape::SCHEMA {
        bail!(
            "{} speaks a newer version of this than HQ does; update HQ",
            link.name()
        );
    }
    Ok(look_reply(link.name(), &look))
}

fn thing(id: &str) -> String {
    match id {
        "sleep" => "sleep".into(),
        "restart" => "restarting the computer".into(),
        s if SERVICE_IDS.contains(&s) => service_words(s).into(),
        p => describe_proc(p),
    }
}

/// What a change did, in the owner's words.
pub fn apply_reply(name: &str, report: &OpsReport) -> Value {
    let lines: Vec<String> = report
        .results
        .iter()
        .map(|r| {
            let what = thing(&r.id);
            match r.outcome {
                Outcome::Done => format!("{what}: done"),
                Outcome::Scheduled => format!("{what}: starting now"),
                Outcome::Skipped => format!("{what}: not done, {}", r.why),
                Outcome::Failed => format!("{what}: failed, {}", r.why),
            }
        })
        .collect();
    let scheduled = report
        .results
        .iter()
        .any(|r| r.outcome == Outcome::Scheduled);
    json!({
        "host": name,
        "results": report.results,
        "tell_the_owner": format!("{name}: {}.", lines.join("; ")),
        "next": if scheduled {
            "It happens a couple of seconds after this answer. Do not say it worked until a later host_fix look shows it (a computer restart takes minutes; after sleep it will not answer)."
        } else {
            ""
        },
    })
}

/// Changes the computer after the owner approved exactly `args`.
pub fn apply(link: &dyn Link, args: &Value) -> Result<Value> {
    if let Some(why) = refusal(args) {
        bail!(why);
    }
    if !authorised(args) {
        bail!(
            "This needs the owner's approval of exactly this call, which only the owner's own chat in its normal permission mode can get. Nothing was changed. Ask the owner."
        );
    }
    let op = serde_json::to_value(op_of(args).map_err(anyhow::Error::msg)?)?;
    let raw = link.apply(&op).map_err(|e| host_error(link.name(), &e))?;
    let report: OpsReport = serde_json::from_value(raw).map_err(|_| unreadable(link.name()))?;
    Ok(apply_reply(link.name(), &report))
}

pub struct HostFixTool {
    db: Arc<Database>,
}

impl HostFixTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for HostFixTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Fix a computer that is hot, slow, stuck or not answering right. `look` (no approval) shows HQ's own services there, programs HQ started that still run (left over from finished helpers, hung builds) with their CPU and memory, and whether it can sleep or restart and be reached again. `restart_service`, `stop_process`, `sleep` and `restart_computer` each change one thing after the owner approves it on a card. Look first, say what is wrong, then act."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["look", RESTART_SERVICE, STOP_PROCESS, SLEEP, RESTART_COMPUTER], "default": "look" },
                "host": { "type": "string", "description": "The computer, as host_overview names it. Required to change anything" },
                "service": { "type": "string", "enum": SERVICE_IDS, "description": "restart_service: which of HQ's services" },
                "ids": { "type": "array", "items": { "type": "string" }, "description": "stop_process: process ids from a look" },
                "even_if_busy": { "type": "boolean", "description": "Restart the helper host or the computer although helpers are busy. Only when the owner said so" },
                "ok_if_it_stays_off": { "type": "boolean", "description": "Restart a computer that would not come back by itself. Only when the owner said so" }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    async fn validate(&self, args: &Value) -> hq_core::types::ValidationResult {
        hq_core::types::ValidationResult::unless(refusal(args))
    }
    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        if !changes_computer(args) {
            return None;
        }
        crate::host_ready::blocked(&host_word(args), crate::host_ready::Needs::Unlocked).await
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(why) = refusal(&args) {
            bail!(why);
        }
        let named = host_word(&args);
        let host = if named.is_empty() {
            blocking(crate::host_ready::only_reachable_host).await??
        } else {
            blocking(move || crate::agent_host::host(Some(&named))).await??
        };
        if !changes_computer(&args) {
            return blocking(move || look(&host)).await?;
        }
        let db = self.db.clone();
        blocking(move || {
            let reply = apply(&host, &args);
            // Stopping things changes what the registry shows as busiest.
            if reply.is_ok() && arg_str(&args, "action") == STOP_PROCESS {
                crate::machines::refresh(&db, vec![host]);
            }
            reply
        })
        .await?
    }
}
