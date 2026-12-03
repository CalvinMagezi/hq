//! The hook through which a helper's report reaches the session that delegated it.
//!
//! The message to the parent lives in `a2a`, which sits above this module. `a2a` installs it once
//! (`a2a::install_delegation`); `report_blocked` then calls through here instead of naming `a2a`.

use anyhow::Result;
use hq_db::Database;
use hq_db::harness_sessions_registry::HarnessSessionRow;
use std::sync::OnceLock;

/// What `a2a` installs: the database, the reporting session, what happened and the helper's words.
pub type ParentReporter = fn(&Database, &HarnessSessionRow, &str, &str) -> Result<Option<i64>>;

static REPORTER: OnceLock<ParentReporter> = OnceLock::new();

/// Installs the reporter. The first call wins; a later one is ignored.
pub fn install_parent_reporter(reporter: ParentReporter) {
    let _ = REPORTER.set(reporter);
}

/// Tells `child`'s parent, or `None` when no reporter is installed (a caller then files an inbox
/// item instead, so the report is never lost).
pub(crate) fn report_to_parent(
    db: &Database,
    child: &HarnessSessionRow,
    event: &str,
    note: &str,
) -> Option<Result<Option<i64>>> {
    REPORTER.get().map(|report| report(db, child, event, note))
}
