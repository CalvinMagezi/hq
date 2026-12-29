//! The one Needs you item for a skill change that widens what the skill may do (the item itself is
//! built in `hq_tools::skills::hold`, which `skill_manage` also uses).
//!
//! Nearly every change the review makes goes live without anyone being asked. The rare one
//! that does not (wording that skips a check, a removed safety rule, a network command,
//! credentials or an address, a big rewrite, a broken fixture, or `skills_write_approval`)
//! waits in `skills/_proposed/<name>/` with an `action_needed` item the owner answers in the
//! inbox on the phone or the web: Approve puts it live, Decline drops the proposal. The
//! item's key names the proposal's hash, so an answer can only apply the text that was shown.

use std::path::Path;

use anyhow::{Result, bail};
use hq_db::Database;
use hq_tools::skill_audit::audit_history;
use hq_tools::skill_model::parse::parse_skill;
use hq_tools::skills::approve_proposed_skill;
use hq_tools::skills::hold::parse_key;
pub use hq_tools::skills::hold::{Ask, HOLD_SOURCE, emit, retire_resolved};
use hq_tools::skills::reject_proposed_skill;

use super::{Applied, text_sha};

fn proposal_text(skills_dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(skills_dir.join("_proposed").join(name).join("SKILL.md")).ok()
}

/// Whether a change the review staged is older than the live skill. A `skill_manage` draft has
/// no run id and is the owner's to judge as it stands.
fn overtaken(skills_dir: &Path, name: &str, text: &str) -> bool {
    let sha = text_sha(text);
    let staged_by_review = audit_history(skills_dir, name)
        .iter()
        .any(|e| e.sha256 == sha && e.run_id.is_some());
    staged_by_review
        && parse_skill(&skills_dir.join("_proposed"), name)
            .zip(parse_skill(skills_dir, name))
            .is_some_and(|(p, l)| p.provenance.version <= l.provenance.version)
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
    if answer == Answer::Approve && overtaken(&skills_dir, name, &text) {
        bail!(
            "{name} has changed since this request was made, so approving it would undo that; \
             decline it, or ask HQ to make the change again"
        );
    }
    match answer {
        Answer::Approve => approve_proposed_skill(&skills_dir, name).map(|_| ()),
        Answer::Decline => reject_proposed_skill(&skills_dir, name),
    }
}
