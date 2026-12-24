//! Routines the owner wrote (`sql/193_routines.sql`): a prompt, when it runs, and one row per
//! planned run. This module only stores and moves rows. When a routine is next due is decided by
//! `hq_tools::routines::schedule`, which the runner asks; nothing here calls a model.

use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, Row, params};
use uuid::Uuid;

use crate::Database;

pub const STATUS_ACTIVE: &str = "active";
pub const STATUS_PAUSED: &str = "paused";
/// Past its `until` date. Kept so it can be read and brought back with a new date.
pub const STATUS_ENDED: &str = "ended";

pub const RUN_CLAIMED: &str = "claimed";
pub const RUN_RUNNING: &str = "running";
pub const RUN_DONE: &str = "done";
pub const RUN_FAILED: &str = "failed";
/// Running when HQ stopped, so nobody knows how it ended. It is never run again.
pub const RUN_LOST: &str = "lost";

const MAX_TITLE_CHARS: usize = 120;
pub const MAX_PROMPT_CHARS: usize = 4000;
/// Most rules that run at once. A rule is a model call per run, on the owner's own spend.
pub const MAX_ACTIVE: i64 = 20;
/// Runs kept per rule, newest first.
const KEEP_RUNS: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routine {
    pub id: String,
    pub title: String,
    pub prompt: String,
    /// JSON of `hq_tools::routines::schedule::Schedule`.
    pub schedule: String,
    pub tz: String,
    pub status: String,
    pub notes_path: Option<String>,
    pub expires_at: Option<i64>,
    pub anchor_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_run_at: Option<i64>,
    pub last_result: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub routine_id: String,
    pub planned_at: i64,
    pub folded: i64,
    pub state: String,
    pub claimed_at: i64,
    pub finished_at: Option<i64>,
    pub result: Option<String>,
}

pub struct NewRoutine<'a> {
    pub title: &'a str,
    pub prompt: &'a str,
    pub schedule: &'a str,
    pub tz: &'a str,
    pub notes_path: Option<&'a str>,
    pub expires_at: Option<i64>,
}

/// What an edit may change. `None` leaves a field as it is.
#[derive(Default)]
pub struct Patch<'a> {
    pub title: Option<&'a str>,
    pub prompt: Option<&'a str>,
    pub schedule: Option<&'a str>,
    pub tz: Option<&'a str>,
    /// `Some(None)` removes the notes page link; the page itself stays in the vault.
    pub notes_path: Option<Option<&'a str>>,
    pub expires_at: Option<Option<i64>>,
}

const COLS: &str = "id, title, prompt, schedule, tz, status, notes_path, expires_at, anchor_at, created_at, updated_at, last_run_at, last_result";

fn map(r: &Row<'_>) -> rusqlite::Result<Routine> {
    Ok(Routine {
        id: r.get(0)?,
        title: r.get(1)?,
        prompt: r.get(2)?,
        schedule: r.get(3)?,
        tz: r.get(4)?,
        status: r.get(5)?,
        notes_path: r.get(6)?,
        expires_at: r.get(7)?,
        anchor_at: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
        last_run_at: r.get(11)?,
        last_result: r.get(12)?,
    })
}

const RUN_COLS: &str = "routine_id, planned_at, folded, state, claimed_at, finished_at, result";

fn map_run(r: &Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        routine_id: r.get(0)?,
        planned_at: r.get(1)?,
        folded: r.get(2)?,
        state: r.get(3)?,
        claimed_at: r.get(4)?,
        finished_at: r.get(5)?,
        result: r.get(6)?,
    })
}

fn clip(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect()
}

pub fn create(db: &Database, new: &NewRoutine<'_>, now: i64) -> Result<Routine> {
    let title = clip(new.title, MAX_TITLE_CHARS);
    let prompt = new.prompt.trim();
    if title.is_empty() || prompt.is_empty() {
        bail!("a routine needs a title and a prompt");
    }
    if prompt.chars().count() > MAX_PROMPT_CHARS {
        bail!("the prompt is longer than {MAX_PROMPT_CHARS} characters");
    }
    let id = Uuid::new_v4().to_string();
    db.with_conn(|c| {
        let active: i64 = c.query_row(
            "SELECT COUNT(*) FROM routines WHERE status = 'active'",
            [],
            |r| r.get(0),
        )?;
        if active >= MAX_ACTIVE {
            bail!(
                "{MAX_ACTIVE} routines are already running; pause or remove one before adding another"
            );
        }
        c.execute(
            "INSERT INTO routines (id, title, prompt, schedule, tz, status, notes_path, expires_at,
                                   anchor_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'active', ?6, ?7, ?8, ?8, ?8)",
            params![
                id,
                title,
                prompt,
                new.schedule,
                new.tz,
                new.notes_path,
                new.expires_at,
                now
            ],
        )?;
        Ok(())
    })?;
    get(db, &id)?.ok_or_else(|| anyhow::anyhow!("routine {id} was not found after insert"))
}

