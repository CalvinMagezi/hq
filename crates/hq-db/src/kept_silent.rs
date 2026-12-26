//! Items about a computer that has not answered ([`hq_core::types::HOST_SILENT_SOURCE`]), one per
//! computer. They leave when it answers again or is removed, a dismissed one included, so a later
//! silence can be raised again.

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::types::HOST_SILENT_SOURCE;
use std::collections::HashSet;

use crate::Database;

/// Expires every open item for a computer in `answered`, whose dedup key is `key(host)`.
pub fn settle(
    db: &Database,
    key: &dyn Fn(&str) -> String,
    answered: &HashSet<String>,
    now: DateTime<Utc>,
) -> Result<usize> {
    crate::host_behind::settle_source(db, HOST_SILENT_SOURCE, key, "host_answered", answered, now)
}
