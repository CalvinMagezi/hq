//! `host_clean`: HQ gives back disk on a computer, from chat, after the owner has seen what goes.
//!
//! `look` asks the host what it could give back (finished helper checkouts and their build
//! folders, tools' download caches) and what getting each back costs: a build costs time, a
//! download costs data, which is paid for by the megabyte where the owner lives. It deletes
//! nothing, runs no command and needs no card. It also says which ids would bring the machine back
//! to the free space it keeps (`hq_core::machine_facts::DEFAULT_MIN_FREE_GIB`), cheapest rebuild
//! first, so a plan never spends data it does not need to.
//!
//! `apply` removes ids from such a look. It is in the always-ask class (`hq-agent`'s
//! `always_ask_reason`): in the owner's chat it waits for a card that names the computer and lists
//! every id in plain words with what it costs to get back, bound to the exact arguments. A helper,
//! a connector, a team or a turn with nobody to ask never runs it. After a spent approval the
//! governance layer sets [`MARKER_ARG`] to the digest of the approved arguments and `apply` does
//! nothing without it. The host then works the list out again and leaves whatever changed since
//! the look (a checkout a helper has opened, a folder that became a link), and says so.
//!
//! The playbook never runs by itself: when a machine drops under its target, `machines::disk` puts
//! one line in Needs you that says how much could be given back, and the clean waits for the
//! owner's word and a card.

#[cfg(test)]
mod tests;

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::machine_clean::{
    self as shape, CleanLook, CleanReport, MAX_IDS, Outcome, Rebuild, describe_id, size_words,
    valid_id,
};
use hq_core::machine_facts::DEFAULT_MIN_FREE_GIB;
use hq_db::Database;
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, Host, blocking};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "host_clean";
/// Set by the governance layer after the owner approved exactly this call; never by a caller.
pub const MARKER_ARG: &str = "_hq_native_host_clean";
const MAX_HOST_CHARS: usize = 80;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Whether this call changes a computer: only `apply` does.
pub fn changes_computer(args: &Value) -> bool {
    arg_str(args, "action") == "apply"
}

/// The ids a call names, as the card and the host both read them: trimmed, each once, in order.
pub fn ids_of(args: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in args
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(s) = v.as_str().map(str::trim)
            && !out.iter().any(|o| o == s)
        {
            out.push(s.to_string());
        }
    }
    out
}

fn host_word(args: &Value) -> String {
    arg_str(args, "host").trim().to_string()
}

fn plain_host(s: &str) -> bool {
    !s.is_empty()
        && s.chars().count() <= MAX_HOST_CHARS
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Why a call may not be asked about at all, or `None`. Checked before any card is made and again
/// in the tool, so a refusal never costs the owner an approval.
pub fn refusal(args: &Value) -> Option<String> {
    match arg_str(args, "action").as_str() {
        "" | "look" => return None,
        "apply" => {}
        other => return Some(format!("unknown action '{other}': use look or apply")),
    }
    if crate::host_update::acting_for_another(args) {
        return Some(
            "Only the owner's own chat can clean a computer's disk, not a helper, a team or a connector."
                .into(),
        );
    }
    if !plain_host(&host_word(args)) {
        return Some(
            "Name the computer to clean (host), as `host_clean` look or host_overview shows it."
                .into(),
        );
    }
    let ids = ids_of(args);
    if ids.is_empty() {
        return Some(
            "Give the ids to clean (ids), from a `host_clean` look. Nothing else can be cleaned."
                .into(),
        );
    }
    if ids.len() > MAX_IDS {
        return Some(format!("Clean at most {MAX_IDS} things at a time."));
    }
    if let Some(bad) = ids.iter().find(|i| !valid_id(i)) {
        let shown: String = bad.chars().take(60).collect();
        return Some(format!(
            "'{shown}' is not an id from a look. Ids look like target:<repo>/<session>, worktree:<repo>/<session> or cache:<name>."
        ));
    }
    None
}

/// Whether the owner approved exactly this call.
pub fn authorised(args: &Value) -> bool {
    args.get(MARKER_ARG)
        .and_then(Value::as_str)
        .is_some_and(|m| m == hq_core::approval_key::args_digest(args))
}

fn cost_words(id: &str) -> &'static str {
    match shape::rebuild_of(id) {
        Rebuild::Compute => "made again by compiling, no data",
        Rebuild::Download => "downloaded again when needed, which uses data",
    }
}

