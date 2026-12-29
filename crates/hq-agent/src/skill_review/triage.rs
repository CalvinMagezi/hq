//! Re-screens what the review held for a reason that is no longer a reason.
//!
//! An earlier version held every change from a session that read anything from outside, and
//! every new skill, for the owner to approve with a command on a laptop. Most of what piled up
//! in `skills/_proposed/` is harmless. Triage reads each proposal the review staged, judges it
//! the way a fresh change is judged (`Review::hold_reasons`), applies the ones that widen
//! nothing and raises a Needs you item for the rest. It only touches proposals the review itself
//! staged, matched to their audit line by hash, and it never deletes one: a proposal that is out
//! of date, or waiting its turn, is left where it is and reported.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use hq_db::Database;
use hq_tools::skill_audit::{AuditEntry, Disposition, append_audit, audit_all};
use hq_tools::skill_edit::{is_managed, write_live};
use hq_tools::skill_model::fixtures::candidate_failures;
use hq_tools::skill_model::parse::parse_skill;
use hq_tools::skills::{added_text, blocks_adoption, holds_for_review, security_flags, widening};

use super::hold::{self, Ask};
use super::{
    Applied, Change, EXCERPT_CHARS, HELD_APPROVAL_ON, HELD_FLAGGED, MAX_NEW_SKILLS_PER_DAY, clip,
    created_today, notify_live, text_sha,
};

/// `run_id` on the audit line of a change triage applied.
const TRIAGE_RUN: &str = "triage";
const GAP: Duration = Duration::from_secs(10 * 60);

/// What one pass did, by skill name.
#[derive(Debug, Default, PartialEq)]
pub struct Triage {
    /// Went live.
    pub applied: Vec<String>,
    /// Needs the owner: a Needs you item was raised.
    pub asked: Vec<String>,
    /// A new skill that would pass but waits: only a few new skills go live a day.
    pub queued: Vec<String>,
    /// Out of date: the live skill moved on since the proposal was made. Left in place.
    pub stale: Vec<String>,
    /// Not staged by the review (or its audit line is gone). Left in place.
    pub left: Vec<String>,
}

static LAST: Mutex<Option<Instant>> = Mutex::new(None);

/// Runs [`triage`] at most every ten minutes per process; every failure is a log line.
pub(super) fn run_throttled(vault_path: &Path) {
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < GAP) {
            return;
        }
        *last = Some(Instant::now());
    }
    // An unreadable config holds everything, as the review does.
    let write_approval = hq_core::config::HqConfig::load_cached()
        .map_or(true, |c| c.governance.skills_write_approval);
    match triage(vault_path, write_approval, false) {
        Ok(t) if t != Triage::default() => tracing::info!(?t, "skill triage"),
        Ok(_) => {}
        Err(e) => tracing::warn!(%e, "skill triage skipped"),
    }
}