pub fn get(db: &Database, id: &str) -> Result<Option<Routine>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM routines WHERE id = ?1"),
            [id],
            map,
        )
        .optional()?)
    })
}

/// A routine by its full id or by the first characters of it (at least six).
pub fn find(db: &Database, reference: &str) -> Result<Routine> {
    let reference = reference.trim().trim_matches('`');
    if reference.len() < 6 {
        bail!("name a routine by at least 6 characters of its id; routine list shows them");
    }
    let rows: Vec<Routine> = db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLS} FROM routines WHERE id LIKE ?1 || '%' ORDER BY created_at LIMIT 2"
        ))?;
        Ok(stmt
            .query_map([reference], map)?
            .collect::<rusqlite::Result<_>>()?)
    })?;
    match rows.len() {
        0 => bail!("no routine matches '{reference}'"),
        1 => Ok(rows.into_iter().next().unwrap()),
        _ => bail!("'{reference}' matches more than one routine; use more of its id"),
    }
}

pub fn list(db: &Database) -> Result<Vec<Routine>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLS} FROM routines ORDER BY status, created_at"
        ))?;
        Ok(stmt.query_map([], map)?.collect::<rusqlite::Result<_>>()?)
    })
}

pub fn list_active(db: &Database) -> Result<Vec<Routine>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLS} FROM routines WHERE status = 'active' ORDER BY created_at"
        ))?;
        Ok(stmt.query_map([], map)?.collect::<rusqlite::Result<_>>()?)
    })
}

/// Edits fields. A change to what runs or when moves `anchor_at` to `now`, so a run planned under
/// the old words that no turn has started is dropped, not delivered late.
pub fn update(db: &Database, id: &str, patch: &Patch<'_>, now: i64) -> Result<Routine> {
    let mut row = get(db, id)?.ok_or_else(|| anyhow::anyhow!("no routine '{id}'"))?;
    let mut reanchor = false;
    if let Some(t) = patch.title {
        let t = clip(t, MAX_TITLE_CHARS);
        if t.is_empty() {
            bail!("the title cannot be empty");
        }
        row.title = t;
    }
    if let Some(p) = patch.prompt {
        let p = p.trim();
        if p.is_empty() || p.chars().count() > MAX_PROMPT_CHARS {
            bail!("the prompt must be 1 to {MAX_PROMPT_CHARS} characters");
        }
        row.prompt = p.to_string();
        reanchor = true;
    }
    if let Some(s) = patch.schedule {
        row.schedule = s.to_string();
        reanchor = true;
    }
    if let Some(z) = patch.tz {
        row.tz = z.to_string();
        reanchor = true;
    }
    if let Some(n) = patch.notes_path {
        row.notes_path = n.map(str::to_string);
    }
    if let Some(e) = patch.expires_at {
        row.expires_at = e;
        if row.status == STATUS_ENDED && e.is_none_or(|t| t > now) {
            row.status = STATUS_ACTIVE.to_string();
            reanchor = true;
        }
    }
    if reanchor {
        row.anchor_at = now;
    }
    db.with_conn(|c| {
        c.execute(
            "UPDATE routines SET title=?2, prompt=?3, schedule=?4, tz=?5, status=?6, notes_path=?7,
                    expires_at=?8, anchor_at=?9, updated_at=?10 WHERE id=?1",
            params![
                id,
                row.title,
                row.prompt,
                row.schedule,
                row.tz,
                row.status,
                row.notes_path,
                row.expires_at,
                row.anchor_at,
                now
            ],
        )?;
        Ok(())
    })?;
    get(db, id)?.ok_or_else(|| anyhow::anyhow!("no routine '{id}'"))
}

pub fn pause(db: &Database, id: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE routines SET status='paused', updated_at=?2 WHERE id=?1 AND status='active'",
            params![id, now],
        )?;
        // A run claimed but not yet started is taken back; one that is running finishes.
        c.execute(
            "DELETE FROM routine_runs WHERE routine_id=?1 AND state='claimed'",
            [id],
        )?;
        Ok(())
    })
}