/// The card's account of what a clean does, built from the arguments alone, never from anything
/// the model says about itself. `None` for a call that changes nothing.
pub fn describe(args: &Value) -> Option<String> {
    if !changes_computer(args) {
        return None;
    }
    let host = host_word(args);
    let list: Vec<String> = ids_of(args)
        .iter()
        .map(|id| format!("- {}: {}", describe_id(id), cost_words(id)))
        .collect();
    Some(format!(
        "This removes these things from the disk of {host}:\n\n{}\n\n\
         Every one is something the computer makes again by itself. Nothing else is touched: not your \
         files, and no commit (a finished checkout's branch stays in its repository). \
         The computer works the list out again first and leaves anything a helper has opened since, \
         anything with changes nobody saved, and anything that is a link to somewhere else. \
         HQ tells you what was removed, what was left and how much space is free after.",
        list.join("\n")
    ))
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
                "{name} cannot clean its disk yet: its host program is too old to know how. Update it with host_update, then try again."
            )
        }
        _ => anyhow::anyhow!("{}", brief(e)),
    }
}

/// What the tool asks of a computer. `Host` is the real one; a test supplies its own.
pub trait Link {
    fn name(&self) -> &str;
    fn look(&self) -> Result<Value, AgentHostError>;
    fn apply(&self, ids: &[String]) -> Result<Value, AgentHostError>;
}

impl Link for Host {
    fn name(&self) -> &str {
        (**self).name()
    }
    fn look(&self) -> Result<Value, AgentHostError> {
        (**self).clean_look()
    }
    fn apply(&self, ids: &[String]) -> Result<Value, AgentHostError> {
        (**self).clean_apply(ids)
    }
}

fn gib(bytes: u64) -> f64 {
    ((bytes as f64 / GIB) * 10.0).round() / 10.0
}

fn rebuild_word(r: Rebuild) -> &'static str {
    match r {
        Rebuild::Compute => "compute",
        Rebuild::Download => "download",
    }
}

/// How far under its target a look found the machine, in bytes.
pub fn short_by(look: &CleanLook) -> u64 {
    look.short_by(DEFAULT_MIN_FREE_GIB)
}

/// What the owner's chat gets back from a look: sizes in words, what each costs to get back, the
/// ids that would bring the machine back to its target, and the next step.
pub fn look_reply(name: &str, look: &CleanLook) -> Value {
    let need = short_by(look);
    let suggested = look.suggest(need);
    let suggested_bytes: u64 = look
        .candidates
        .iter()
        .filter(|c| suggested.contains(&c.id))
        .fold(0u64, |a, c| a.saturating_add(c.bytes));
    let costs_data = look
        .candidates
        .iter()
        .any(|c| suggested.contains(&c.id) && c.rebuild == Rebuild::Download);
    let next = if look.candidates.is_empty() {
        format!("{name} has nothing HQ may clean right now.")
    } else if need == 0 {
        format!(
            "{name} is above the {DEFAULT_MIN_FREE_GIB:.0} GB it keeps free, so nothing needs cleaning. If the owner still wants space back, list what you would remove and call host_clean with action apply and those ids; the owner approves it on a card."
        )
    } else {
        format!(
            "{name} is {:.1} GB short of the {DEFAULT_MIN_FREE_GIB:.0} GB it keeps free. suggested_ids would give back about {} {}. Tell the owner what goes and what it costs to get back, then call host_clean with action apply, host and those ids; the owner approves it on a card that lists them.",
            need as f64 / GIB,
            size_words(suggested_bytes),
            if costs_data {
                "and some of it has to be downloaded again, which uses data"
            } else {
                "and all of it is made again by compiling, with no data"
            },
        )
    };
    json!({
        "host": name,
        "free_gb": look.free_bytes.map(gib),
        "target_free_gb": DEFAULT_MIN_FREE_GIB,
        "short_by_gb": gib(need),
        "can_give_back": size_words(look.reclaimable_bytes()),
        "items": look.candidates.iter().map(|c| json!({
            "id": c.id,
            "what": c.label,
            "size": format!("{}{}", if c.exact { "" } else { "at least " }, size_words(c.bytes)),
            "gb": gib(c.bytes),
            "getting_it_back_costs": rebuild_word(c.rebuild),
        })).collect::<Vec<_>>(),
        "kept": look.kept.iter().map(|k| json!({ "id": k.id, "why": k.why })).collect::<Vec<_>>(),
        "suggested_ids": suggested,
        "next": next,
    })
}

