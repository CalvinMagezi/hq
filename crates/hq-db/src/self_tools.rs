//! What HQ keeps about the tools it made for itself (`sql/175_self_tools.sql`): their source, and
//! when each was last used. Which tools exist, with which grants, is the owner's `self_tools:`
//! config; this is only the bytes it names and the device's own record of use. None of it leaves
//! the device, and the usage half is never shown to a model.

use anyhow::Result;
use hq_core::tool_bundle::SourceFile;
use rusqlite::{OptionalExtension, params};

use crate::Database;

/// One source of one tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub digest: String,
    pub interpreter: String,
    pub entry: String,
    pub files: Vec<SourceFile>,
    pub purpose: String,
    pub hints: Vec<String>,
    pub host: String,
    pub read: Vec<String>,
    pub write: Vec<String>,
    pub test_input: String,
    pub created_at: i64,
}

fn json_list(items: &[String]) -> String {
    serde_json::to_string(items).unwrap_or_else(|_| "[]".into())
}

fn list_of(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_default()
}

/// Keeps `source` (a draft, or the source of an approved tool). The same name and digest is
/// replaced, so proposing the same code twice leaves one row.
pub fn put_source(db: &Database, s: &Source) -> Result<()> {
    let files = serde_json::to_string(&s.files)?;
    db.with_conn(|c| {
        c.execute(
            "INSERT OR REPLACE INTO self_tool_sources \
             (name, digest, interpreter, entry, files, purpose, hints, host, read_dirs, write_dirs, test_input, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                s.name,
                s.digest,
                s.interpreter,
                s.entry,
                files,
                s.purpose,
                json_list(&s.hints),
                s.host,
                json_list(&s.read),
                json_list(&s.write),
                s.test_input,
                s.created_at
            ],
        )?;
        Ok(())
    })
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Source> {
    let files: String = r.get(4)?;
    Ok(Source {
        name: r.get(0)?,
        digest: r.get(1)?,
        interpreter: r.get(2)?,
        entry: r.get(3)?,
        files: serde_json::from_str(&files).unwrap_or_default(),
        purpose: r.get(5)?,
        hints: list_of(&r.get::<_, String>(6)?),
        host: r.get(7)?,
        read: list_of(&r.get::<_, String>(8)?),
        write: list_of(&r.get::<_, String>(9)?),
        test_input: r.get(10)?,
        created_at: r.get(11)?,
    })
}

const COLUMNS: &str = "name, digest, interpreter, entry, files, purpose, hints, host, read_dirs, write_dirs, test_input, created_at";

pub fn get_source(db: &Database, name: &str, digest: &str) -> Result<Option<Source>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLUMNS} FROM self_tool_sources WHERE name = ?1 AND digest = ?2"),
            params![name, digest],
            row,
        )
        .optional()?)
    })
}

/// The newest source proposed under `name`, approved or not.
pub fn latest_source(db: &Database, name: &str) -> Result<Option<Source>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {COLUMNS} FROM self_tool_sources WHERE name = ?1 \
                 ORDER BY created_at DESC, rowid DESC LIMIT 1"
            ),
            params![name],
            row,
        )
        .optional()?)
    })
}

/// Drops every source of `name` but the one with `keep`, so an old approved version does not stay.
pub fn prune_sources(db: &Database, name: &str, keep: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM self_tool_sources WHERE name = ?1 AND digest <> ?2",
            params![name, keep],
        )?;
        Ok(())
    })
}

/// Drops a tool's sources and its record of use.
pub fn forget(db: &Database, name: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute("DELETE FROM self_tool_sources WHERE name = ?1", [name])?;
        c.execute("DELETE FROM self_tool_state WHERE name = ?1", [name])?;
        Ok(())
    })
}

/// What the device knows about one tool's use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub name: String,
    pub approved_at: i64,
    pub last_used_at: Option<i64>,
    pub uses: i64,
    pub failures: i64,
    pub off_reason: Option<String>,
    pub off_at: Option<i64>,
}

impl State {
    pub fn is_off(&self) -> bool {
        self.off_at.is_some()
    }

    /// The last moment the tool counted as in use: its last run, or its approval.
    pub fn in_use_at(&self) -> i64 {
        self.last_used_at.unwrap_or(0).max(self.approved_at)
    }
}

