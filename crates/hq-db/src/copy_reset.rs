//! Standing permissions in a database written out from a copy (see [`crate::copy_hold`]): the
//! rules and folders HQ may use without asking.
//!
//! The owner may have taken one back after the copy was made, and the copy cannot say so. So
//! [`set_aside`] ends every one of them and HQ asks again the next time it needs it. The rows as
//! they were are kept in `aside_<table>` tables for one case only: a planned move, whose copy is
//! known to be current, where [`put_back`] restores them. Web sign-ins, pairings and helper tokens
//! are not permissions of this kind and are left as they are.

use anyhow::Result;
use hq_core::types::{ValueItem, ValueKind};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{approval_requests, session_policies, value_items};

const NOTICE_SOURCE: &str = "permissions-reset";
const NOTICE_KEY: &str = "permissions-reset";
/// Marks the events [`set_aside`] adds, so [`put_back`] can take exactly those away.
const ENDED_BY_COPY: &str = r#"{"by":"copy"}"#;

/// One table of permissions. Every statement is fixed text.
struct Table {
    /// Keeps the rows in force as they are now.
    keep: &'static str,
    /// Ends them, the way taking them back does.
    end: &'static str,
    put_back: &'static str,
    kept: &'static str,
    forget: &'static str,
}

macro_rules! table {
    ($table:literal, $in_force:literal, $end:expr) => {
        Table {
            keep: concat!(
                "CREATE TABLE aside_",
                $table,
                " AS SELECT * FROM ",
                $table,
                " WHERE ",
                $in_force
            ),
            end: $end,
            put_back: concat!(
                "INSERT OR REPLACE INTO ",
                $table,
                " SELECT * FROM aside_",
                $table
            ),
            kept: concat!(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'aside_",
                $table,
                "'"
            ),
            forget: concat!("DROP TABLE IF EXISTS aside_", $table),
        }
    };
}

const TABLES: &[Table] = &[
    table!(
        "owner_command_grants",
        "revoked_at IS NULL",
        "UPDATE owner_command_grants SET revoked_at = CAST(strftime('%s','now') AS INTEGER)
          WHERE revoked_at IS NULL"
    ),
    table!(
        "owner_folder_grants",
        "revoked_at IS NULL",
        "UPDATE owner_folder_grants SET revoked_at = CAST(strftime('%s','now') AS INTEGER)
          WHERE revoked_at IS NULL"
    ),
    table!(
        "session_folder_grants",
        "revoked_at IS NULL",
        "UPDATE session_folder_grants SET revoked_at = CAST(strftime('%s','now') AS INTEGER)
          WHERE revoked_at IS NULL"
    ),
    table!(
        "sandbox_grants",
        "state = 'active'",
        "UPDATE sandbox_grants SET state = 'revoked', restart_due = 0,
             revoked_at = CAST(strftime('%s','now') AS INTEGER)
          WHERE state = 'active'"
    ),
    table!(
        "approval_rules",
        "removed_at IS NULL",
        "UPDATE approval_rules SET removed_at = CAST(strftime('%s','now') AS INTEGER),
             removed_why = 'HQ was started from a copy'
          WHERE removed_at IS NULL"
    ),
    // Yeses counted towards a rule HQ would offer.
    table!(
        "approval_rule_progress",
        "1",
        "DELETE FROM approval_rule_progress"
    ),
    table!("fetch_site_grants", "1", "DELETE FROM fetch_site_grants"),
    table!(
        "fetch_trusted_domains",
        "1",
        "DELETE FROM fetch_trusted_domains"
    ),
    table!(
        "job_cards",
        "ended_at IS NULL",
        "UPDATE job_cards SET ended_at = CAST(strftime('%s','now') AS INTEGER),
             ended_why = 'HQ was started from a copy'
          WHERE ended_at IS NULL"
    ),
    table!(
        "charters",
        "ended_at IS NULL",
        "UPDATE charters SET ended_at = CAST(strftime('%s','now') AS INTEGER),
             ended_why = 'HQ was started from a copy', next_wake_at = NULL
          WHERE ended_at IS NULL"
    ),
    table!(
        "skip_permissions",
        "ended_at IS NULL",
        "UPDATE skip_permissions SET ended_at = CAST(strftime('%s','now') AS INTEGER),
             ended_why = 'off'
          WHERE ended_at IS NULL"
    ),
    table!(
        "machine_read_grants",
        "revoked_at IS NULL",
        "UPDATE machine_read_grants SET revoked_at = CAST(strftime('%s','now') AS INTEGER)
          WHERE revoked_at IS NULL"
    ),
    table!("desk_grants", "1", "DELETE FROM desk_grants"),
    table!(
        "full_passes",
        "ended_at IS NULL",
        "UPDATE full_passes SET ended_at = CAST(strftime('%s','now') AS INTEGER)
          WHERE ended_at IS NULL"
    ),
    table!("full_pass_asks", "1", "DELETE FROM full_pass_asks"),
];

