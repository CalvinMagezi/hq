//! HQ's record of restore points (`sql/240_restore_points.sql`): which commands on which computer
//! can be put back, so Undo can be offered in the chat and in a walk-away's end summary. The
//! pictures themselves live in the repository on the computer; nothing about a file is kept here
//! but how many changed.

use anyhow::Result;
use rusqlite::params;

use crate::Database;

/// Most rows kept; older ones go when a new one is written.
const KEEP: i64 = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub host: String,
    pub cwd: String,
    pub command: String,
    pub changed: u32,
    pub head_moved: bool,
    pub walk_away: bool,
    pub state: String,
    pub created_at: i64,
}

/// What to record about a point that was just closed.
pub struct New<'a> {
    pub id: &'a str,
    pub host: &'a str,
    pub cwd: &'a str,
    pub command: &'a str,
    pub changed: u32,
    pub head_moved: bool,
    pub walk_away: bool,
}

pub fn record(db: &Database, p: &New, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT OR REPLACE INTO restore_points \
             (id, host, cwd, command, changed, head_moved, walk_away, state, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'ready', ?8)",
            params![
                p.id,
                p.host,
                p.cwd,
                p.command,
                p.changed,
                p.head_moved,
                p.walk_away,
                now
            ],
        )?;
        c.execute(
            "DELETE FROM restore_points WHERE created_at < \
             (SELECT created_at FROM restore_points ORDER BY created_at DESC LIMIT 1 OFFSET ?1)",
            params![KEEP],
        )?;
        Ok(())
    })
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get(0)?,
        host: r.get(1)?,
        cwd: r.get(2)?,
        command: r.get(3)?,
        changed: r.get(4)?,
        head_moved: r.get(5)?,
        walk_away: r.get(6)?,
        state: r.get(7)?,
        created_at: r.get(8)?,
    })
}

const COLUMNS: &str = "id, host, cwd, command, changed, head_moved, walk_away, state, created_at";

/// One point by its id (ids are short and unique enough; the newest wins across computers).
pub fn get(db: &Database, id: &str) -> Result<Option<Row>> {
    db.with_conn(|c| {
        let mut st = c.prepare(&format!(
            "SELECT {COLUMNS} FROM restore_points WHERE id = ?1 ORDER BY created_at DESC LIMIT 1"
        ))?;
        let mut rows = st.query_map(params![id], row)?;
        Ok(rows.next().transpose()?)
    })
}

/// Points made at or after `since` (unix seconds), newest first.
pub fn since(db: &Database, since: i64, limit: usize) -> Result<Vec<Row>> {
    db.with_conn(|c| {
        let mut st = c.prepare(&format!(
            "SELECT {COLUMNS} FROM restore_points WHERE created_at >= ?1 \
             ORDER BY created_at DESC LIMIT ?2"
        ))?;
        let rows = st
            .query_map(params![since, limit as i64], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// Marks a point used: `undone`, or `partial` when the undo left files.
pub fn mark(db: &Database, host: &str, id: &str, partial: bool, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE restore_points SET state = ?3, undone_at = ?4 WHERE host = ?1 AND id = ?2",
            params![host, id, if partial { "partial" } else { "undone" }, now],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new<'a>(id: &'a str, walk: bool) -> New<'a> {
        New {
            id,
            host: "mac",
            cwd: "/srv/work/app",
            command: "rm",
            changed: 2,
            head_moved: false,
            walk_away: walk,
        }
    }

    #[test]
    fn a_point_is_recorded_found_listed_and_marked() {
        let db = Database::open_memory().unwrap();
        record(&db, &new("r1", true), 100).unwrap();
        record(&db, &new("r2", false), 200).unwrap();
        assert_eq!(get(&db, "r1").unwrap().unwrap().state, "ready");
        let found = since(&db, 150, 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "r2");
        mark(&db, "mac", "r1", true, 300).unwrap();
        assert_eq!(get(&db, "r1").unwrap().unwrap().state, "partial");
        mark(&db, "mac", "r1", false, 301).unwrap();
        assert_eq!(get(&db, "r1").unwrap().unwrap().state, "undone");
        assert!(get(&db, "nope").unwrap().is_none());
    }
}