fn proposal_names(skills_dir: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(skills_dir.join("_proposed")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = dir
        .flatten()
        .filter(|e| e.path().join("SKILL.md").is_file())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();
    names
}

/// Judge every staged proposal; with `dry_run` nothing is written or raised and the result says
/// what would happen.
pub fn triage(vault_path: &Path, write_approval: bool, dry_run: bool) -> Result<Triage> {
    let skills_dir = hq_core::skills_dir(vault_path);
    let names = proposal_names(&skills_dir);
    let mut out = Triage::default();
    if names.is_empty() && dry_run {
        return Ok(out);
    }
    let db = Database::open(&vault_path.join("_data").join("vault.db"))?;
    if names.is_empty() {
        // A request whose proposal was settled elsewhere still has to leave the inbox.
        hold::retire_resolved(&db, &skills_dir);
        return Ok(out);
    }
    let audit = audit_all(&skills_dir);
    let proposed_root = skills_dir.join("_proposed");
    let mut new_today = created_today(&skills_dir);
    let mut went_live: Vec<Applied> = Vec::new();

    // Oldest first, so what waited longest goes first when the daily cap bites.
    let mut work: Vec<(String, String, AuditEntry)> = Vec::new();
    for name in names {
        let Ok(text) = std::fs::read_to_string(proposed_root.join(&name).join("SKILL.md")) else {
            continue;
        };
        let sha = text_sha(&text);
        match audit.iter().rev().find(|e| {
            e.name == name
                && e.disposition == Disposition::Held
                && e.sha256 == sha
                && e.run_id.is_some()
        }) {
            Some(entry) => work.push((name, text, entry.clone())),
            None => out.left.push(name),
        }
    }
    work.sort_by(|a, b| a.2.ts.cmp(&b.2.ts));

    for (name, text, entry) in work {
        let live = std::fs::read_to_string(skills_dir.join(&name).join("SKILL.md")).ok();
        if live.is_some() && !is_managed(&skills_dir, &name) {
            out.left.push(name);
            continue;
        }
        if live.is_some() {
            let newer = parse_skill(&proposed_root, &name)
                .zip(parse_skill(&skills_dir, &name))
                .is_some_and(|(p, l)| p.provenance.version > l.provenance.version);
            if !newer {
                out.stale.push(name);
                continue;
            }
        }
        let flags = security_flags(&added_text(live.as_deref(), &text));
        if blocks_adoption(&flags) {
            out.left.push(name);
            continue;
        }
        let mut why = Vec::new();
        if write_approval {
            why.push(HELD_APPROVAL_ON.to_string());
        }
        why.extend(widening(live.as_deref(), &text));
        if holds_for_review(&flags) {
            why.push(HELD_FLAGGED.to_string());
        }
        why.extend(
            candidate_failures(&skills_dir, &name, &text)
                .into_iter()
                .map(|f| format!("a fixture fails: {f}")),
        );

        let sha = text_sha(&text);
        let excerpt = clip(
            &hq_core::redact::redact_secrets(&added_text(live.as_deref(), &text)),
            EXCERPT_CHARS,
        );
        if !why.is_empty() {
            if !dry_run {
                hold::emit(
                    &db,
                    &Ask {
                        name: &name,
                        reason: &entry.reason,
                        why: &why,
                        excerpt: &excerpt,
                        sha: &sha,
                    },
                )?;
            }
            out.asked.push(name);
            continue;
        }
        if live.is_none() && new_today >= MAX_NEW_SKILLS_PER_DAY {
            out.queued.push(name);
            continue;
        }
        if !dry_run && let Err(e) = adopt(&skills_dir, &name, &text, entry.version) {
            tracing::warn!(%e, skill = %name, "skill triage could not apply a proposal");
            out.left.push(name);
            continue;
        }
        if live.is_none() {
            new_today += 1;
        }
        went_live.push(Applied {
            name: name.clone(),
            change: if live.is_some() {
                Change::Patched
            } else {
                Change::Created
            },
            reason: entry.reason.clone(),
            held: false,
            flags: Vec::new(),
            why_held: Vec::new(),
            excerpt,
            sha,
            path: None,
        });
        out.applied.push(name);
    }

    if !dry_run {
        hold::retire_resolved(&db, &skills_dir);
        if !went_live.is_empty() {
            let live: Vec<&Applied> = went_live.iter().collect();
            notify_live(vault_path, &live);
        }
    }
    Ok(out)
}

/// Put a proposal live, then take it out of `_proposed/`. The old text is archived first, so
/// `hq skills revert` undoes it.
fn adopt(skills_dir: &Path, name: &str, text: &str, version: u32) -> Result<()> {
    write_live(skills_dir, name, text)?;
    let dir = skills_dir.join("_proposed").join(name);
    let _ = std::fs::remove_file(dir.join("SKILL.md"));
    let _ = std::fs::remove_file(dir.join(hq_tools::skills::PROPOSAL_FILE));
    let _ = std::fs::remove_dir(&dir);
    let mut entry = AuditEntry::new(name, version, text, Disposition::Adopted);
    entry.run_id = Some(TRIAGE_RUN.to_string());
    entry.reason = "re-screened after being held for an outside-content session: it widens nothing"
        .to_string();
    append_audit(skills_dir, &entry)
}
