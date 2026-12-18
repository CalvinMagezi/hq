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
    pub host: String,
    pub repo: String,
    pub branch: String,
    pub time_limit_secs: i64,
    pub max_helpers: i64,
    pub created_at: i64,
    pub ends_at: i64,
    /// What the card's helpers may spend in all, in US cents; `None` for no dollar cap.
    pub spend_cap_cents: Option<i64>,
}

const COLS: &str = "id, scope, folder, host, repo, branch, time_limit_secs, max_helpers, created_at, ends_at, spend_cap_cents";

fn read(r: &Row<'_>) -> rusqlite::Result<CardRow> {
    Ok(CardRow {
        id: r.get(0)?,
        scope: r.get(1)?,
        folder: r.get(2)?,
        host: r.get(3)?,
        repo: r.get(4)?,
        branch: r.get(5)?,
        time_limit_secs: r.get(6)?,
        max_helpers: r.get(7)?,
        created_at: r.get(8)?,
        ends_at: r.get(9)?,
        spend_cap_cents: r.get(10)?,
    })
}

/// Stores a new card for `scope`, ending the one it had (a second card is a second approval).
pub fn create(
    db: &Database,
    scope: &str,
    fields: (&str, &str, &str, &str),
    limits: (i64, i64),
    now: i64,
) -> Result<CardRow> {
    create_capped(db, scope, fields, limits, None, now)
}

/// [`create`] with a dollar cap in US cents.
pub fn create_capped(
    db: &Database,
    scope: &str,
    fields: (&str, &str, &str, &str),
    limits: (i64, i64),
    spend_cap_cents: Option<i64>,
    now: i64,
) -> Result<CardRow> {
    let (folder, host, repo, branch) = fields;
    let (time_limit_secs, max_helpers) = limits;
    let id = format!("job-{}", uuid::Uuid::new_v4().simple());
    db.with_conn(|c| {
        c.execute(
            "UPDATE job_cards SET ended_at = ?2, ended_why = 'replaced'
             WHERE scope = ?1 AND ended_at IS NULL",
            params![scope, now],
        )?;
        c.execute(
            "INSERT INTO job_cards (id, scope, folder, host, repo, branch, time_limit_secs,
                                    max_helpers, created_at, ends_at, spend_cap_cents)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                id,
                scope,
                folder,
                host,
                repo,
                branch,
                time_limit_secs,
                max_helpers,
                now,
                now + time_limit_secs,
                spend_cap_cents
            ],
        )?;
        Ok(())
    })?;
    Ok(CardRow {
        id,
        scope: scope.into(),
        folder: folder.into(),
        host: host.into(),
        repo: repo.into(),
        branch: branch.into(),
        time_limit_secs,
        max_helpers,
        created_at: now,
        ends_at: now + time_limit_secs,
        spend_cap_cents,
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

/// The newest card of chat `scope`, in force or over, for its brief.
pub fn latest_for_scope(db: &Database, scope: &str) -> Result<Option<CardRow>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {COLS} FROM job_cards WHERE scope = ?1 ORDER BY created_at DESC LIMIT 1"
            ),
            params![scope],
            read,
        )
        .optional()?)
    })
}

/// When and why a card ended, or `None` while it is in force or when the card is unknown.
pub fn ended(db: &Database, id: &str) -> Result<Option<(i64, String)>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT ended_at, COALESCE(ended_why, '') FROM job_cards
             WHERE id = ?1 AND ended_at IS NOT NULL",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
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

/// Every card in force at `now`, whichever chat holds it, the one that ends last first. For the
/// night read, which asks whether any card still covers the hours until morning.
pub fn in_force(db: &Database, now: i64) -> Result<Vec<CardRow>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLS} FROM job_cards
             WHERE ended_at IS NULL AND ends_at > ?1
             ORDER BY ends_at DESC"
        ))?;
        let rows = stmt.query_map(params![now], read)?;
        Ok(rows.collect::<rusqlite::Result<Vec<CardRow>>>()?)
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

/// The card `session` started under, in force or not.
pub fn card_of_session(db: &Database, session: &str) -> Result<Option<String>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT card_id FROM job_card_sessions WHERE session_id = ?1",
            params![session],
            |r| r.get(0),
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

/// What the helpers of `card` have spent so far, in US cents, from the usage ledger rows the
/// harness collector wrote under their session ids (the same figure a desk cap reads).
pub fn spent_cents(db: &Database, card: &str) -> Result<i64> {
    db.with_conn(|c| {
        let usd: f64 = c.query_row(
            "SELECT COALESCE(SUM(o.cost_usd), 0) FROM task_outcomes o
             JOIN job_card_sessions s ON s.session_id = o.session_id
             WHERE s.card_id = ?1 AND o.origin = 'harness'",
            params![card],
            |r| r.get(0),
        )?;
        Ok((usd * 100.0).round() as i64)
    })
}

