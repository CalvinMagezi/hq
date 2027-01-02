//! Connections in a database that was written out from a copy: a backup that was restored, or a
//! standby's live copy that takes over.
//!
//! A copy is as old as the last time it was made, and the machine it came from may be off or out
//! of reach. The owner may have disconnected an app or revoked an agent key since, and nothing in
//! the copy can say so. Rather than bring that access back, every connection in such a database is
//! **held**: its tokens and key are kept, it gets nothing, and the owner turns it back on with one
//! press. A connection made after the copy is simply unknown here and connects again.
//!
//! The rules and folders HQ may use without asking are ended at the same time (`copy_reset`).
//!
//! The one copy that is known to be current is the last backup of a planned move, taken after the
//! old hub stopped. [`release`] lifts the holds that restore placed and puts those back.

use std::path::Path;

use anyhow::{Context, Result};
use hq_core::types::{ValueItem, ValueKind};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::{actors, copy_reset, value_items, write_tx};

/// Held by the latest restore. A planned move lifts these.
const NEW: &str = "copy";
/// Already held when the copy was made, and still unanswered. Only the owner lifts these.
const KEPT: &str = "kept";

const NOTICE_SOURCE: &str = "connections-held";
const NOTICE_KEY: &str = "connections-held";
const NAMES_SHOWN: usize = 6;

/// How many connections are waiting for the owner.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Held {
    /// claude.ai and other OAuth connections.
    pub connections: usize,
    /// Outside agents with a key of their own, not counting ones already paused.
    pub agent_keys: usize,
    /// Keys for apps that read notes ([`crate::app_notes`]).
    pub app_keys: usize,
    /// Standing permissions [`hold`] ended. Only [`hold`] counts them.
    pub permissions: usize,
}

impl Held {
    pub fn any(&self) -> bool {
        self.connections + self.agent_keys + self.app_keys + self.permissions > 0
    }

    /// What is waiting, in plain words, for a command line.
    pub fn sentence(&self) -> String {
        let mut said = Vec::new();
        if self.connections + self.agent_keys > 0 {
            said.push(format!(
                "{} connected app(s) and {} agent key(s) are on hold, because a copy cannot know \
                 what you disconnected after it was made. Turn each back on in Activity, Who can \
                 get in, or with `hq connector resume <id>`.",
                self.connections, self.agent_keys
            ));
        }
        if self.app_keys > 0 {
            said.push(format!(
                "{} key(s) for apps that read notes are on hold for the same reason. Remove each \
                 in Settings, Apps that read notes, and make a new one.",
                self.app_keys
            ));
        }
        if self.permissions > 0 {
            said.push(
                "The rules, folders, sites and passes you had allowed are cleared, and HQ asks \
                 again when it needs one."
                    .to_string(),
            );
        }
        said.join(" ")
    }
}

fn names(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT CASE WHEN trim(label) = '' THEN client_name ELSE label END
           FROM mcp_oauth_grants WHERE hold IS NOT NULL AND revoked_at IS NULL
         UNION ALL
         SELECT label FROM principals WHERE hold IS NOT NULL AND state = 'active'
         UNION ALL
         SELECT name FROM app_note_keys WHERE hold IS NOT NULL",
    )?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn held(conn: &Connection) -> Result<Held> {
    let count = |sql: &str| -> Result<usize> {
        let n: i64 = conn.query_row(sql, [], |r| r.get(0))?;
        Ok(usize::try_from(n).unwrap_or(0))
    };
    Ok(Held {
        connections: count(
            "SELECT COUNT(*) FROM mcp_oauth_grants WHERE hold IS NOT NULL AND revoked_at IS NULL",
        )?,
        agent_keys: count(
            "SELECT COUNT(*) FROM principals WHERE hold IS NOT NULL AND state = 'active'",
        )?,
        app_keys: count("SELECT COUNT(*) FROM app_note_keys WHERE hold IS NOT NULL")?,
        permissions: 0,
    })
}

/// Takes the notice away once nothing is held, and writes it again when something is.
fn tell(conn: &Connection) -> Result<()> {
    value_items::dismiss_open_by_dedup_on(conn, NOTICE_SOURCE, NOTICE_KEY)?;
    let mut names = names(conn)?;
    if names.is_empty() {
        return Ok(());
    }
    let more = names.len().saturating_sub(NAMES_SHOWN);
    names.truncate(NAMES_SHOWN);
    let mut listed = names.join(", ");
    if more > 0 {
        listed.push_str(&format!(" and {more} more"));
    }
    let how = if held(conn)?.app_keys > 0 {
        " A key for an app that reads notes cannot be turned back on: remove it in Settings, Apps \
         that read notes, and make a new one."
    } else {
        ""
    };
    let mut item = ValueItem::new(
        NOTICE_SOURCE,
        ValueKind::Fyi,
        "Connected apps are on hold",
        format!(
            "HQ was started from a copy, which cannot know what you disconnected after it was \
             made. Nothing gets in through these until you turn them back on in Activity, Who can \
             get in: {listed}.{how}"
        ),
    );
    item.dedup_key = Some(NOTICE_KEY.to_string());
    item.expires_at = None;
    value_items::insert_on(conn, &item)
}