/// Starts (or restarts) the record of a tool the owner just approved, switched on.
pub fn start_state(db: &Database, name: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO self_tool_state (name, approved_at) VALUES (?1, ?2) \
             ON CONFLICT(name) DO UPDATE SET approved_at = excluded.approved_at, \
             off_reason = NULL, off_at = NULL",
            params![name, now],
        )?;
        Ok(())
    })
}

pub fn get_state(db: &Database, name: &str) -> Result<Option<State>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT name, approved_at, last_used_at, uses, failures, off_reason, off_at \
             FROM self_tool_state WHERE name = ?1",
            [name],
            state_row,
        )
        .optional()?)
    })
}

fn state_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<State> {
    Ok(State {
        name: r.get(0)?,
        approved_at: r.get(1)?,
        last_used_at: r.get(2)?,
        uses: r.get(3)?,
        failures: r.get(4)?,
        off_reason: r.get(5)?,
        off_at: r.get(6)?,
    })
}

pub fn list_states(db: &Database) -> Result<Vec<State>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT name, approved_at, last_used_at, uses, failures, off_reason, off_at \
             FROM self_tool_state ORDER BY name",
        )?;
        let rows = stmt.query_map([], state_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// A run happened at `now`; `ok` is whether it ended cleanly.
pub fn record_run(db: &Database, name: &str, now: i64, ok: bool) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE self_tool_state SET last_used_at = ?2, uses = uses + 1, \
             failures = failures + ?3 WHERE name = ?1",
            params![name, now, i64::from(!ok)],
        )?;
        Ok(())
    })
}

/// Switches a tool off, with the reason the owner's own views show. Turning off only narrows what
/// HQ may do, so it needs no approval.
pub fn turn_off(db: &Database, name: &str, reason: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE self_tool_state SET off_reason = ?2, off_at = ?3 WHERE name = ?1 AND off_at IS NULL",
            params![name, reason, now],
        )?;
        Ok(())
    })
}

/// Switches a tool back on and restarts its idle clock.
pub fn turn_on(db: &Database, name: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE self_tool_state SET off_reason = NULL, off_at = NULL, approved_at = ?2 WHERE name = ?1",
            params![name, now],
        )?;
        Ok(())
    })
}

/// Switches off every tool that is on and has not been used since `before`, and says which. The
/// daily sweep: it never edits the config file.
pub fn turn_off_idle(db: &Database, before: i64, now: i64) -> Result<Vec<String>> {
    let idle: Vec<String> = list_states(db)?
        .into_iter()
        .filter(|s| !s.is_off() && s.in_use_at() < before)
        .map(|s| s.name)
        .collect();
    for name in &idle {
        turn_off(db, name, IDLE_REASON, now)?;
    }
    Ok(idle)
}

/// Why the daily sweep switches a tool off.
pub const IDLE_REASON: &str = "not used for a while";

/// Tools the sweep switched off and nobody has switched back on, by name.
pub fn idled(db: &Database) -> Result<Vec<String>> {
    Ok(list_states(db)?
        .into_iter()
        .filter(|s| s.is_off() && s.off_reason.as_deref() == Some(IDLE_REASON))
        .map(|s| s.name)
        .collect())
}

/// Counts over every tool, for the scorecard. Numbers only: nothing here names a tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    /// Tools with an approval on this device.
    pub approved: i64,
    /// Of those, switched on.
    pub on: i64,
    /// Switched off by the idle sweep and still off.
    pub idled: i64,
    /// Used at least once since the given time.
    pub used_since: i64,
    pub runs: i64,
    pub failures: i64,
}

