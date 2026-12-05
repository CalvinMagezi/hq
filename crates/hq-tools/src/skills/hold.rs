//! The one Needs you item for a skill change that waits for the owner.
//!
//! Two writers raise it: the post-session skill review (a change that widens what a skill may do,
//! `hq-agent::skill_review`) and `skill_manage` when `governance.skills_write_approval` stages a
//! change. Both leave the text in `skills/_proposed/<name>/SKILL.md`, and the item's key names that
//! text's hash, so an answer from the phone or the web can only apply what was shown.

use std::path::Path;

use anyhow::Result;
use hq_core::redact::redact_secrets;
use hq_core::types::{ValueItem, ValueKind, ValueState};
use hq_db::Database;

use super::added_text;
use crate::skill_audit::{AuditEntry, Disposition};

/// `value_items.source_task` of the ask. Not a tip: it is HQ's own request, counted in Needs you
/// and never silenced with the tips, but it never buzzes (`web_push::alerts_owner`).
pub const HOLD_SOURCE: &str = "skill_hold";
const KEY_PREFIX: &str = "skill-hold:";
const HASH_CHARS: usize = 12;
/// How much of a staged change the item shows. Longer text is cut and says so.
const SHOWN_CHARS: usize = 3_000;

/// What an ask says.
pub struct Ask<'a> {
    pub name: &'a str,
    pub reason: &'a str,
    pub why: &'a [String],
    pub excerpt: &'a str,
    pub sha: &'a str,
}

/// The hash a proposal's text is known by.
pub fn text_sha(text: &str) -> String {
    AuditEntry::new("", 0, text, Disposition::Held).sha256
}

fn key(name: &str, sha: &str) -> String {
    format!("{KEY_PREFIX}{name}:{}", &sha[..HASH_CHARS.min(sha.len())])
}

/// `(skill name, hash prefix)` from an ask's key.
pub fn parse_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix(KEY_PREFIX)?.split_once(':')
}

pub fn emit(db: &Database, ask: &Ask) -> Result<()> {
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

/// The ask for a change `skill_manage` just staged, with the text as it will go live: the lines
/// that are new against the live skill, or the whole text of a new one.
pub fn ask_for_staged(db: &Database, skills_dir: &Path, name: &str) -> Result<()> {
    let staged = skills_dir.join("_proposed").join(name).join("SKILL.md");
    let Ok(text) = std::fs::read_to_string(&staged) else {
        return Ok(());
    };
    let live = std::fs::read_to_string(skills_dir.join(name).join("SKILL.md")).ok();
    let shown = redact_secrets(&added_text(live.as_deref(), &text));
    let excerpt = match shown.char_indices().nth(SHOWN_CHARS) {
        Some((cut, _)) => format!(
            "{}\n[cut here: read the rest in skills/_proposed/{name}/SKILL.md before approving]",
            &shown[..cut]
        ),
        None => shown,
    };
    let kind = if live.is_some() {
        "a change to"
    } else {
        "the new skill"
    };
    let asked = emit(
        db,
        &Ask {
            name,
            reason: &format!("HQ's chat wrote {kind} \"{name}\"."),
            why: &["was written while skill changes need your approval".to_string()],
            excerpt: &excerpt,
            sha: &text_sha(&text),
        },
    );
    // A newer change for the same skill replaces the older request.
    retire_resolved(db, skills_dir);
    asked
}

fn proposal_text(skills_dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(skills_dir.join("_proposed").join(name).join("SKILL.md")).ok()
}

/// Takes an ask off the inbox once what it shows is gone: approved or rejected from the command
/// line, or replaced by a newer proposal for the same skill.
pub fn retire_resolved(db: &Database, skills_dir: &Path) {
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