/// Holds every connection that could get in, and drops what was half way to becoming one: approved
/// codes, waiting consent requests and an open window.
pub fn hold(conn: &Connection) -> Result<Held> {
    let tx = write_tx::immediate(conn)?;
    for sql in [
        "UPDATE mcp_oauth_grants SET hold = ?2 WHERE hold = ?1",
        "UPDATE principals SET hold = ?2 WHERE hold = ?1",
        "UPDATE app_note_keys SET hold = ?2 WHERE hold = ?1",
    ] {
        tx.execute(sql, params![NEW, KEPT])?;
    }
    tx.execute(
        "UPDATE mcp_oauth_grants SET hold = ?1 WHERE hold IS NULL AND revoked_at IS NULL",
        params![NEW],
    )?;
    tx.execute(
        "UPDATE principals SET hold = ?1 WHERE hold IS NULL AND state != 'revoked'",
        params![NEW],
    )?;
    tx.execute(
        "UPDATE app_note_keys SET hold = ?1 WHERE hold IS NULL",
        params![NEW],
    )?;
    tx.execute("DELETE FROM mcp_oauth_codes WHERE used = 0", [])?;
    tx.execute("DELETE FROM mcp_oauth_requests", [])?;
    tx.execute("DELETE FROM mcp_connector_arming", [])?;
    let permissions = copy_reset::set_aside(&tx)?;
    tell(&tx)?;
    let done = Held {
        permissions,
        ..held(&tx)?
    };
    tx.commit()?;
    Ok(done)
}

/// Lifts the holds the latest restore placed, for a copy known to be current. Holds the owner had
/// not answered before the copy was made stay. Returns what is still held.
pub fn release(conn: &Connection) -> Result<Held> {
    let tx = write_tx::immediate(conn)?;
    tx.execute(
        "UPDATE mcp_oauth_grants SET hold = NULL WHERE hold = ?1",
        params![NEW],
    )?;
    tx.execute(
        "UPDATE principals SET hold = NULL WHERE hold = ?1",
        params![NEW],
    )?;
    tx.execute(
        "UPDATE app_note_keys SET hold = NULL WHERE hold = ?1",
        params![NEW],
    )?;
    copy_reset::put_back(&tx)?;
    tell(&tx)?;
    let left = held(&tx)?;
    tx.commit()?;
    Ok(left)
}

/// Ends what a connection had been allowed beyond its level. A held connection that is turned back
/// on starts clean: the copy may hold a yes that was since spent or taken back.
fn end_permissions(conn: &Connection, actor: &str, card_prefix: &str, now: i64) -> Result<()> {
    conn.execute(
        "UPDATE full_passes SET ended_at = ?2 WHERE actor = ?1 AND ended_at IS NULL",
        params![actor, now],
    )?;
    conn.execute(
        "DELETE FROM full_pass_asks WHERE actor = ?1",
        params![actor],
    )?;
    conn.execute("DELETE FROM desk_grants WHERE who = ?1", params![actor])?;
    conn.execute(
        "UPDATE machine_read_grants SET revoked_at = ?2 WHERE actor = ?1 AND revoked_at IS NULL",
        params![actor, now],
    )?;
    // Yeses not yet used, so a card answered before the copy cannot run a call a second time.
    conn.execute(
        "UPDATE value_items SET engagement = 'revoked', state = 'dismissed'
          WHERE state = 'engaged' AND engagement = 'approved'
            AND (instr(dedup_key, ?1) > 0 OR instr(dedup_key, ?2) = 1)",
        params![format!("{actor}:"), card_prefix],
    )?;
    Ok(())
}

/// The owner turning one held connection back on. False when it is not held or has ended.
pub fn resume_grant(conn: &Connection, grant_id: &str, now: i64) -> Result<bool> {
    let tx = write_tx::immediate(conn)?;
    let changed = tx.execute(
        "UPDATE mcp_oauth_grants SET hold = NULL
          WHERE id = ?1 AND hold IS NOT NULL AND revoked_at IS NULL",
        params![grant_id],
    )?;
    if changed == 1 {
        end_permissions(
            &tx,
            &actors::grant(grant_id),
            &crate::connector_requests::key_prefix(grant_id),
            now,
        )?;
        tell(&tx)?;
    }
    tx.commit()?;
    Ok(changed == 1)
}

/// The same for an agent key, as part of `principals::resume`, on its transaction.
pub(crate) fn resumed_agent(conn: &Connection, principal_id: &str, now: i64) -> Result<()> {
    let actor = actors::agent_key(principal_id);
    end_permissions(conn, &actor, &format!("{actor}:"), now)?;
    tell(conn)
}

/// A held key for an app was removed, so the notice says what is still waiting.
pub(crate) fn removed_app_key(conn: &Connection) -> Result<()> {
    tell(conn)
}

/// [`hold`] on a database file that a restore has just written and nothing has open. A file that
/// is not HQ's database is left as it is.
pub fn hold_file(path: &Path) -> Result<Held> {
    let conn = Connection::open(path)
        .with_context(|| format!("opening the restored database at {}", path.display()))?;
    let hq = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'schema_version'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !hq {
        return Ok(Held::default());
    }
    crate::migrations::run(&conn)?;
    hold(&conn)
}

#[cfg(test)]
#[path = "copy_hold_tests.rs"]
mod tests;
