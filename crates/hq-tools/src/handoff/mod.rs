//! `handoff`: HQ stages finished work that is not code and leaves the owner one decision
//! (`docs/HANDOFFS.md`).
//!
//! The tool only stages, lists and withdraws. It cannot apply: what the owner's tap does lives in
//! [`apply`], which only the owner's answer routes call. A staged handoff writes one inbox item
//! (source `handoff`, owner only, shown on the owner's devices and never pushed) and notes the
//! choices HQ made on its own at the top of the staged note ("Assumptions made").
//!
//! Who staged it, and whether the session had read outside text, come from the runtime
//! (`_hq_caller_session`, `_hq_tainted_session`), never from an argument the model wrote.

pub mod apply;
pub mod email;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{Duration, Utc};
use hq_core::handoff::{self, Kind};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::handoffs::{self, NewHandoff};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
use hq_vault::VaultClient;
use serde_json::{Value, json};

pub const TOOL: &str = "handoff";

/// Most staged handoffs at once. More than this is a queue the owner cannot read; the tool says
/// so instead of adding to it.
pub const MAX_STAGED: i64 = 20;

/// The only folder a handoff may file a note into.
const FILING_ROOT: &str = "Notebooks/";

pub fn create_handoff_tools(db: Arc<Database>, vault_path: PathBuf) -> Vec<Box<dyn HqTool>> {
    vec![Box::new(HandoffTool { db, vault_path })]
}

pub struct HandoffTool {
    db: Arc<Database>,
    vault_path: PathBuf,
}

impl HandoffTool {
    pub fn new(db: Arc<Database>, vault_path: PathBuf) -> Self {
        Self { db, vault_path }
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// A plain note path inside the vault's filing folder: markdown, no hidden or HQ-private folder,
/// no way out of the vault.
fn filing_path(rel: &str, what: &str) -> Result<String> {
    let rel = rel.trim().trim_start_matches("./");
    let plain = std::path::Path::new(rel).components().all(|c| match c {
        std::path::Component::Normal(n) => !n.to_string_lossy().starts_with(['.', '_']),
        _ => false,
    });
    if !plain || !rel.starts_with(FILING_ROOT) || !rel.ends_with(".md") {
        bail!("{what} must be a markdown note under {FILING_ROOT}, such as Notebooks/Plans/q4.md");
    }
    Ok(rel.to_string())
}

fn staged_by(args: &Value) -> String {
    match str_arg(args, "_hq_caller_session") {
        Some(s) => format!("helper:{s}"),
        None => "chat".to_string(),
    }
}

fn tainted(args: &Value) -> bool {
    args.get(crate::reminders::tools::TAINTED_SESSION_ARG)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// The checked parts of an email handoff, as the payload kept for the tap and the text the card
/// shows. Recipients and subject are plain or refused (`handoff::clean_address`), and there is no
/// Bcc: the owner sees every address the draft carries.
fn email_parts(args: &Value) -> Result<(Value, String)> {
    let list = |key: &str| -> Vec<&str> {
        args.get(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    };
    let to = handoff::clean_addresses(list("to"), "to").map_err(anyhow::Error::msg)?;
    if to.is_empty() {
        bail!("to is required: at least one address");
    }
    let cc = handoff::clean_addresses(list("cc"), "cc").map_err(anyhow::Error::msg)?;
    let cc: Vec<String> = cc
        .into_iter()
        .filter(|c| !to.iter().any(|t| t.eq_ignore_ascii_case(c)))
        .collect();
    let subject = handoff::clean_subject(str_arg(args, "subject").unwrap_or_default())
        .map_err(anyhow::Error::msg)?;
    let Some(body) = str_arg(args, "body") else {
        bail!("body is required");
    };
    if body.chars().count() > handoff::MAX_EMAIL_BODY {
        bail!(
            "body is longer than {} characters; say it shorter",
            handoff::MAX_EMAIL_BODY
        );
    }
    let view = handoff::email_view(&to, &cc, &subject, body);
    Ok((
        json!({ "to": to, "cc": cc, "subject": subject, "body": body }),
        view,
    ))
}

#[async_trait]
impl HqTool for HandoffTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Leave finished non-code work for the owner's one tap. stage: you built a document or \
         brief as a vault note (note); say what it is, list the choices you made yourself \
         (assumptions), and optionally where Keep files it (target, replace). list shows what \
         waits. For kind email give to, subject and body instead of a note: the owner's tap \
         saves it as a Gmail draft and never sends it. withdraw takes one back. Staging again \
         with the same key replaces your older version. It changes nothing outside the vault."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["stage", "list", "withdraw"]},
                "kind": {"type": "string", "enum": ["document", "research", "email"]},
                "title": {"type": "string", "description": "What the owner is looking at, at most 120 characters."},
                "summary": {"type": "string", "description": "One to three sentences: what is ready and what to check."},
                "note": {"type": "string", "description": "Vault path of the staged note (.md)."},
                "assumptions": {"type": "array", "items": {"type": "string"}, "description": "Choices you made without asking. One short line each."},
                "target": {"type": "string", "description": "Where Keep files the note: a path under Notebooks/. Omit to leave it in place."},
                "replace": {"type": "boolean", "description": "Keep replaces the note already at target (it goes to the trash)."},
                "project": {"type": "string", "description": "Project or client tag."},
                "key": {"type": "string", "description": "Names this piece of work; staging again with it replaces the older version."},
                "to": {"type": "array", "items": {"type": "string"}, "description": "Email only: recipient addresses."},
                "cc": {"type": "array", "items": {"type": "string"}, "description": "Email only: Cc addresses."},
                "subject": {"type": "string", "description": "Email only."},
                "body": {"type": "string", "description": "Email only: plain text, at most 4000 characters."},
                "id": {"type": "string", "description": "For withdraw."}
            },
            "required": ["action"]
        })
    }

    fn category(&self) -> &str {
        "handoff"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("hand off finished work, stage a draft for review, assumptions made, one tap approval")
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "When a task that is not code ends in something the owner must decide (a document, \
             a brief), do not ask mid-run. Pick the sensible default, keep going, list each \
             choice you made in assumptions, and call handoff stage once. Never say it is sent \
             or final: it waits for the owner's tap.",
        )
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        match arg_str(&args, "action").as_str() {
            "stage" => self.stage(&args).await,
            "list" => self.list().await,
            "withdraw" => self.withdraw(&args).await,
            _ => bail!("action must be stage, list or withdraw"),
        }
    }
}