pub fn tally(db: &Database, since: i64) -> Result<Tally> {
    let mut t = Tally::default();
    for s in list_states(db)? {
        t.approved += 1;
        if !s.is_off() {
            t.on += 1;
        }
        if s.is_off() && s.off_reason.as_deref() == Some(IDLE_REASON) {
            t.idled += 1;
        }
        if s.last_used_at.is_some_and(|at| at >= since) {
            t.used_since += 1;
        }
        t.runs += s.uses;
        t.failures += s.failures;
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str, digest: &str, at: i64) -> Source {
        Source {
            name: name.into(),
            digest: digest.into(),
            interpreter: "python3".into(),
            entry: "tool.py".into(),
            files: vec![SourceFile {
                name: "tool.py".into(),
                content: "print(1)\n".into(),
            }],
            purpose: "prints one".into(),
            hints: vec!["one".into()],
            host: "laptop".into(),
            read: vec!["/Users/alice/Downloads".into()],
            write: Vec::new(),
            test_input: "x".into(),
            created_at: at,
        }
    }

    #[test]
    fn a_source_is_kept_by_name_and_digest_and_read_back_whole() {
        let db = Database::open_memory().unwrap();
        let s = source("demo", "aa", 10);
        put_source(&db, &s).unwrap();
        assert_eq!(get_source(&db, "demo", "aa").unwrap().unwrap(), s);
        assert!(get_source(&db, "demo", "bb").unwrap().is_none());
        assert!(get_source(&db, "other", "aa").unwrap().is_none());
    }

    #[test]
    fn the_latest_source_wins_and_pruning_keeps_one() {
        let db = Database::open_memory().unwrap();
        put_source(&db, &source("demo", "aa", 10)).unwrap();
        put_source(&db, &source("demo", "bb", 20)).unwrap();
        assert_eq!(latest_source(&db, "demo").unwrap().unwrap().digest, "bb");
        prune_sources(&db, "demo", "aa").unwrap();
        assert!(get_source(&db, "demo", "bb").unwrap().is_none());
        assert!(get_source(&db, "demo", "aa").unwrap().is_some());
    }

    #[test]
    fn use_is_counted_and_a_tool_idle_past_the_window_turns_off_once() {
        let db = Database::open_memory().unwrap();
        start_state(&db, "old", 100).unwrap();
        start_state(&db, "busy", 100).unwrap();
        record_run(&db, "busy", 900, true).unwrap();
        record_run(&db, "busy", 950, false).unwrap();
        let busy = get_state(&db, "busy").unwrap().unwrap();
        assert_eq!((busy.uses, busy.failures), (2, 1));
        // Idle means no run and no approval since `before`.
        let off = turn_off_idle(&db, 500, 1000).unwrap();
        assert_eq!(off, vec!["old".to_string()]);
        let old = get_state(&db, "old").unwrap().unwrap();
        assert!(old.is_off());
        assert_eq!(old.off_at, Some(1000));
        // A second sweep does not touch what is already off.
        assert!(turn_off_idle(&db, 5000, 2000).unwrap() == vec!["busy".to_string()]);
        assert_eq!(get_state(&db, "old").unwrap().unwrap().off_at, Some(1000));
    }

    #[test]
    fn turning_back_on_restarts_the_idle_clock() {
        let db = Database::open_memory().unwrap();
        start_state(&db, "demo", 100).unwrap();
        turn_off(&db, "demo", "not used for a while", 400).unwrap();
        turn_on(&db, "demo", 1000).unwrap();
        let s = get_state(&db, "demo").unwrap().unwrap();
        assert!(!s.is_off());
        assert_eq!(s.in_use_at(), 1000);
        assert!(turn_off_idle(&db, 900, 1100).unwrap().is_empty());
    }

    #[test]
    fn forgetting_a_tool_removes_its_sources_and_its_record() {
        let db = Database::open_memory().unwrap();
        put_source(&db, &source("demo", "aa", 10)).unwrap();
        start_state(&db, "demo", 10).unwrap();
        forget(&db, "demo").unwrap();
        assert!(latest_source(&db, "demo").unwrap().is_none());
        assert!(get_state(&db, "demo").unwrap().is_none());
    }

    #[test]
    fn the_idle_sweep_names_what_it_switched_off_and_a_tally_only_counts() {
        let db = Database::open_memory().unwrap();
        start_state(&db, "old", 100).unwrap();
        start_state(&db, "busy", 100).unwrap();
        record_run(&db, "busy", 900, true).unwrap();
        record_run(&db, "busy", 950, false).unwrap();
        turn_off_idle(&db, 500, 1000).unwrap();
        assert_eq!(idled(&db).unwrap(), vec!["old".to_string()]);
        // Switching one off by hand is not the sweep.
        turn_off(&db, "busy", "turned off", 1000).unwrap();
        assert_eq!(idled(&db).unwrap(), vec!["old".to_string()]);
        let t = tally(&db, 800).unwrap();
        assert_eq!(
            t,
            Tally {
                approved: 2,
                on: 0,
                idled: 1,
                used_since: 1,
                runs: 2,
                failures: 1
            }
        );
        turn_on(&db, "old", 2000).unwrap();
        assert!(idled(&db).unwrap().is_empty());
    }
}
