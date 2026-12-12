//! Job cards and the helpers they started (`sql/207_job_cards.sql`). The card's own rules live in
//! `hq_core::job_card`; this module stores and reads rows. Only the `job_card` tool, after the
//! owner approved the call, creates one.

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};

use crate::Database;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardRow {
    pub id: String,
    pub scope: String,
    pub folder: String,
    pub repo: String,
    pub branch: String,
    pub time_limit_secs: i64,
    pub max_helpers: i64,
    pub created_at: i64,
    pub ends_at: i64,
}

const COLS: &str =
    "id, scope, folder, repo, branch, time_limit_secs, max_helpers, created_at, ends_at";

fn read(r: &Row<'_>) -> rusqlite::Result<CardRow> {
    Ok(CardRow {
        id: r.get(0)?,
        scope: r.get(1)?,
        folder: r.get(2)?,
        repo: r.get(3)?,
        branch: r.get(4)?,
        time_limit_secs: r.get(5)?,
        max_helpers: r.get(6)?,
        created_at: r.get(7)?,
        ends_at: r.get(8)?,
    })
}

/// Stores a new card for `scope`, ending the one it had (a second card is a second approval).
pub fn create(
    db: &Database,
    scope: &str,
    fields: (&str, &str, &str),
    limits: (i64, i64),
    now: i64,
) -> Result<CardRow> {
    let (folder, repo, branch) = fields;
    let (time_limit_secs, max_helpers) = limits;
    let id = format!("job-{}", uuid::Uuid::new_v4().simple());
    db.with_conn(|c| {
        c.execute(
            "UPDATE job_cards SET ended_at = ?2, ended_why = 'replaced'
             WHERE scope = ?1 AND ended_at IS NULL",
            params![scope, now],
        )?;
        c.execute(
            "INSERT INTO job_cards (id, scope, folder, repo, branch, time_limit_secs,
                                    max_helpers, created_at, ends_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                scope,
                folder,
                repo,
                branch,
                time_limit_secs,
                max_helpers,
                now,
                now + time_limit_secs
            ],
        )?;
        Ok(())
    })?;
    Ok(CardRow {
        id,
        scope: scope.into(),
        folder: folder.into(),
        repo: repo.into(),
        branch: branch.into(),
        time_limit_secs,
        max_helpers,
        created_at: now,
        ends_at: now + time_limit_secs,
    })
}

pub fn get(db: &Database, id: &str) -> Result<Option<CardRow>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM job_cards WHERE id = ?1"),
            params![id],
            read,
        )
        .optional()?)
    })
}

/// The card in force for chat `scope` at `now`: not ended and not past its time.
pub fn active_for_scope(db: &Database, scope: &str, now: i64) -> Result<Option<CardRow>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {COLS} FROM job_cards
                 WHERE scope = ?1 AND ended_at IS NULL AND ends_at > ?2
                 ORDER BY created_at DESC LIMIT 1"
            ),
            params![scope, now],
            read,
        )
        .optional()?)
    })
}

/// The card in force for the helper `session`, if it was started under one.
pub fn active_for_session(db: &Database, session: &str, now: i64) -> Result<Option<CardRow>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {COLS} FROM job_cards
                 WHERE ended_at IS NULL AND ends_at > ?2
                   AND id = (SELECT card_id FROM job_card_sessions WHERE session_id = ?1)"
            ),
            params![session, now],
            read,
        )
        .optional()?)
    })
}

/// Whether `session` was started under any job card, in force or not.
pub fn is_job_session(db: &Database, session: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM job_card_sessions WHERE session_id = ?1)",
            params![session],
            |r| r.get(0),
        )?)
    })
}

/// Helpers started under `card`.
pub fn helpers_started(db: &Database, card: &str) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM job_card_sessions WHERE card_id = ?1",
            params![card],
            |r| r.get(0),
        )?)
    })
}