impl HandoffTool {
    /// The note a document or research handoff stages, and where Keep files it: checked against the
    /// vault now, so a tap later has nothing to refuse.
    fn note_parts(&self, args: &Value) -> Result<(String, Option<String>, bool)> {
        let Some(note) = str_arg(args, "note") else {
            bail!("note is required: the vault path of the note you staged");
        };
        let staged_path = filing_path(note, "note")?;
        let target_path = str_arg(args, "target")
            .map(|t| filing_path(t, "target"))
            .transpose()?;
        let replace = args
            .get("replace")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if replace && target_path.is_none() {
            bail!("replace needs a target");
        }
        let vault = VaultClient::new(self.vault_path.clone())?;
        if !vault.note_exists(&staged_path) {
            bail!("there is no note at {staged_path}; write it first, then stage it");
        }
        match (&target_path, replace) {
            (Some(t), _) if t == &staged_path => {
                bail!("target is the staged note itself; leave target out to keep it where it is")
            }
            (Some(t), false) if vault.note_exists(t) => {
                bail!("{t} already exists; pass replace=true to have Keep replace it")
            }
            (Some(t), true) if !vault.note_exists(t) => {
                bail!("replace=true but there is no note at {t}")
            }
            _ => {}
        }
        Ok((staged_path, target_path, replace))
    }

