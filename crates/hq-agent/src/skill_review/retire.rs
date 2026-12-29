//! Sets aside skills the review made that nobody has loaded in two months.
//!
//! Each skill costs a catalog line in every prompt, so one that is never used is only noise to
//! choose from. Setting aside is not deleting: the skill leaves the catalog and auto-loading,
//! `load_skill` still finds it by name, and reverting it brings it back. Only skills the review
//! minted are touched, never one the owner wrote or adopted and never a built-in, and only when
//! the load records go back far enough to show it went unused.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::skill_invocations::{loaded_within, records_older_than};
use hq_tools::skill_audit::{AuditEntry, Disposition, append_audit, audit_history};
use hq_tools::skill_edit::set_aside;
use hq_tools::skill_model::parse::{list_skills, parse_skill};
use hq_tools::skill_model::shipped;

use super::{REVIEWER, VALUE_SOURCE};

const UNUSED_DAYS: u32 = 60;
const GAP: Duration = Duration::from_secs(24 * 60 * 60);

static LAST: Mutex<Option<Instant>> = Mutex::new(None);

/// Runs [`retire`] at most once a day per process; a failure is a log line.
pub(super) fn run_throttled(vault_path: &Path, db: &Database) {
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < GAP) {
            return;
        }
        *last = Some(Instant::now());
    }
    // With approval on, every change to a skill is the owner's to make.
    let automatic =
        hq_core::config::HqConfig::load_cached().is_ok_and(|c| !c.governance.skills_write_approval);
    if !automatic {
        return;
    }
    if let Err(e) = retire(vault_path, db) {
        tracing::warn!(%e, "unused skills were not set aside");
    }
}

/// Sets aside what has gone unused, with one quiet FYI naming them. Returns the names.
pub(super) fn retire(vault_path: &Path, db: &Database) -> Result<Vec<String>> {
    if !db.with_conn(|c| records_older_than(c, UNUSED_DAYS))? {
        return Ok(Vec::new());
    }
    let skills_dir = hq_core::skills_dir(vault_path);
    let now = chrono::Utc::now();
    let cutoff = (now - chrono::Duration::days(i64::from(UNUSED_DAYS))).to_rfc3339();
    let today = now.format("%Y-%m-%d").to_string();
    let mut gone = Vec::new();
    for meta in list_skills(&skills_dir) {
        let name = meta.name;
        let minted =
            parse_skill(&skills_dir, &name).is_some_and(|s| s.provenance.minted_by == REVIEWER);
        if !minted || shipped::is_active(&name) {
            continue;
        }
        // Made, changed or put back lately, or older than the audit trail can say.
        let history = audit_history(&skills_dir, &name);
        if history.is_empty() || history.iter().any(|e| e.ts > cutoff) {
            continue;
        }
        if db.with_conn(|c| loaded_within(c, &name, UNUSED_DAYS))? {
            continue;
        }
        let text = match set_aside(&skills_dir, &name, &today) {
            Ok(text) => text,
            Err(e) => {
                tracing::warn!(%e, skill = %name, "could not set a skill aside");
                continue;
            }
        };
        let version = parse_skill(&skills_dir, &name).map_or(1, |s| s.provenance.version);
        let mut entry = AuditEntry::new(&name, version, &text, Disposition::Adopted);
        entry.reason = format!("set aside: not loaded in {UNUSED_DAYS} days");
        append_audit(&skills_dir, &entry)?;
        gone.push(name);
    }
    if !gone.is_empty() {
        let item = ValueItem::new(
            VALUE_SOURCE,
            ValueKind::Fyi,
            format!("Unused skills set aside: {}", gone.len()),
            format!(
                "Not loaded in {UNUSED_DAYS} days: {}.\n\nNothing was deleted. Ask HQ to revert \
                 a skill, or run `hq skills revert <name>`, to bring it back.",
                gone.join(", ")
            ),
        )
        .with_dedup_key(format!("skills-set-aside:{today}"));
        hq_db::value_items::emit_at(vault_path, &item)?;
    }
    Ok(gone)
}