/// Records a helper under `card` and holds it to the strict sandbox, in one write. Refused when the
/// card already started its allowance, so two starts at once cannot pass the cap together.
pub fn link_session(db: &Database, card: &CardRow, session: &str, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        let tx = c.unchecked_transaction()?;
        let started: i64 = tx.query_row(
            "SELECT COUNT(*) FROM job_card_sessions WHERE card_id = ?1",
            params![card.id],
            |r| r.get(0),
        )?;
        let live: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM job_cards
                           WHERE id = ?1 AND ended_at IS NULL AND ends_at > ?2)",
            params![card.id, now],
            |r| r.get(0),
        )?;
        if started >= card.max_helpers || !live {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR IGNORE INTO job_card_sessions (session_id, card_id, started_at)
             VALUES (?1, ?2, ?3)",
            params![session, card.id, now],
        )?;
        crate::session_policies::hold_strict(&tx, session)?;
        tx.commit()?;
        Ok(true)
    })
}

/// Ends the card in force for `scope`; the helpers it started are listed by [`sessions_of`].
pub fn end_scope(db: &Database, scope: &str, why: &str, now: i64) -> Result<Option<String>> {
    db.with_conn(|c| {
        let id: Option<String> = c
            .query_row(
                "SELECT id FROM job_cards WHERE scope = ?1 AND ended_at IS NULL",
                params![scope],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = &id {
            c.execute(
                "UPDATE job_cards SET ended_at = ?2, ended_why = ?3 WHERE id = ?1",
                params![id, now, why],
            )?;
        }
        Ok(id)
    })
}

pub fn sessions_of(db: &Database, card: &str) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT session_id FROM job_card_sessions WHERE card_id = ?1")?;
        let rows = stmt.query_map(params![card], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    })
}

/// Cards past their time that are not yet ended: the sweep stops their helpers and ends them.
pub fn expired(db: &Database, now: i64) -> Result<Vec<CardRow>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLS} FROM job_cards WHERE ended_at IS NULL AND ends_at <= ?1"
        ))?;
        let rows = stmt.query_map(params![now], read)?;
        Ok(rows.collect::<rusqlite::Result<Vec<CardRow>>>()?)
    })
}

pub fn end_card(db: &Database, card: &str, why: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE job_cards SET ended_at = ?2, ended_why = ?3 WHERE id = ?1 AND ended_at IS NULL",
            params![card, now, why],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(db: &Database, scope: &str, now: i64) -> CardRow {
        create(db, scope, ("/work/app", "acme/app", "hq/x"), (3600, 2), now).unwrap()
    }

    #[test]
    fn a_card_belongs_to_its_chat_and_lapses() {
        let db = Database::open_memory().unwrap();
        let c = make(&db, "s1", 1000);
        assert_eq!(active_for_scope(&db, "s1", 1001).unwrap().unwrap().id, c.id);
        assert!(active_for_scope(&db, "s2", 1001).unwrap().is_none());
        assert!(active_for_scope(&db, "s1", 1000 + 3600).unwrap().is_none());
        assert_eq!(expired(&db, 1000 + 3600).unwrap().len(), 1);
    }

    #[test]
    fn a_new_card_replaces_the_old_one_and_helpers_are_capped() {
        let db = Database::open_memory().unwrap();
        let first = make(&db, "s1", 1000);
        let second = make(&db, "s1", 1010);
        assert!(
            active_for_scope(&db, "s1", 1020)
                .unwrap()
                .is_some_and(|c| c.id == second.id)
        );
        assert!(
            !link_session(&db, &first, "h0", 1020).unwrap(),
            "ended card"
        );
        assert!(link_session(&db, &second, "h1", 1020).unwrap());
        assert!(link_session(&db, &second, "h2", 1021).unwrap());
        assert!(
            !link_session(&db, &second, "h3", 1022).unwrap(),
            "over the cap"
        );
        assert_eq!(helpers_started(&db, &second.id).unwrap(), 2);
        assert!(is_job_session(&db, "h1").unwrap());
        let strict = db
            .with_conn(|c| crate::session_policies::is_held_strict(c, "h1"))
            .unwrap();
        assert!(strict);
        assert!(active_for_session(&db, "h1", 1030).unwrap().is_some());
        end_scope(&db, "s1", "owner", 1040).unwrap();
        assert!(active_for_session(&db, "h1", 1050).unwrap().is_none());
    }
}