/// The look, shaped for the owner's chat.
pub fn look(link: &dyn Link) -> Result<Value> {
    let raw = link.look().map_err(|e| host_error(link.name(), &e))?;
    let look: CleanLook = serde_json::from_value(raw)
        .map_err(|_| anyhow::anyhow!("{} answered with something HQ cannot read", link.name()))?;
    Ok(look_reply(link.name(), &look))
}

/// What a clean gave back, in the owner's words.
pub fn apply_reply(name: &str, report: &CleanReport) -> Value {
    let removed: Vec<Value> = report
        .removals
        .iter()
        .filter(|r| r.outcome == Outcome::Removed)
        .map(|r| json!({ "id": r.id, "what": describe_id(&r.id), "freed": size_words(r.freed_bytes) }))
        .collect();
    let left: Vec<Value> = report
        .removals
        .iter()
        .filter(|r| r.outcome != Outcome::Removed)
        .map(|r| {
            json!({
                "id": r.id,
                "what": describe_id(&r.id),
                "left_because": r.why,
                "failed": r.outcome == Outcome::Failed,
            })
        })
        .collect();
    let line = format!(
        "{name}: removed {} of {}, about {} given back{}.",
        removed.len(),
        report.removals.len(),
        size_words(report.freed_bytes()),
        match (report.free_before, report.free_after) {
            (Some(b), Some(a)) => format!(
                ", free space {:.1} GB to {:.1} GB",
                b as f64 / GIB,
                a as f64 / GIB
            ),
            _ => String::new(),
        }
    );
    json!({
        "host": name,
        "removed": removed,
        "left": left,
        "free_gb_before": report.free_before.map(gib),
        "free_gb_after": report.free_after.map(gib),
        "tell_the_owner": line,
    })
}

/// Cleans after the owner approved exactly `args`.
pub fn apply(link: &dyn Link, args: &Value) -> Result<Value> {
    if let Some(why) = refusal(args) {
        bail!(why);
    }
    if !authorised(args) {
        bail!(
            "Cleaning a computer's disk needs the owner's approval of exactly this call, which only the owner's own chat in its normal permission mode can get. Nothing was removed. Ask the owner."
        );
    }
    let raw = link
        .apply(&ids_of(args))
        .map_err(|e| host_error(link.name(), &e))?;
    let report: CleanReport = serde_json::from_value(raw)
        .map_err(|_| anyhow::anyhow!("{} answered with something HQ cannot read", link.name()))?;
    Ok(apply_reply(link.name(), &report))
}

pub struct HostCleanTool {
    db: Arc<Database>,
}

impl HostCleanTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for HostCleanTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Give back disk on a computer when it runs low. `look` (no approval) asks the host what it could remove: finished helper checkouts, their build folders and tools' download caches, each with its size and what getting it back costs (compiling costs time, a download costs data), what it keeps and why, and `suggested_ids` that bring it back to the 15 GB it keeps free, cheapest first. `apply` removes ids from a look; the owner approves it once on a card that lists them in plain words. The host checks again and leaves anything a helper has opened since or that has unsaved changes. Look first, say what goes and what it costs, then apply."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["look", "apply"], "default": "look" },
                "host": { "type": "string", "description": "The computer, as host_overview names it. Required for apply" },
                "ids": { "type": "array", "items": { "type": "string" }, "description": "apply: ids from a look, such as target:<repo>/<session> or cache:npm" }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    async fn validate(&self, args: &Value) -> hq_core::types::ValidationResult {
        match refusal(args) {
            Some(message) => hq_core::types::ValidationResult::Err {
                message,
                error_code: 0,
                behavior: hq_core::types::ValidationBehavior::Block,
            },
            None => hq_core::types::ValidationResult::ok(),
        }
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(why) = refusal(&args) {
            bail!(why);
        }
        let named = host_word(&args);
        let host = if named.is_empty() {
            blocking(crate::helper_setup::only_reachable_host).await??
        } else {
            blocking(move || crate::agent_host::host(Some(&named))).await??
        };
        if !changes_computer(&args) {
            return blocking(move || look(&host)).await?;
        }
        let db = self.db.clone();
        blocking(move || {
            let reply = apply(&host, &args);
            // The registry should show the new free space now, not at the next ten minute look.
            if reply.is_ok() {
                crate::machines::refresh(&db, vec![host]);
            }
            reply
        })
        .await?
    }
}