/// Cards in force at `now` that carry a dollar cap.
pub fn capped_active(db: &Database, now: i64) -> Result<Vec<CardRow>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLS} FROM job_cards
             WHERE ended_at IS NULL AND ends_at > ?1 AND spend_cap_cents IS NOT NULL"
        ))?;
        let rows = stmt.query_map(params![now], read)?;
        Ok(rows.collect::<rusqlite::Result<Vec<CardRow>>>()?)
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

/// Records a helper under `card` (its start still to happen) and holds it to the strict sandbox, in one write. Refused when the
/// card already started its allowance, so two starts at once cannot pass the cap together.
pub fn link_session(db: &Database, card: &CardRow, session: &str, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        // The count is read first and the slot written after it, so the write lock is taken first
        // (`write_tx`): a second start at the same moment waits and then sees the first one's slot,
        // where a deferred transaction made it fail with "database is locked".
        let tx = crate::write_tx::immediate(c)?;
        // Slots count while a start is under way (`confirmed = 0`) and after it happened, so two
        // starts at once cannot both pass the cap; a start that fails gives its slot back.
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
            "INSERT OR IGNORE INTO job_card_sessions (session_id, card_id, started_at, confirmed)
             VALUES (?1, ?2, ?3, 0)",
            params![session, card.id, now],
        )?;
        crate::session_policies::hold_strict(&tx, session)?;
        tx.commit()?;
        Ok(true)
    })
}

/// Ends the card in force for `scope` and says which one it was, or `None` when there was none.
/// Sessions are stopped by the caller afterwards ([`sessions_of`]): the card is over first, so a
/// helper that cannot be stopped has nothing pre-approved in the meantime.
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

/// Ends every card that is not ended (stop everything). Returns the cards ended.
pub fn end_all(db: &Database, why: &str, now: i64) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT id FROM job_cards WHERE ended_at IS NULL")?;
        let ids = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        c.execute(
            "UPDATE job_cards SET ended_at = ?1, ended_why = ?2 WHERE ended_at IS NULL",
            params![now, why],
        )?;
        Ok(ids)
    })
}

/// Gives back the slot a helper took when its start did not happen. Only a link still waiting to
/// be confirmed is removed ([`confirm_session`] fixes it), so a running helper never loses its card.
pub fn release_session(db: &Database, session: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM job_card_sessions WHERE session_id = ?1 AND confirmed = 0",
            params![session],
        )?;
        Ok(())
    })
}

/// Marks a helper's start as having happened: its slot stays used for good.
pub fn confirm_session(db: &Database, session: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE job_card_sessions SET confirmed = 1 WHERE session_id = ?1",
            params![session],
        )?;
        Ok(())
    })
}

/// Helpers of cards ended since `since` (any reason), confirmed or not, to stop if one is running.
/// A link never confirmed (the daemon died, or the write failed) still names a helper that may be
/// up; only a card that is over is listed, so a launch still in progress under a live card is not.
pub fn sessions_of_ended_since(db: &Database, since: i64) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT s.session_id FROM job_card_sessions s
             JOIN job_cards k ON k.id = s.card_id
             WHERE k.ended_at IS NOT NULL AND k.ended_at >= ?1",
        )?;
        let rows = stmt.query_map(params![since], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    })
}

pub fn sessions_of(db: &Database, card: &str) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT session_id FROM job_card_sessions WHERE card_id = ?1")?;
        let rows = stmt.query_map(params![card], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    })
}