/// Brings a paused routine back. Nothing planned while it was paused runs.
pub fn resume(db: &Database, id: &str, now: i64) -> Result<()> {
    let active: i64 = db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM routines WHERE status = 'active'",
            [],
            |r| r.get(0),
        )?)
    })?;
    if active >= MAX_ACTIVE {
        bail!("{MAX_ACTIVE} routines are already running; pause or remove one first");
    }
    db.with_conn(|c| {
        c.execute(
            "UPDATE routines SET status='active', anchor_at=?2, updated_at=?2
             WHERE id=?1 AND status='paused'",
            params![id, now],
        )?;
        Ok(())
    })
}

pub fn end(db: &Database, id: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE routines SET status='ended', updated_at=?2 WHERE id=?1 AND status='active'",
            params![id, now],
        )?;
        Ok(())
    })
}

pub fn delete(db: &Database, id: &str) -> Result<bool> {
    db.with_conn(|c| {
        c.execute("DELETE FROM routine_runs WHERE routine_id=?1", [id])?;
        Ok(c.execute("DELETE FROM routines WHERE id=?1", [id])? > 0)
    })
}

/// The newest planned time that was claimed for this routine (any state), or None.
pub fn last_planned(db: &Database, id: &str) -> Result<Option<i64>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT MAX(planned_at) FROM routine_runs WHERE routine_id=?1",
            [id],
            |r| r.get::<_, Option<i64>>(0),
        )?)
    })
}

/// Takes the run for `planned_at`. False when that planned time already has a row, in any state:
/// the run is never started twice.
pub fn claim_run(db: &Database, id: &str, planned_at: i64, folded: i64, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "INSERT OR IGNORE INTO routine_runs (routine_id, planned_at, folded, state, claimed_at)
             VALUES (?1, ?2, ?3, 'claimed', ?4)",
            params![id, planned_at, folded, now],
        )? > 0)
    })
}

/// Gives back a claim whose turn never started (the chat was busy), so the next pass tries again.
pub fn release_claim(db: &Database, id: &str, planned_at: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM routine_runs WHERE routine_id=?1 AND planned_at=?2 AND state='claimed'",
            params![id, planned_at],
        )?;
        Ok(())
    })
}

pub fn mark_running(db: &Database, id: &str, planned_at: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE routine_runs SET state='running' WHERE routine_id=?1 AND planned_at=?2 AND state='claimed'",
            params![id, planned_at],
        )?;
        Ok(())
    })
}

/// Closes a run with its one-line result and keeps it on the routine. Older runs are pruned.
pub fn finish_run(
    db: &Database,
    id: &str,
    planned_at: i64,
    ok: bool,
    result: &str,
    now: i64,
) -> Result<()> {
    let result = clip(result, 300);
    db.with_conn(|c| {
        c.execute(
            "UPDATE routine_runs SET state=?3, finished_at=?4, result=?5
             WHERE routine_id=?1 AND planned_at=?2 AND state IN ('claimed','running')",
            params![
                id,
                planned_at,
                if ok { RUN_DONE } else { RUN_FAILED },
                now,
                result
            ],
        )?;
        c.execute(
            "UPDATE routines SET last_run_at=?2, last_result=?3 WHERE id=?1",
            params![id, now, result],
        )?;
        c.execute(
            "DELETE FROM routine_runs WHERE routine_id=?1 AND planned_at NOT IN
               (SELECT planned_at FROM routine_runs WHERE routine_id=?1
                ORDER BY planned_at DESC LIMIT ?2)",
            params![id, KEEP_RUNS],
        )?;
        Ok(())
    })
}

/// At start: a run still `running` or `claimed` belongs to a process that is gone. It is marked
/// lost and never run again; the routine's next planned time runs as usual.
pub fn settle_after_restart(db: &Database, now: i64) -> Result<usize> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE routines SET last_result='HQ stopped before the last run finished.'
             WHERE id IN (SELECT routine_id FROM routine_runs WHERE state IN ('claimed','running'))",
            [],
        )?;
        Ok(c.execute(
            "UPDATE routine_runs SET state='lost', finished_at=?1,
                    result='HQ stopped before this run finished.'
             WHERE state IN ('claimed','running')",
            [now],
        )?)
    })
}

