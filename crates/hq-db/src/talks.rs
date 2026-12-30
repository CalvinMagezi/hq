//! Live spoken talks (`docs/LIVE_TALK.md`): their words, and the work handed over in them.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};

pub const OWNER: &str = "owner";
pub const HQ: &str = "hq";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Talk {
    pub id: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub outside_from: Option<i64>,
    pub message_id: Option<String>,
    /// The notes of its plan, as JSON.
    pub plan: Option<String>,
    /// The vault note they are kept in, and the hash of what HQ last wrote there.
    pub plan_note: Option<String>,
    pub plan_hash: Option<String>,
}

const COLS: &str = "id, started_at, ended_at, outside_from, message_id, plan, plan_note, plan_hash";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Line {
    pub n: i64,
    pub who: String,
    pub text: String,
    pub at_ms: i64,
}

/// Work handed over: the owner's line and the message it became in the main chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub line: i64,
    pub message_id: String,
    pub words: String,
    pub told: Option<String>,
}

fn talk(row: &Row) -> rusqlite::Result<Talk> {
    Ok(Talk {
        id: row.get(0)?,
        started_at: row.get(1)?,
        ended_at: row.get(2)?,
        outside_from: row.get(3)?,
        message_id: row.get(4)?,
        plan: row.get(5)?,
        plan_note: row.get(6)?,
        plan_hash: row.get(7)?,
    })
}

pub fn start(conn: &Connection, id: &str, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO talks (id, started_at) VALUES (?1, ?2)",
        params![id, now],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Talk>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM talks WHERE id = ?1"),
            [id],
            talk,
        )
        .optional()?)
}

/// The talks that were never ended.
pub fn open(conn: &Connection) -> Result<Vec<Talk>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM talks WHERE ended_at IS NULL ORDER BY started_at"
    ))?;
    let rows = stmt.query_map([], talk)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Saves a line. One that is already saved stays as it is.
pub fn keep(conn: &Connection, id: &str, line: &Line) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO talk_lines (talk_id, n, who, text, at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, line.n, line.who, line.text, line.at_ms],
    )?;
    Ok(())
}

pub fn lines(conn: &Connection, id: &str) -> Result<Vec<Line>> {
    let mut stmt =
        conn.prepare("SELECT n, who, text, at_ms FROM talk_lines WHERE talk_id = ?1 ORDER BY n")?;
    let rows = stmt.query_map([id], |r| {
        Ok(Line {
            n: r.get(0)?,
            who: r.get(1)?,
            text: r.get(2)?,
            at_ms: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// From the next line on, what HQ says may repeat something that came from outside.
pub fn read_outside(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE talks SET outside_from =
            (SELECT COALESCE(MAX(n), 0) + 1 FROM talk_lines WHERE talk_id = ?1)
          WHERE id = ?1 AND outside_from IS NULL",
        [id],
    )?;
    Ok(())
}

pub fn add_job(conn: &Connection, id: &str, line: i64, message_id: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO talk_jobs (talk_id, line, message_id) VALUES (?1, ?2, ?3)",
        params![id, line, message_id],
    )?;
    Ok(())
}

/// Takes the work of `line` off the talk: the owner had it stopped.
pub fn drop_job(conn: &Connection, id: &str, line: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM talk_jobs WHERE talk_id = ?1 AND line = ?2",
        params![id, line],
    )?;
    Ok(())
}

pub fn jobs(conn: &Connection, id: &str) -> Result<Vec<Job>> {
    let mut stmt = conn.prepare(
        "SELECT j.line, j.message_id, l.text, j.told FROM talk_jobs j
           JOIN talk_lines l ON l.talk_id = j.talk_id AND l.n = j.line
          WHERE j.talk_id = ?1 ORDER BY j.line",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok(Job {
            line: r.get(0)?,
            message_id: r.get(1)?,
            words: r.get(2)?,
            told: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The talk has said `what` about the work of `line`.
pub fn told(conn: &Connection, id: &str, line: i64, what: &str) -> Result<()> {
    conn.execute(
        "UPDATE talk_jobs SET told = ?3 WHERE talk_id = ?1 AND line = ?2",
        params![id, line, what],
    )?;
    Ok(())
}

pub fn set_plan(conn: &Connection, id: &str, plan: &str) -> Result<()> {
    conn.execute(
        "UPDATE talks SET plan = ?2 WHERE id = ?1",
        params![id, plan],
    )?;
    Ok(())
}

pub fn set_plan_note(conn: &Connection, id: &str, path: &str, hash: &str) -> Result<()> {
    conn.execute(
        "UPDATE talks SET plan_note = ?2, plan_hash = ?3 WHERE id = ?1",
        params![id, path, hash],
    )?;
    Ok(())
}

/// Talks that left a plan in the vault, the latest first.
pub fn with_plans(conn: &Connection, limit: usize) -> Result<Vec<Talk>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM talks WHERE plan IS NOT NULL AND plan_note IS NOT NULL
          ORDER BY started_at DESC, rowid DESC LIMIT ?1"
    ))?;
    let rows = stmt.query_map([limit as i64], talk)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Ends a talk. False when it had ended already, so its card is written once.
pub fn end(conn: &Connection, id: &str, now: i64) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE talks SET ended_at = ?2 WHERE id = ?1 AND ended_at IS NULL",
        params![id, now],
    )? > 0)
}