/// Cards past their time that are not yet ended: the sweep ends them (they pre-approve and admit
/// nothing from their time on, ended or not).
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
        create(
            db,
            scope,
            ("/work/app", "laptop", "acme/app", "hq/x"),
            (3600, 2),
            now,
        )
        .unwrap()
    }

    #[test]
    fn a_dollar_cap_is_stored_and_read_back() {
        let db = Database::open_memory().unwrap();
        let c = create_capped(
            &db,
            "web:t1",
            ("/work/app", "laptop", "acme/app", "hq/x"),
            (3600, 2),
            Some(2_500),
            1000,
        )
        .unwrap();
        assert_eq!(c.spend_cap_cents, Some(2_500));
        let read = active_for_scope(&db, "web:t1", 1001).unwrap().unwrap();
        assert_eq!(read.spend_cap_cents, Some(2_500));
        assert_eq!(make(&db, "web:t2", 1000).spend_cap_cents, None);
    }

    #[test]
    fn spend_is_summed_over_the_cards_helpers_only_and_capped_cards_are_listed() {
        use crate::task_outcomes::{TaskOutcome, insert_if_new};
        let db = Database::open_memory().unwrap();
        let c = create_capped(
            &db,
            "s1",
            ("/work/app", "laptop", "acme/app", "hq/x"),
            (3600, 3),
            Some(500),
            1000,
        )
        .unwrap();
        assert!(link_session(&db, &c, "h1", 1001).unwrap());
        for (session, usd, ext) in [("h1", 1.25, "a"), ("h1", 0.5, "b"), ("other", 9.0, "c")] {
            let mut o = TaskOutcome::now(session, 0, "m", "claude", "harness");
            o.origin = "harness".into();
            o.cost_usd = usd;
            o.external_id = Some(ext.into());
            db.with_conn(|conn| insert_if_new(conn, &o)).unwrap();
        }
        assert_eq!(spent_cents(&db, &c.id).unwrap(), 175);
        assert_eq!(capped_active(&db, 1002).unwrap().len(), 1);
        assert!(capped_active(&db, 1000 + 3600).unwrap().is_empty());
        make(&db, "s2", 1000);
        assert_eq!(
            capped_active(&db, 1002).unwrap().len(),
            1,
            "uncapped cards are not listed"
        );
    }

    #[test]
    fn a_card_belongs_to_its_chat_and_lapses() {
        let db = Database::open_memory().unwrap();
        let c = make(&db, "web:t1", 1000);
        assert_eq!(c.host, "laptop");
        let found = active_for_scope(&db, "web:t1", 1001).unwrap().unwrap();
        assert_eq!((found.id, found.host), (c.id, "laptop".to_string()));
        assert!(active_for_scope(&db, "web:t2", 1001).unwrap().is_none());
        assert!(
            active_for_scope(&db, "web:t1", 1000 + 3600)
                .unwrap()
                .is_none()
        );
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
        assert!(end_scope(&db, "s1", "owner", 1040).unwrap().is_some());
        assert!(active_for_session(&db, "h1", 1050).unwrap().is_none());
    }

    #[test]
    fn a_start_that_did_not_happen_gives_its_slot_back_and_a_started_one_keeps_it() {
        let db = Database::open_memory().unwrap();
        let c = make(&db, "s1", 1000);
        assert!(link_session(&db, &c, "h1", 1001).unwrap());
        assert!(link_session(&db, &c, "h2", 1001).unwrap());
        assert!(
            !link_session(&db, &c, "h3", 1001).unwrap(),
            "both slots are taken"
        );
        release_session(&db, "h2").unwrap();
        assert!(
            link_session(&db, &c, "h3", 1002).unwrap(),
            "the slot came back"
        );
        confirm_session(&db, "h1").unwrap();
        release_session(&db, "h1").unwrap();
        assert!(
            is_job_session(&db, "h1").unwrap(),
            "a started helper keeps its slot"
        );
        assert_eq!(helpers_started(&db, &c.id).unwrap(), 2);
    }

    /// Mutation: `link_session` goes back to a deferred transaction. Starts that arrive together
    /// then fail with "database is locked" instead of one waiting for the other, and the
    /// `unwrap`s below fail; the card's cap of two must still hold.
    #[test]
    fn starts_at_the_same_moment_wait_their_turn_and_the_cap_holds() {
        use std::sync::{Arc, Barrier};
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&dir.path().join("_data").join("vault.db")).unwrap());
        // Many short rounds: the failure needs a commit to land between a start's first read and
        // its write, which one round rarely shows.
        for round in 0..40 {
            let card = make(&db, &format!("s{round}"), 1000);
            let barrier = Arc::new(Barrier::new(8));
            let handles: Vec<_> = (0..8)
                .map(|n| {
                    let (db, card, barrier) = (db.clone(), card.clone(), barrier.clone());
                    std::thread::spawn(move || {
                        barrier.wait();
                        link_session(&db, &card, &format!("h{round}-{n}"), 1001).unwrap()
                    })
                })
                .collect();
            let taken = handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(|ok| *ok)
                .count();
            assert_eq!(taken, 2, "round {round}: exactly the card's two slots");
            assert_eq!(helpers_started(&db, &card.id).unwrap(), 2);
        }
    }

    #[test]
    fn ending_says_what_it_ended_and_end_all_ends_every_card() {
        let db = Database::open_memory().unwrap();
        assert!(
            end_scope(&db, "s1", "owner", 1000).unwrap().is_none(),
            "nothing to end"
        );
        let a = make(&db, "s1", 1000);
        let b = make(&db, "s2", 1000);
        let ended = end_all(&db, "stopped everything", 1010).unwrap();
        assert_eq!(ended.len(), 2);
        assert!(ended.contains(&a.id) && ended.contains(&b.id));
        assert!(active_for_scope(&db, "s1", 1011).unwrap().is_none());
        assert!(end_all(&db, "again", 1012).unwrap().is_empty());
    }

    #[test]
    fn helpers_of_ended_cards_are_listed_confirmed_or_not_and_live_cards_are_not() {
        let db = Database::open_memory().unwrap();
        let c = make(&db, "s1", 1000);
        assert!(
            link_session(&db, &c, "h1", 1001).unwrap(),
            "never confirmed"
        );
        assert!(link_session(&db, &c, "h2", 1001).unwrap());
        confirm_session(&db, "h2").unwrap();
        assert!(
            sessions_of_ended_since(&db, 0).unwrap().is_empty(),
            "the card is live"
        );
        end_scope(&db, "s1", "owner", 1010).unwrap();
        let mut listed = sessions_of_ended_since(&db, 0).unwrap();
        listed.sort();
        assert_eq!(listed, ["h1", "h2"]);
        assert!(
            sessions_of_ended_since(&db, 2000).unwrap().is_empty(),
            "too old"
        );
    }
}
