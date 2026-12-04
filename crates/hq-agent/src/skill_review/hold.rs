//! The one Needs you item for a skill change that widens what the skill may do.
//!
//! Nearly every change the review makes goes live without anyone being asked. The rare one
//! that does not (wording that skips a check, a removed safety rule, a network command,
//! credentials or an address, a big rewrite, a broken fixture, or `skills_write_approval`)
//! waits in `skills/_proposed/<name>/` with an `action_needed` item the owner answers in the
//! inbox on the phone or the web: Approve puts it live, Decline drops the proposal. The
//! item's key names the proposal's hash, so an answer can only apply the text that was shown.

use std::path::Path;

use anyhow::{Result, bail};
use hq_core::types::{ValueItem, ValueKind, ValueState};
use hq_db::Database;
use hq_tools::skills::{approve_proposed_skill, reject_proposed_skill};

use super::{Applied, text_sha};

/// `value_items.source_task` of the ask. Not a tip: it is HQ's own request, counted in Needs you
/// and never silenced with the tips, but it never buzzes (`web_push::alerts_owner`).
pub const HOLD_SOURCE: &str = "skill_hold";
const KEY_PREFIX: &str = "skill-hold:";
const HASH_CHARS: usize = 12;

/// What an ask says; built from a change the review just staged or one triage re-screened.
pub(super) struct Ask<'a> {
    pub name: &'a str,
    pub reason: &'a str,
    pub why: &'a [String],
    pub excerpt: &'a str,
    pub sha: &'a str,
}

fn key(name: &str, sha: &str) -> String {
    format!("{KEY_PREFIX}{name}:{}", &sha[..HASH_CHARS.min(sha.len())])
}

/// `(skill name, hash prefix)` from an ask's key.
fn parse_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix(KEY_PREFIX)?.split_once(':')
}

fn proposal_text(skills_dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(skills_dir.join("_proposed").join(name).join("SKILL.md")).ok()
}

pub(super) fn emit(db: &Database, ask: &Ask) -> Result<()> {
    let why = if ask.why.is_empty() {
        "it needs your say".to_string()
    } else {
        ask.why.join("; ")
    };
    let body = format!(
        "{reason}\n\nIt waits for you because it {why}.\n\nWhat it adds:\n{excerpt}\n\n\
         Approve to use it, or Decline to drop it. Nothing is lost either way: the current \
         version stays in the skill's archive.",
        reason = ask.reason,
        excerpt = ask.excerpt,
    );
    let item = ValueItem::new(
        HOLD_SOURCE,
        ValueKind::ActionNeeded,
        format!("Skill change needs your OK: {}", ask.name),
        body,
    )
    .with_dedup_key(key(ask.name, ask.sha));
    hq_db::value_items::emit(db, &item)
}

/// The asks for changes the review just staged.
pub(super) fn ask(vault_path: &Path, waiting: &[&Applied]) {
    let db_path = vault_path.join("_data").join("vault.db");
    let db = match Database::open(&db_path) {
        Ok(db) => db,
        Err(e) => {
            tracing::warn!(%e, "skill review: could not open the database for an ask");
            return;
        }
    };
    for a in waiting {
        let ask = Ask {
            name: &a.name,
            reason: &a.reason,
            why: &a.why_held,
            excerpt: &a.excerpt,
            sha: &a.sha,
        };
        if let Err(e) = emit(&db, &ask) {
            tracing::warn!(%e, skill = %a.name, "skill review: ask failed");
        }
    }
    retire_resolved(&db, &hq_core::skills_dir(vault_path));
}

/// Takes an ask off the inbox once what it shows is gone: approved or rejected from the command
/// line, or replaced by a newer proposal for the same skill.
pub(super) fn retire_resolved(db: &Database, skills_dir: &Path) {
    for state in [
        ValueState::Pending,
        ValueState::Routed,
        ValueState::Delivered,
    ] {
        let Ok(items) = hq_db::value_items::list_by_state(db, state) else {
            continue;
        };
        for item in items.iter().filter(|i| i.source_task == HOLD_SOURCE) {
            let current =
                item.dedup_key
                    .as_deref()
                    .and_then(parse_key)
                    .is_some_and(|(name, hash)| {
                        proposal_text(skills_dir, name)
                            .is_some_and(|t| text_sha(&t).starts_with(hash))
                    });
            if !current && let Err(e) = hq_db::value_items::retire(db, &item.id) {
                tracing::warn!(%e, "skill review: could not retire a settled ask");
            }
        }
    }
}

/// What the owner did with an ask. Putting it away without deciding (Dismiss) is neither: the
/// proposal stays staged and the item leaves the inbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Approve,
    Decline,
}

/// Applies the owner's answer to an ask: Approve puts the proposal live, Decline drops it. A
/// no-op for any other item, and safe to repeat. An ask whose proposal has since changed is
/// refused for Approve, so an answer never applies text the owner was not shown.
pub fn answer_hold(vault_path: &Path, db: &Database, val_id: &str, answer: Answer) -> Result<()> {
    let found = hq_db::value_items::source_and_key(db, val_id)?;
    let Some((source, dedup)) = found else {
        return Ok(());
    };
    if source != HOLD_SOURCE {
        return Ok(());
    }
    let Some((name, hash)) = parse_key(&dedup) else {
        return Ok(());
    };
    let skills_dir = hq_core::skills_dir(vault_path);
    let Some(text) = proposal_text(&skills_dir, name) else {
        // Settled elsewhere already (the command line, or a newer proposal took its place).
        return Ok(());
    };
    if !text_sha(&text).starts_with(hash) {
        if answer == Answer::Approve {
            bail!(
                "the proposal for {name} changed after this request was made; \
                 look at the newer request"
            );
        }
        return Ok(());
    }
    match answer {
        Answer::Approve => approve_proposed_skill(&skills_dir, name).map(|_| ()),
        Answer::Decline => reject_proposed_skill(&skills_dir, name),
    }
}
