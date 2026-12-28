//! Tests of one app by several agents (`sql/293_app_tests.sql`). Only `hq_tools::app_test` writes
//! here. Every function takes the connection, so the caller decides what is one step: handing out
//! work reads and claims under the same lock.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};

pub const OPEN: &str = "open";
pub const FINISHED: &str = "finished";
/// An area: nobody has it, somebody has it, or it is over.
pub const TAKEN: &str = "taken";
pub const DONE: &str = "done";
pub const BLOCKED: &str = "blocked";

/// A check: handed out and not answered, or answered.
pub const CHECK_TAKEN: &str = "taken";
pub const REPEATED: &str = "repeated";
pub const NOT_REPEATED: &str = "not_repeated";
pub const UNCLEAR: &str = "unclear";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Test {
    pub id: String,
    pub title: String,
    pub target: String,
    pub logins: String,
    pub notes: String,
    pub state: String,
    pub created_at: i64,
    pub active_at: i64,
    pub finished_at: Option<i64>,
    pub report_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Area {
    pub n: i64,
    pub name: String,
    pub state: String,
    pub tester: String,
    pub tester_label: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bug {
    pub n: i64,
    pub area_n: i64,
    pub title: String,
    pub place: String,
    /// One step a line.
    pub steps: String,
    pub expected: String,
    pub actual: String,
    pub severity: String,
    pub reporter: String,
    pub reporter_label: String,
    pub created_at: i64,
    /// The bug this one turned out to be a second filing of.
    pub same_as: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub bug_n: i64,
    pub tester: String,
    pub tester_label: String,
    pub result: String,
    pub note: String,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tester {
    pub tester: String,
    pub label: String,
    pub seen_at: i64,
}

const TEST_COLS: &str = "id, title, target, logins, notes, state, created_at, active_at, \
                         finished_at, report_path";
const BUG_COLS: &str = "n, area_n, title, place, steps, expected, actual, severity, reporter, \
                        reporter_label, created_at, same_as";

fn test_of(r: &Row) -> rusqlite::Result<Test> {
    Ok(Test {
        id: r.get(0)?,
        title: r.get(1)?,
        target: r.get(2)?,
        logins: r.get(3)?,
        notes: r.get(4)?,
        state: r.get(5)?,
        created_at: r.get(6)?,
        active_at: r.get(7)?,
        finished_at: r.get(8)?,
        report_path: r.get(9)?,
    })
}

fn bug_of(r: &Row) -> rusqlite::Result<Bug> {
    Ok(Bug {
        n: r.get(0)?,
        area_n: r.get(1)?,
        title: r.get(2)?,
        place: r.get(3)?,
        steps: r.get(4)?,
        expected: r.get(5)?,
        actual: r.get(6)?,
        severity: r.get(7)?,
        reporter: r.get(8)?,
        reporter_label: r.get(9)?,
        created_at: r.get(10)?,
        same_as: r.get(11)?,
    })
}

pub fn create(c: &Connection, test: &Test, areas: &[String]) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO app_tests (id, title, target, logins, notes, state, created_at, active_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6, ?6)",
        params![
            test.id,
            test.title,
            test.target,
            test.logins,
            test.notes,
            test.created_at
        ],
    )?;
    for (i, name) in areas.iter().enumerate() {
        tx.execute(
            "INSERT INTO app_test_areas (test_id, n, name) VALUES (?1, ?2, ?3)",
            params![test.id, i as i64 + 1, name],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn get(c: &Connection, id: &str) -> Result<Option<Test>> {
    let sql = format!("SELECT {TEST_COLS} FROM app_tests WHERE id = ?1");
    Ok(c.query_row(&sql, [id], test_of).optional()?)
}

/// Newest first.
pub fn recent(c: &Connection, limit: i64) -> Result<Vec<Test>> {
    let sql = format!("SELECT {TEST_COLS} FROM app_tests ORDER BY created_at DESC, id LIMIT ?1");
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map([limit], test_of)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn started_since(c: &Connection, since: i64) -> Result<i64> {
    Ok(c.query_row(
        "SELECT COUNT(*) FROM app_tests WHERE created_at >= ?1",
        [since],
        |r| r.get(0),
    )?)
}

/// Open tests nobody has touched since `before`.
pub fn quiet_since(c: &Connection, before: i64) -> Result<Vec<Test>> {
    let sql = format!("SELECT {TEST_COLS} FROM app_tests WHERE state = 'open' AND active_at < ?1");
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map([before], test_of)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Closes an open test. False when it was closed already, so one caller writes the report.
pub fn finish(c: &Connection, id: &str, now: i64) -> Result<bool> {
    let changed = c.execute(
        "UPDATE app_tests SET state = 'finished', finished_at = ?2 WHERE id = ?1 AND state = 'open'",
        params![id, now],
    )?;
    Ok(changed == 1)
}

pub fn set_report_path(c: &Connection, id: &str, path: &str) -> Result<()> {
    c.execute(
        "UPDATE app_tests SET report_path = ?2 WHERE id = ?1",
        params![id, path],
    )?;
    Ok(())
}

/// A tester called: it and the test are live.
pub fn seen(c: &Connection, id: &str, tester: &str, label: &str, now: i64) -> Result<()> {
    c.execute(
        "INSERT INTO app_test_testers (test_id, tester, label, seen_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (test_id, tester) DO UPDATE SET label = ?3, seen_at = ?4",
        params![id, tester, label, now],
    )?;
    c.execute(
        "UPDATE app_tests SET active_at = ?2 WHERE id = ?1 AND state = 'open'",
        params![id, now],
    )?;
    Ok(())
}

/// A tester with nothing left to do: it stops counting as here, so what it filed can be tried
/// again by whoever stays. The test itself stays as live as it was.
pub fn left(c: &Connection, id: &str, tester: &str) -> Result<()> {
    c.execute(
        "UPDATE app_test_testers SET seen_at = 0 WHERE test_id = ?1 AND tester = ?2",
        params![id, tester],
    )?;
    Ok(())
}

pub fn testers(c: &Connection, id: &str) -> Result<Vec<Tester>> {
    let mut stmt = c.prepare(
        "SELECT tester, label, seen_at FROM app_test_testers WHERE test_id = ?1 ORDER BY rowid",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok(Tester {
            tester: r.get(0)?,
            label: r.get(1)?,
            seen_at: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn areas(c: &Connection, id: &str) -> Result<Vec<Area>> {
    let mut stmt = c.prepare(
        "SELECT n, name, state, tester, tester_label, note FROM app_test_areas \
         WHERE test_id = ?1 ORDER BY n",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok(Area {
            n: r.get(0)?,
            name: r.get(1)?,
            state: r.get(2)?,
            tester: r.get(3)?,
            tester_label: r.get(4)?,
            note: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn set_area(c: &Connection, id: &str, area: &Area) -> Result<()> {
    c.execute(
        "UPDATE app_test_areas SET state = ?3, tester = ?4, tester_label = ?5, note = ?6 \
         WHERE test_id = ?1 AND n = ?2",
        params![
            id,
            area.n,
            area.state,
            area.tester,
            area.tester_label,
            area.note
        ],
    )?;
    Ok(())
}

pub fn bugs(c: &Connection, id: &str) -> Result<Vec<Bug>> {
    let sql = format!("SELECT {BUG_COLS} FROM app_test_bugs WHERE test_id = ?1 ORDER BY n");
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map([id], bug_of)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Files `bug` under the next number and returns it. `bug.n` is ignored.
pub fn add_bug(c: &Connection, id: &str, bug: &Bug) -> Result<i64> {
    let n: i64 = c.query_row(
        "SELECT COALESCE(MAX(n), 0) + 1 FROM app_test_bugs WHERE test_id = ?1",
        [id],
        |r| r.get(0),
    )?;
    c.execute(
        "INSERT INTO app_test_bugs (test_id, n, area_n, title, place, steps, expected, actual, \
         severity, reporter, reporter_label, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            id,
            n,
            bug.area_n,
            bug.title,
            bug.place,
            bug.steps,
            bug.expected,
            bug.actual,
            bug.severity,
            bug.reporter,
            bug.reporter_label,
            bug.created_at
        ],
    )?;
    Ok(n)
}

pub fn set_same_as(c: &Connection, id: &str, n: i64, same_as: i64) -> Result<()> {
    c.execute(
        "UPDATE app_test_bugs SET same_as = ?3 WHERE test_id = ?1 AND (n = ?2 OR same_as = ?2)",
        params![id, n, same_as],
    )?;
    Ok(())
}

pub fn checks(c: &Connection, id: &str) -> Result<Vec<Check>> {
    let mut stmt = c.prepare(
        "SELECT bug_n, tester, tester_label, result, note, at FROM app_test_checks \
         WHERE test_id = ?1 ORDER BY bug_n, at",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok(Check {
            bug_n: r.get(0)?,
            tester: r.get(1)?,
            tester_label: r.get(2)?,
            result: r.get(3)?,
            note: r.get(4)?,
            at: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One tester's word on one bug; a later word from the same tester replaces it.
pub fn put_check(c: &Connection, id: &str, check: &Check) -> Result<()> {
    c.execute(
        "INSERT INTO app_test_checks (test_id, bug_n, tester, tester_label, result, note, at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (test_id, bug_n, tester) \
         DO UPDATE SET tester_label = ?4, result = ?5, note = ?6, at = ?7",
        params![
            id,
            check.bug_n,
            check.tester,
            check.tester_label,
            check.result,
            check.note,
            check.at
        ],
    )?;
    Ok(())
}