pub fn recent_runs(db: &Database, id: &str, limit: i64) -> Result<Vec<Run>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {RUN_COLS} FROM routine_runs WHERE routine_id=?1 ORDER BY planned_at DESC LIMIT ?2"
        ))?;
        Ok(stmt
            .query_map(params![id, limit], map_run)?
            .collect::<rusqlite::Result<_>>()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new<'a>(title: &'a str) -> NewRoutine<'a> {
        NewRoutine {
            title,
            prompt: "Check the build.",
            schedule: "{}",
            tz: "Africa/Kampala",
            notes_path: None,
            expires_at: None,
        }
    }

    #[test]
    fn a_planned_time_is_claimed_once_in_any_state() {
        let db = Database::open_memory().unwrap();
        let r = create(&db, &new("Build"), 100).unwrap();
        assert!(claim_run(&db, &r.id, 200, 0, 201).unwrap());
        assert!(
            !claim_run(&db, &r.id, 200, 0, 202).unwrap(),
            "claimed twice"
        );
        mark_running(&db, &r.id, 200).unwrap();
        finish_run(&db, &r.id, 200, true, "All green.", 210).unwrap();
        assert!(
            !claim_run(&db, &r.id, 200, 0, 220).unwrap(),
            "after it finished"
        );
        assert_eq!(last_planned(&db, &r.id).unwrap(), Some(200));
        assert_eq!(
            get(&db, &r.id).unwrap().unwrap().last_result.as_deref(),
            Some("All green.")
        );
    }

    #[test]
    fn a_busy_claim_is_given_back_but_a_started_run_is_not() {
        let db = Database::open_memory().unwrap();
        let r = create(&db, &new("Build"), 100).unwrap();
        assert!(claim_run(&db, &r.id, 200, 0, 201).unwrap());
        release_claim(&db, &r.id, 200).unwrap();
        assert!(claim_run(&db, &r.id, 200, 0, 202).unwrap());
        mark_running(&db, &r.id, 200).unwrap();
        release_claim(&db, &r.id, 200).unwrap();
        assert!(!claim_run(&db, &r.id, 200, 0, 203).unwrap());
    }

    #[test]
    fn pause_takes_back_a_claim_that_has_not_started_and_resume_skips_the_gap() {
        let db = Database::open_memory().unwrap();
        let r = create(&db, &new("Build"), 100).unwrap();
        claim_run(&db, &r.id, 200, 0, 201).unwrap();
        pause(&db, &r.id, 202).unwrap();
        assert_eq!(get(&db, &r.id).unwrap().unwrap().status, STATUS_PAUSED);
        assert!(
            claim_run(&db, &r.id, 200, 0, 203).unwrap(),
            "the claim was taken back"
        );
        resume(&db, &r.id, 5000).unwrap();
        let back = get(&db, &r.id).unwrap().unwrap();
        assert_eq!(
            (back.status.as_str(), back.anchor_at),
            (STATUS_ACTIVE, 5000)
        );
    }

    #[test]
    fn an_edit_to_what_runs_moves_the_anchor_and_a_title_change_does_not() {
        let db = Database::open_memory().unwrap();
        let r = create(&db, &new("Build"), 100).unwrap();
        let t = update(
            &db,
            &r.id,
            &Patch {
                title: Some("Builds"),
                ..Default::default()
            },
            300,
        )
        .unwrap();
        assert_eq!((t.title.as_str(), t.anchor_at), ("Builds", 100));
        let p = update(
            &db,
            &r.id,
            &Patch {
                prompt: Some("Check tests."),
                ..Default::default()
            },
            400,
        )
        .unwrap();
        assert_eq!((p.prompt.as_str(), p.anchor_at), ("Check tests.", 400));
    }

    #[test]
    fn a_restart_marks_unfinished_runs_lost_and_the_cap_holds() {
        let db = Database::open_memory().unwrap();
        let r = create(&db, &new("Build"), 100).unwrap();
        claim_run(&db, &r.id, 200, 0, 201).unwrap();
        mark_running(&db, &r.id, 200).unwrap();
        assert_eq!(settle_after_restart(&db, 300).unwrap(), 1);
        assert_eq!(recent_runs(&db, &r.id, 5).unwrap()[0].state, RUN_LOST);
        for i in 1..MAX_ACTIVE {
            create(&db, &new(&format!("r{i}")), 100).unwrap();
        }
        assert!(create(&db, &new("one too many"), 100).is_err());
        assert_eq!(find(&db, &r.id[..8]).unwrap().id, r.id);
    }

    #[test]
    fn deleting_a_routine_removes_its_runs() {
        let db = Database::open_memory().unwrap();
        let r = create(&db, &new("Build"), 100).unwrap();
        claim_run(&db, &r.id, 200, 0, 201).unwrap();
        assert!(delete(&db, &r.id).unwrap());
        assert!(recent_runs(&db, &r.id, 5).unwrap().is_empty());
    }
}
