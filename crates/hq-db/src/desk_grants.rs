//! Which agent may use which of the owner's desktop terminals (`sql/294_desk_grants.sql`). Only
//! `hq_tools::desk_terminal` writes here, and it writes a grant only for a card the owner said yes
//! to.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use crate::Database;

/// One agent and one terminal, asked for or allowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The key of the card that asked.
    pub ask: String,
    /// The folder the terminal started in, set with the grant.
    pub folder: String,
    /// Unix seconds; `None` while the request still waits.
    pub granted_at: Option<i64>,
}

pub fn get(db: &Database, who: &str, host: &str, target: &str) -> Result<Option<Row>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT ask, folder, granted_at FROM desk_grants
             WHERE who = ?1 AND host = ?2 AND target = ?3",
            params![who, host, target],
            |r| {
                Ok(Row {
                    ask: r.get(0)?,
                    folder: r.get(1)?,
                    granted_at: r.get(2)?,
                })
            },
        )
        .optional()?)
    })
}

/// Records a request unless one is there, and returns the key of the card that asks for it.
pub fn request(db: &Database, who: &str, host: &str, target: &str, ask: &str) -> Result<String> {
    db.with_conn(|c| {
        c.execute(
            "INSERT OR IGNORE INTO desk_grants (who, host, target, ask) VALUES (?1, ?2, ?3, ?4)",
            params![who, host, target, ask],
        )?;
        Ok(c.query_row(
            "SELECT ask FROM desk_grants WHERE who = ?1 AND host = ?2 AND target = ?3",
            params![who, host, target],
            |r| r.get(0),
        )?)
    })
}

pub fn grant(
    db: &Database,
    who: &str,
    host: &str,
    pane: &str,
    folder: &str,
    now: i64,
) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO desk_grants (who, host, target, ask, folder, granted_at)
             VALUES (?1, ?2, ?3, '', ?4, ?5)
             ON CONFLICT (who, host, target)
             DO UPDATE SET folder = excluded.folder, granted_at = excluded.granted_at",
            params![who, host, pane, folder, now],
        )?;
        Ok(())
    })
}

/// Forgets one request or grant; whether there was one.
pub fn remove(db: &Database, who: &str, host: &str, target: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "DELETE FROM desk_grants WHERE who = ?1 AND host = ?2 AND target = ?3",
            params![who, host, target],
        )? > 0)
    })
}

/// Every terminal some agent was allowed, as computer and pane, once each.
pub fn granted(db: &Database) -> Result<Vec<(String, String)>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT DISTINCT host, target FROM desk_grants WHERE granted_at IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

/// Forgets every grant and request (Stop everything); how many grants there were.
pub fn end_all(db: &Database) -> Result<usize> {
    db.with_conn(|c| {
        let granted: i64 = c.query_row(
            "SELECT COUNT(*) FROM desk_grants WHERE granted_at IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        c.execute("DELETE FROM desk_grants", [])?;
        Ok(granted.try_into().unwrap_or(0))
    })
}