/// Approvals given and not yet used, and the commands allowed to one helper. Both are ended by the
/// code that owns them, so only the copy of the rows is here.
const OWNED_ELSEWHERE: [Table; 2] = [
    table!(
        "value_items",
        "state = 'engaged' AND engagement = 'approved'",
        ""
    ),
    table!("session_policies", "1", ""),
];

/// Ends a helper's approval to run with its sandbox off, as taking it back does.
const END_UNSANDBOXED: &str = "INSERT INTO harness_session_events
        (session_id, kind, actor, goal, done_criteria, detail)
    SELECT s.id, 'unsandboxed_ended', 'hq', s.goal, s.done_criteria, ?1 FROM harness_sessions s
     WHERE (SELECT e.kind FROM harness_session_events e
             WHERE e.session_id = s.id
               AND e.kind IN ('unsandboxed_approved', 'unsandboxed_ended')
             ORDER BY e.id DESC LIMIT 1) = 'unsandboxed_approved'";

/// Ends every standing permission, keeping what was there for [`put_back`]. Anything kept by an
/// earlier restore is forgotten first: it was never put back, so it stays ended. Returns how many
/// permissions ended. Runs on the caller's transaction.
pub(crate) fn set_aside(conn: &Connection) -> Result<usize> {
    for table in TABLES.iter().chain(&OWNED_ELSEWHERE) {
        conn.execute(table.forget, [])?;
        conn.execute(table.keep, [])?;
    }
    let mut ended = 0;
    for table in TABLES {
        ended += conn.execute(table.end, [])?;
    }
    ended += approval_requests::revoke_unspent_on(conn)?;
    ended += session_policies::forget_approved_commands(conn)?;
    ended += conn.execute(END_UNSANDBOXED, params![ENDED_BY_COPY])?;
    value_items::dismiss_open_by_dedup_on(conn, NOTICE_SOURCE, NOTICE_KEY)?;
    if ended > 0 {
        let mut item = ValueItem::new(
            NOTICE_SOURCE,
            ValueKind::Fyi,
            "HQ will ask before using old permissions",
            "HQ was started from a copy, which cannot know what you took back after it was made. \
             So the rules, folders, sites and passes you had allowed are cleared, and HQ asks again \
             when it needs one."
                .to_string(),
        );
        item.dedup_key = Some(NOTICE_KEY.to_string());
        item.expires_at = None;
        value_items::insert_on(conn, &item)?;
    }
    Ok(ended)
}

/// Restores what the latest [`set_aside`] ended, for a copy known to be current. Runs on the
/// caller's transaction.
pub(crate) fn put_back(conn: &Connection) -> Result<()> {
    let mut any = false;
    for table in TABLES.iter().chain(&OWNED_ELSEWHERE) {
        if conn
            .query_row(table.kept, [], |_| Ok(()))
            .optional()?
            .is_none()
        {
            continue;
        }
        any = true;
        conn.execute(table.put_back, [])?;
        conn.execute(table.forget, [])?;
    }
    if any {
        conn.execute(
            "DELETE FROM harness_session_events WHERE kind = 'unsandboxed_ended' AND detail = ?1",
            params![ENDED_BY_COPY],
        )?;
        value_items::dismiss_open_by_dedup_on(conn, NOTICE_SOURCE, NOTICE_KEY)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "copy_reset_tests.rs"]
mod tests;
