//! `job_card`: the owner's one yes up front for a long job (docs/plans/unattended-work.md W3,
//! `docs/security/JOB_CARDS.md`). A card names a folder, the one repository and the one branch the
//! job may publish to, a time limit and how many helpers it may start. Helpers started under it
//! (`harness_session_spawn` with `job_card: true`) run in the strict sandbox and need no further yes
//! for that push; every other destination, and everything else that asks today, still asks.
//!
//! No model makes a card. `start` runs only with the owner-attestation secret
//! ([`crate::owner_attestation`]), which the approval layer sets after the owner approved exactly
//! this call on a card, and governance refuses `start` before any card is made when the chat has
//! read outside text or nobody typed the turn (`hq_core::job_card::TAINTED_REFUSAL`). A second
//! `start` replaces the first only through a second approval. `end` and `status` only narrow or read.

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Arc;

use crate::owner_attestation;
use hq_core::job_card::JobCard;
use hq_db::Database;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "job_card";

use crate::harness_session::job_card::scope_of;

/// Whether this call asks the owner: only `start`.
pub fn changes_hq(args: &Value) -> bool {
    arg_str(args, "action") == "start"
}

fn card_of(args: &Value) -> Result<JobCard, String> {
    let int = |k: &str| args.get(k).and_then(Value::as_i64);
    let cap_cents = args
        .get("spend_cap_usd")
        .and_then(Value::as_f64)
        .map(|usd| (usd * 100.0).round() as i64);
    JobCard::from_fields(
        &arg_str(args, "folder"),
        &arg_str(args, "host"),
        &arg_str(args, "repo"),
        &arg_str(args, "branch"),
        int("time_limit_minutes").map(|m| m.saturating_mul(60)),
        int("max_helpers"),
    )?
    .with_spend_cap_cents(cap_cents)
}

/// Why a call is refused before any card is made, or `None`.
pub fn refusal(args: &Value) -> Option<String> {
    match arg_str(args, "action").as_str() {
        "" | "status" | "end" | "brief" => {}
        "start" => {
            if let Err(e) = card_of(args) {
                return Some(format!(
                    "That is not a job card: {e}. The owner has not been asked."
                ));
            }
        }
        other => {
            return Some(format!(
                "unknown action '{other}': use start, status, brief or end"
            ));
        }
    }
    crate::host_update::acting_for_another(args).then(|| {
        "Only the owner's own chat can make a job card, not a helper, a team or a connector.".into()
    })
}

/// What the owner reads on the card, built from the fields and never from the model's own words.
pub fn describe(args: &Value) -> Option<String> {
    if !changes_hq(args) {
        return None;
    }
    let c = card_of(args).ok()?;
    Some(format!(
        "This lets one job run without asking at every step.\n\n\
         - Computer: {host}, and only that one\n\
         - Folder: {folder} (helpers work in a git worktree of it, and write only there)\n\
         - May publish to: {repo}, branch {branch}, and nowhere else\n\
         - Time: {time}, then helpers are stopped\n\
         - Helpers: at most {helpers}\n\
         - Spend: {spend}\n\n\
         Helpers run in the strict sandbox: none of your logins, only the network hosts the sandbox \
         allows plus package registries, and none of the repository's ignored files (such as .env). \
         {registries} Installs, tests and commits inside the worktree do not ask. \
         Pushing to any other repository or branch, sending, deleting for good and spending money still ask you. \
         You can end the card at any time from this chat.",
        host = c.host(),
        folder = c.folder(),
        registries = hq_core::job_card::REGISTRY_WARNING,
        repo = c.repo(),
        branch = c.branch(),
        time = time_words(c.time_limit_secs()),
        helpers = c.max_helpers(),
        spend = match c.spend_cap_cents() {
            Some(cents) => format!(
                "helpers are paused once they have spent ${}.{:02}",
                cents / 100,
                cents % 100
            ),
            None => "no dollar cap, only the helper limit above".to_string(),
        },
    ))
}

pub struct JobCardTool {
    db: Arc<Database>,
}

impl JobCardTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }

    /// The chat the runtime named for this call. It lasts across turns, and no argument the
    /// model sends can name another: governance replaces `SCOPE_ARG` on every call.
    fn scope(args: &Value) -> Result<String> {
        scope_of(args).ok_or_else(|| {
            anyhow::anyhow!("a job card belongs to the owner's own chat, and this call has none")
        })
    }
}

/// "90 minutes", "8 hours", "2 days": what the owner reads for a time limit.
fn time_words(secs: i64) -> String {
    let mins = secs / 60;
    match mins {
        m if m < 120 => format!("{m} minutes"),
        m if m < 48 * 60 => format!("{} hours", m / 60),
        m => format!("{} days", m / (24 * 60)),
    }
}

fn shown(c: &hq_db::job_cards::CardRow, now: i64, helpers: i64) -> Value {
    json!({
        "card": c.id,
        "folder": c.folder,
        "host": c.host,
        "repo": c.repo,
        "branch": c.branch,
        "minutes_left": ((c.ends_at - now).max(0)) / 60,
        "helpers_started": helpers,
        "helpers_allowed": c.max_helpers,
        "spend_cap_usd": c.spend_cap_cents.map(|c| c as f64 / 100.0),
    })
}