    async fn stage(&self, args: &Value) -> Result<Value> {
        let kind = str_arg(args, "kind")
            .and_then(Kind::parse)
            .ok_or_else(|| anyhow::anyhow!("kind must be document, research or email"))?;
        let Some(title) = str_arg(args, "title") else {
            bail!("title is required");
        };
        if title.chars().count() > handoff::MAX_TITLE {
            bail!("title is longer than {} characters", handoff::MAX_TITLE);
        }
        let Some(summary) = str_arg(args, "summary") else {
            bail!("summary is required: say what is ready and what to check");
        };
        if summary.chars().count() > handoff::MAX_SUMMARY {
            bail!("summary is longer than {} characters", handoff::MAX_SUMMARY);
        }
        let raw: Vec<&str> = args
            .get("assumptions")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let assumptions = handoff::clean_assumptions(raw).map_err(anyhow::Error::msg)?;
        let project = str_arg(args, "project").map(str::to_string);
        if project
            .as_ref()
            .is_some_and(|p| p.chars().count() > handoff::MAX_PROJECT)
        {
            bail!("project is longer than {} characters", handoff::MAX_PROJECT);
        }
        let stage_key = str_arg(args, "key").map(|k| k.chars().take(120).collect::<String>());

        // What differs by kind: where the work sits, what the tap does, what the card shows.
        let (staged_path, target_path, replace, payload, shown, tap) = if kind.is_email() {
            let (payload, view) = email_parts(args)?;
            (
                None,
                None,
                false,
                payload,
                format!("{}\n\n{view}", summary.trim()),
                handoff::EMAIL_TAP_LINE.to_string(),
            )
        } else {
            let (staged, target, replace) = self.note_parts(args)?;
            let tap = handoff::tap_line(target.as_deref(), replace, Some(&staged));
            (
                Some(staged),
                target,
                replace,
                json!({}),
                summary.to_string(),
                tap,
            )
        };

        let tainted_run = tainted(args);
        let new = NewHandoff {
            kind,
            title: title.to_string(),
            summary: summary.to_string(),
            assumptions: assumptions.clone(),
            staged_path: staged_path.clone(),
            target_path,
            replace_target: replace,
            payload,
            project,
            stage_key,
            staged_by: staged_by(args),
            tainted: tainted_run,
        };
        let db = self.db.clone();
        let waiting = {
            let db = db.clone();
            tokio::task::spawn_blocking(move || db.with_conn(handoffs::count_staged)).await??
        };
        // A new version under a key takes its older one's place, so only a new key can overflow.
        if waiting >= MAX_STAGED
            && new
                .stage_key
                .as_deref()
                .is_none_or(|k| !self.key_is_staged(k))
        {
            bail!(
                "{waiting} handoffs already wait for the owner. Do not add more: finish the \
                 task with what you have and tell the owner in your reply"
            );
        }

        // Put the assumptions at the top of the staged note itself, so they travel with it.
        if let Some(note_path) = staged_path.clone() {
            let vault = VaultClient::new(self.vault_path.clone())?;
            let list = assumptions.clone();
            tokio::task::spawn_blocking(move || -> Result<()> {
                let mut n = vault.read_note(&note_path)?;
                let updated = handoff::with_assumptions(&n.content, &list);
                if updated != n.content {
                    n.content = updated;
                    vault.write_note(&note_path, &n)?;
                }
                Ok(())
            })
            .await??;
        }

        let body = handoff::card_body(&shown, &assumptions, &tap, tainted_run);
        let title_s = title.to_string();
        let staged = staged_path.clone();
        let db2 = db.clone();
        let (made, retired) = tokio::task::spawn_blocking(move || -> Result<_> {
            let now = Utc::now().timestamp();
            let (made, older) = db2.with_conn(|c| handoffs::stage(c, &new, now))?;
            let mut item = ValueItem::new(handoff::SOURCE, ValueKind::Proposal, title_s, body)
                .with_dedup_key(format!("{}{}", handoff::DEDUP_PREFIX, made.id))
                .owner_only(true);
            if let Some(staged) = staged {
                item = item.with_file(staged);
            }
            item.expires_at = Some(Utc::now() + Duration::days(handoff::WAIT_DAYS));
            hq_db::value_items::emit(&db2, &item)?;
            let item_id = item.id.clone();
            db2.with_conn(|c| handoffs::set_item(c, &made.id, &item_id))?;
            // The older version's card goes away, and the owner has decided nothing.
            let mut retired = 0;
            for old in older {
                if let Some(old_item) = old.item_id
                    && hq_db::value_items::retire(&db2, &old_item)?
                {
                    retired += 1;
                }
            }
            Ok((made, retired))
        })
        .await??;

        Ok(json!({
            "staged": true,
            "id": made.id,
            "replaced_older_version": retired > 0,
            "note": "It is waiting for the owner's tap in their Inbox. Tell them in one line what \
                     is ready; do not say it is done or sent.",
        }))
    }

    fn key_is_staged(&self, key: &str) -> bool {
        self.db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM handoffs WHERE stage_key = ?1 AND state = 'staged'",
                    [key],
                    |r| r.get::<_, i64>(0),
                )? > 0)
            })
            .unwrap_or(false)
    }

    async fn list(&self) -> Result<Value> {
        let db = self.db.clone();
        let rows = tokio::task::spawn_blocking(move || {
            db.with_conn(|c| handoffs::staged(c, MAX_STAGED as usize))
        })
        .await??;
        Ok(json!({
            "waiting": rows.iter().map(|h| json!({
                "id": h.id,
                "kind": h.kind.as_str(),
                "title": h.title,
                "key": h.stage_key,
                "project": h.project,
            })).collect::<Vec<_>>(),
        }))
    }

    async fn withdraw(&self, args: &Value) -> Result<Value> {
        let Some(id) = str_arg(args, "id").map(str::to_string) else {
            bail!("id is required");
        };
        let db = self.db.clone();
        let done = tokio::task::spawn_blocking(move || -> Result<bool> {
            let Some(h) = db.with_conn(|c| handoffs::get(c, &id))? else {
                return Ok(false);
            };
            let now = Utc::now().timestamp();
            let moved = db.with_conn(|c| {
                handoffs::settle(
                    c,
                    &h.id,
                    hq_core::handoff::State::Superseded,
                    "withdrawn by HQ",
                    now,
                )
            })?;
            if moved && let Some(item) = h.item_id {
                hq_db::value_items::retire(&db, &item)?;
            }
            Ok(moved)
        })
        .await??;
        Ok(json!({ "withdrawn": done }))
    }
}

#[cfg(test)]
mod tests;