pub fn set_card(conn: &Connection, id: &str, message_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE talks SET message_id = ?2 WHERE id = ?1",
        params![id, message_id],
    )?;
    Ok(())
}

/// Forgets a talk and every word of it.
pub fn forget(conn: &Connection, id: &str) -> Result<bool> {
    conn.execute("DELETE FROM talk_jobs WHERE talk_id = ?1", [id])?;
    conn.execute("DELETE FROM talk_lines WHERE talk_id = ?1", [id])?;
    Ok(conn.execute("DELETE FROM talks WHERE id = ?1", [id])? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(c: &Connection, n: i64, who: &str, text: &str) {
        let line = Line {
            n,
            who: who.into(),
            text: text.into(),
            at_ms: n * 1000,
        };
        keep(c, "t", &line).unwrap();
    }

    #[test]
    fn a_line_sent_twice_is_saved_once_and_never_changed() {
        let c = crate::test_template::memory();
        start(&c, "t", 100).unwrap();
        said(&c, 2, HQ, "Hello.");
        said(&c, 1, OWNER, "Hi.");
        said(&c, 1, OWNER, "Something else.");
        let texts: Vec<_> = lines(&c, "t")
            .unwrap()
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(texts, ["Hi.", "Hello."]);
    }

    #[test]
    fn work_carries_the_words_it_came_from() {
        let c = crate::test_template::memory();
        start(&c, "t", 100).unwrap();
        said(&c, 1, OWNER, "Compare the quotes.");
        add_job(&c, "t", 1, "m1").unwrap();
        add_job(&c, "t", 1, "m2").unwrap();
        told(&c, "t", 1, "done").unwrap();
        let jobs = jobs(&c, "t").unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(
            (jobs[0].message_id.as_str(), jobs[0].words.as_str()),
            ("m1", "Compare the quotes.")
        );
        assert_eq!(jobs[0].told.as_deref(), Some("done"));
    }

    #[test]
    fn a_talk_ends_once_and_can_be_forgotten() {
        let c = crate::test_template::memory();
        start(&c, "t", 100).unwrap();
        said(&c, 1, OWNER, "Hi.");
        read_outside(&c, "t").unwrap();
        said(&c, 2, HQ, "Hello.");
        read_outside(&c, "t").unwrap();
        assert_eq!(get(&c, "t").unwrap().unwrap().outside_from, Some(2));
        assert_eq!(open(&c).unwrap().len(), 1);
        assert!(end(&c, "t", 200).unwrap());
        assert!(!end(&c, "t", 300).unwrap());
        assert!(open(&c).unwrap().is_empty());
        assert!(forget(&c, "t").unwrap());
        assert!(lines(&c, "t").unwrap().is_empty() && get(&c, "t").unwrap().is_none());
    }
}