#[async_trait]
impl HqTool for JobCardTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "One yes up front for a long job such as \"build me X and tell me when it is done\". `start` asks the owner once on a card that shows the folder, the one repository and branch the job may publish to (repo <owner>/<repo>, branch a plain name like hq/my-job, never the default branch), a time limit in minutes and how many helpers it may start. Use it only at the start of a chat, from the owner's own words, before reading any web page, file or mail: after outside text was read the card is refused and ordinary approvals apply. Then start helpers with harness_session_spawn and job_card: true; they run in the strict sandbox with no credentials, can install packages from the registries, and need no further yes to push to the card's one branch. Anything else still asks. `status` shows the card in force; `brief` is what the job did so far or in the end (helpers started, pull requests, what ran without asking, what was left to the owner, spend): read it and tell the owner when the work is done; `end` ends it and stops its helpers."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["start", "status", "brief", "end"], "default": "status" },
                "host": { "type": "string", "description": "start: the one computer the job runs on, as host_overview names it." },
                "folder": { "type": "string", "description": "start: the repository's full path on that computer. Helpers work in a git worktree of it and write only there." },
                "repo": { "type": "string", "description": "start: the one repository the job may publish to, <owner>/<repo>." },
                "branch": { "type": "string", "description": "start: the one branch it may push, a plain name such as hq/my-job. Never a pattern or the default branch." },
                "time_limit_minutes": { "type": "integer", "description": "start: how long the job may run (default 480, at most 4320, which is 72 hours)." },
                "max_helpers": { "type": "integer", "description": "start: how many helpers it may start (default 3, at most 10)." },
                "spend_cap_usd": { "type": "number", "description": "start: optional, the most the job's helpers may spend in US dollars (at most 1000). Its helpers are paused when they reach it." }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    fn is_read_only(&self) -> bool {
        false
    }
    // A turn nobody is watching must not make a card.
    fn requires_live_user_turn(&self) -> bool {
        true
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
        let now = chrono::Utc::now().timestamp();
        match arg_str(&args, "action").as_str() {
            "start" => {
                // The owner's yes is the call's: no other path has the secret.
                if !owner_attestation::granted(&args) {
                    bail!(owner_attestation::REFUSED);
                }
                let scope = Self::scope(&args)?;
                let card = card_of(&args).map_err(anyhow::Error::msg)?;
                let row = hq_db::job_cards::create_capped(
                    &self.db,
                    &scope,
                    (card.folder(), card.host(), card.repo(), card.branch()),
                    (card.time_limit_secs(), card.max_helpers()),
                    card.spend_cap_cents(),
                    now,
                )?;
                Ok(json!({
                    "status": "started",
                    "card": shown(&row, now, 0),
                    "next": "Start each helper with harness_session_spawn, job_card: true and cwd set to the folder. Tell the owner when the work is done.",
                }))
            }
            "brief" => {
                let scope = Self::scope(&args)?;
                let Some(row) = hq_db::job_cards::latest_for_scope(&self.db, &scope)? else {
                    return Ok(json!({ "status": "none" }));
                };
                let brief = crate::harness_session::envelope::brief::of(&self.db, &row, now);
                Ok(json!({ "status": "brief", "text": brief.text, "details": brief.json }))
            }
            "end" => {
                let scope = Self::scope(&args)?;
                let before = hq_db::job_cards::active_for_scope(&self.db, &scope, now)?;
                let db = self.db.clone();
                let swept = tokio::task::spawn_blocking(move || {
                    crate::harness_session::job_card::end_for_scope(&db, &scope, now)
                })
                .await??;
                // Never "ended" when there was nothing to end.
                let Some(swept) = swept else {
                    return Ok(json!({
                        "status": "none",
                        "message": "No job card was in force in this chat, so nothing was ended.",
                    }));
                };
                let failed: Vec<Value> = swept
                    .not_stopped
                    .iter()
                    .map(|(s, why)| json!({ "helper": s, "why": why }))
                    .collect();
                let brief = before.map(|row| {
                    crate::harness_session::envelope::brief::of(&self.db, &row, now).text
                });
                Ok(json!({
                    "status": "ended",
                    "brief": brief,
                    "helpers_stopped": swept.stopped,
                    "helpers_not_stopped": failed,
                    "note": if failed.is_empty() {
                        "The card is over and its helpers are stopped."
                    } else {
                        "The card is over, so nothing it allowed still applies, but these helpers could not be stopped. Tell the owner. HQ tries again on its next sweep."
                    },
                }))
            }
            _ => {
                let scope = Self::scope(&args)?;
                match hq_db::job_cards::active_for_scope(&self.db, &scope, now)? {
                    Some(row) => {
                        let n = hq_db::job_cards::helpers_started(&self.db, &row.id)?;
                        Ok(json!({ "status": "in_force", "card": shown(&row, now, n) }))
                    }
                    None => Ok(json!({ "status": "none" })),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
