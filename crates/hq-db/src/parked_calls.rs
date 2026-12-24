//! Calls parked after the owner did not answer within the turn's wait (`sql/206_parked_calls.sql`).
//!
//! The governance layer parks a call; the web server starts a turn when the owner answers, tells
//! the owner when a request expires or an answer could not be used, and drops every row on "Stop
//! everything". Nothing here approves anything: an approval is still the signed item the call's gate
//! spends.
//!
//! A row belongs to one request (`item_id`). The same call asked again later is a new request and
//! gets a new row's worth of state; a request that was cancelled or settled is never parked again.

use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, params};

use crate::Database;

pub const PARKED: &str = "parked";
pub const RESUMING: &str = "resuming";
pub const RESUMED: &str = "resumed";
/// A slot held for a call that is asking inside its turn ([`reserve`]); not yet a parked call.
pub const RESERVED: &str = "reserved";
/// Most calls one chat may have parked. Parked calls are outside the cap of five waiting cards (a
/// job must be able to go on asking), so this is the bound on cards: a chat at it gets no new card
/// until the owner answers one.
pub const MAX_PARKED_PER_CHAT: i64 = 15;
/// How long a settled row is kept for the owner's record before it is deleted.
pub const KEEP_SETTLED_SECS: i64 = 7 * 24 * 3600;
/// A row a pass has held this long without settling it is given back (HQ restarted mid-start).
pub const STALE_CLAIM_SECS: i64 = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parked {
    pub id: String,
    pub scope: String,
    pub dedup_key: String,
    pub tool: String,
    pub args_json: String,
    pub tainted: bool,
    pub status: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub item_id: Option<String>,
}

const COLS: &str =
    "id, scope, dedup_key, tool, args_json, tainted, status, created_at, expires_at, item_id";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Parked> {
    Ok(Parked {
        id: r.get(0)?,
        scope: r.get(1)?,
        dedup_key: r.get(2)?,
        tool: r.get(3)?,
        args_json: r.get(4)?,
        tainted: r.get::<_, i64>(5)? != 0,
        status: r.get(6)?,
        created_at: r.get(7)?,
        expires_at: r.get(8)?,
        item_id: r.get(9)?,
    })
}

/// A slot in the chat's bound taken before the card is made (status `reserved`): the call asks
/// the owner for up to a minute inside its turn, and the bound must hold for the cards in that
/// window too, so five calls asking at once cannot all pass a check made before any of them wrote.
/// `Ok(false)` when the chat is at its bound. The count and the write are one statement, so they
/// cannot interleave with another caller's. A reservation that is never promoted
/// ([`park`]) or released ([`unreserve`]) is deleted by [`recover_stale`].
pub fn reserve(
    db: &Database,
    scope: &str,
    dedup_key: &str,
    tool: &str,
    args_json: &str,
    tainted: bool,
    fallback_expires_at: i64,
) -> Result<bool> {
    let now = chrono::Utc::now().timestamp();
    db.with_conn(|c| {
        let n = c.execute(
            "INSERT INTO parked_calls
               (id, scope, dedup_key, tool, args_json, tainted, status, created_at, expires_at,
                item_id)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, 'reserved', ?7, ?8, NULL
             WHERE (SELECT COUNT(*) FROM parked_calls
                    WHERE scope = ?2 AND status IN ('parked','resuming','reserved')
                      AND dedup_key <> ?3) < ?9
             ON CONFLICT(dedup_key) DO UPDATE SET scope = excluded.scope, tool = excluded.tool,
               args_json = excluded.args_json, tainted = excluded.tainted, status = 'reserved',
               created_at = excluded.created_at, expires_at = excluded.expires_at,
               item_id = NULL, settled_at = NULL, claimed_at = NULL",
            params![
                uuid::Uuid::new_v4().to_string(),
                scope,
                dedup_key,
                tool,
                args_json,
                tainted as i64,
                now,
                fallback_expires_at,
                MAX_PARKED_PER_CHAT
            ],
        )?;
        Ok(n > 0)
    })
}

/// Gives back a reservation the call did not need (the owner answered inside the wait, or the card
/// was refused). Leaves every other row alone.
pub fn unreserve(db: &Database, dedup_key: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM parked_calls WHERE dedup_key = ?1 AND status = 'reserved'",
            [dedup_key],
        )?;
        Ok(())
    })
}

/// Parks the call behind `dedup_key`, for the request that is current now. Ok means a parked row
/// exists for this request; anything else is an error, so a caller never tells a model "parked"
/// for a call nothing will resume. A reservation ([`reserve`]) becomes the parked row; a call with
/// none is inserted only if the chat is below its bound, in one statement. A row that was cancelled
/// or settled is never brought back here: only a new request does that, through [`reserve`]. The
/// row lasts as long as the request's own approval can be spent (`fallback_expires_at` when the
/// request carries no expiry).
pub fn park(
    db: &Database,
    scope: &str,
    dedup_key: &str,
    tool: &str,
    args_json: &str,
    tainted: bool,
    fallback_expires_at: i64,
) -> Result<()> {
    let (item_id, expires_at) = match crate::value_items::latest_item_by_dedup(db, dedup_key)? {
        Some((id, expiry)) => (
            Some(id),
            expiry.map_or(fallback_expires_at, |at| at.timestamp()),
        ),
        None => (None, fallback_expires_at),
    };
    let now = chrono::Utc::now().timestamp();
    db.with_conn(|c| {
        let existing: Option<String> = c
            .query_row(
                "SELECT status FROM parked_calls WHERE dedup_key = ?1",
                [dedup_key],
                |r| r.get(0),
            )
            .optional()?;
        match existing.as_deref() {
            None => {
                let n = c.execute(
                    "INSERT INTO parked_calls
                       (id, scope, dedup_key, tool, args_json, tainted, status, created_at,
                        expires_at, item_id)
                     SELECT ?1, ?2, ?3, ?4, ?5, ?6, 'parked', ?7, ?8, ?9
                     WHERE (SELECT COUNT(*) FROM parked_calls
                            WHERE scope = ?2 AND status IN ('parked','resuming','reserved')) < ?10",
                    params![
                        uuid::Uuid::new_v4().to_string(),
                        scope,
                        dedup_key,
                        tool,
                        args_json,
                        tainted as i64,
                        now,
                        expires_at,
                        item_id,
                        MAX_PARKED_PER_CHAT
                    ],
                )?;
                if n == 0 {
                    bail!("this chat already has {MAX_PARKED_PER_CHAT} calls parked");
                }
            }
            Some(RESERVED) => {
                let n = c.execute(
                    "UPDATE parked_calls SET status = 'parked', item_id = ?2, expires_at = ?3,
                       tainted = ?4, args_json = ?5, tool = ?6
                     WHERE dedup_key = ?1 AND status = 'reserved'",
                    params![
                        dedup_key,
                        item_id,
                        expires_at,
                        tainted as i64,
                        args_json,
                        tool
                    ],
                )?;
                if n == 0 {
                    bail!("the reservation for this request is gone");
                }
            }
            Some(PARKED) => {} // parked already (the call was made again while it waited)
            Some(status) => bail!("this request is not parked (it is {status})"),
        }
        Ok(())
    })
}

/// Every call still parked, oldest first.
pub fn list_parked(db: &Database) -> Result<Vec<Parked>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLS} FROM parked_calls WHERE status = 'parked' ORDER BY created_at, rowid"
        ))?;
        Ok(stmt
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// How many calls of this chat are parked (waiting, or being resumed).
pub fn count_parked(db: &Database, scope: &str) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM parked_calls WHERE scope = ?1 AND status IN ('parked','resuming','reserved')",
            [scope],
            |r| r.get(0),
        )?)
    })
}

/// The row a run-time check applies to: the one for the request that is current, for as long as
/// that request's approval can still be spent (until it expires), unless the check already ran.
pub fn open_for_recheck(db: &Database, dedup_key: &str) -> Result<Option<Parked>> {
    let now = chrono::Utc::now().timestamp();
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {COLS} FROM parked_calls
                 WHERE dedup_key = ?1 AND status <> 'spent' AND expires_at > ?2
                   AND item_id IS (SELECT id FROM value_items WHERE dedup_key = ?1
                                   ORDER BY created_at DESC, rowid DESC LIMIT 1)"
            ),
            params![dedup_key, now],
            row,
        )
        .optional()?)
    })
}

/// The approval for this request was spent (or refused at run time): the row has done its job and
/// no later ask of the same call is judged by it.
pub fn mark_used(db: &Database, dedup_key: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE parked_calls SET status = 'spent', settled_at = ?2
             WHERE dedup_key = ?1 AND status NOT IN ('spent','cancelled')",
            params![dedup_key, chrono::Utc::now().timestamp()],
        )?;
        Ok(())
    })
}

pub fn get(db: &Database, dedup_key: &str) -> Result<Option<Parked>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM parked_calls WHERE dedup_key = ?1"),
            [dedup_key],
            row,
        )
        .optional()?)
    })
}

/// Takes a parked call for the pass that will report on it. False when another pass has it, or it
/// was cancelled meanwhile, so a call is never reported twice.
pub fn claim(db: &Database, id: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE parked_calls SET status = 'resuming', claimed_at = ?2
             WHERE id = ?1 AND status = 'parked'",
            params![id, chrono::Utc::now().timestamp()],
        )? > 0)
    })
}

/// Gives a claimed call back (the chat was busy, or the pass ended early).
pub fn release(db: &Database, id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE parked_calls SET status = 'parked', claimed_at = NULL
             WHERE id = ?1 AND status = 'resuming'",
            [id],
        )?;
        Ok(())
    })
}

/// Gives back every row held since before `older_than` without being settled: HQ stopped while a
/// pass held it. Returns how many. A reservation left by a turn that died is parked when its card
/// still waits, and dropped when it does not.
pub fn recover_stale(db: &Database, older_than: i64) -> Result<usize> {
    db.with_conn(|c| {
        settle_reserved(c, older_than, None)?;
        Ok(c.execute(
            "UPDATE parked_calls SET status = 'parked', claimed_at = NULL
             WHERE status = 'resuming' AND COALESCE(claimed_at, 0) < ?1",
            [older_than],
        )?)
    })
}

/// The reply of one chat was ended from outside (Stop, Send now) while its calls were asking: what
/// it still waits for is parked now, so an answer given a second later is not lost.
pub fn recover_ended_turn(db: &Database, scope: &str) -> Result<()> {
    db.with_conn(|c| settle_reserved(c, i64::MAX, Some(scope)))
}

/// A reservation outlives its wait only if the turn died inside it. When its card is still the
/// owner's to answer, the call is parked like any other, so their yes resumes the job; with no card
/// there is nothing to wait for. `scope` limits it to one chat.
fn settle_reserved(c: &rusqlite::Connection, older_than: i64, scope: Option<&str>) -> Result<()> {
    c.execute(
        "UPDATE parked_calls SET status = 'parked',
           item_id = (SELECT v.id FROM value_items v WHERE v.dedup_key = parked_calls.dedup_key
                      ORDER BY v.created_at DESC, v.rowid DESC LIMIT 1)
         WHERE status = 'reserved' AND created_at < ?1 AND (?2 IS NULL OR scope = ?2)
           AND (SELECT v.state IN ('pending','routed','delivered')
                       OR (v.state = 'engaged' AND v.engagement = 'approved')
                FROM value_items v WHERE v.dedup_key = parked_calls.dedup_key
                ORDER BY v.created_at DESC, v.rowid DESC LIMIT 1)",
        params![older_than, scope],
    )?;
    c.execute(
        "DELETE FROM parked_calls
         WHERE status = 'reserved' AND created_at < ?1 AND (?2 IS NULL OR scope = ?2)",
        params![older_than, scope],
    )?;
    Ok(())
}

/// Ends a call's parking with its outcome (`resumed`, `declined`, `expired`, `retired`, `spent`).
/// Never moves a cancelled row.
pub fn settle(db: &Database, id: &str, status: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE parked_calls SET status = ?2, settled_at = ?3
             WHERE id = ?1 AND status IN ('parked', 'resuming')",
            params![id, status, chrono::Utc::now().timestamp()],
        )?;
        Ok(())
    })
}

/// "Stop everything": nothing parked will start a turn. Returns how many were open.
pub fn cancel_all(db: &Database) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE parked_calls SET status = 'cancelled', settled_at = ?1
             WHERE status IN ('parked', 'resuming', 'reserved')",
            [chrono::Utc::now().timestamp()],
        )?)
    })
}

/// Deletes rows that ended (any status but parked and resuming) before `before`, so nothing marked
/// for a chat outlives its use. Returns how many.
pub fn purge_settled(db: &Database, before: i64) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "DELETE FROM parked_calls
             WHERE status NOT IN ('parked','resuming','reserved')
               AND COALESCE(settled_at, created_at) < ?1",
            [before],
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Database {
        Database::open_memory().unwrap()
    }

    fn park_one(db: &Database, key: &str) {
        park(
            db,
            "web:t1",
            key,
            "bash",
            r#"{"command":"ls"}"#,
            false,
            i64::MAX / 2,
        )
        .unwrap();
    }

    #[test]
    fn a_parked_call_is_claimed_once_and_released() {
        let db = db();
        park_one(&db, "k1");
        let row = list_parked(&db).unwrap().remove(0);
        assert!(claim(&db, &row.id).unwrap());
        assert!(!claim(&db, &row.id).unwrap(), "claimed twice");
        assert!(list_parked(&db).unwrap().is_empty());
        release(&db, &row.id).unwrap();
        assert_eq!(list_parked(&db).unwrap().len(), 1);
    }

    #[test]
    fn parking_the_same_request_twice_keeps_one_row() {
        let db = db();
        park_one(&db, "k1");
        park_one(&db, "k1");
        assert_eq!(count_parked(&db, "web:t1").unwrap(), 1);
    }

    #[test]
    fn cancel_all_stops_parked_and_claimed_rows_and_settle_cannot_revive_them() {
        let db = db();
        park_one(&db, "k1");
        park_one(&db, "k2");
        let first = list_parked(&db).unwrap().remove(0);
        assert!(claim(&db, &first.id).unwrap());
        assert_eq!(cancel_all(&db).unwrap(), 2);
        settle(&db, &first.id, RESUMED).unwrap();
        assert_eq!(get(&db, "k1").unwrap().unwrap().status, "cancelled");
        assert!(list_parked(&db).unwrap().is_empty());
    }

    #[test]
    fn the_run_time_check_applies_once_and_old_rows_are_deleted() {
        let db = db();
        park_one(&db, "k1");
        assert!(open_for_recheck(&db, "k1").unwrap().is_some());
        mark_used(&db, "k1").unwrap();
        assert!(
            open_for_recheck(&db, "k1").unwrap().is_none(),
            "judged once"
        );
        assert_eq!(purge_settled(&db, 0).unwrap(), 0);
        let later = chrono::Utc::now().timestamp() + 10;
        assert_eq!(purge_settled(&db, later).unwrap(), 1);
        assert!(get(&db, "k1").unwrap().is_none());
        park_one(&db, "k2");
        assert_eq!(
            purge_settled(&db, later).unwrap(),
            0,
            "a parked call is never purged"
        );
    }

    #[test]
    fn a_settled_call_parks_again_only_as_a_new_request() {
        let db = db();
        request(&db, "k1");
        park_one(&db, "k1");
        let id = list_parked(&db).unwrap().remove(0).id;
        settle(&db, &id, "expired").unwrap();
        assert!(park(&db, "web:t1", "k1", "bash", "{}", true, i64::MAX / 2).is_err());
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(reserve(&db, "web:t1", "k1", "bash", "{}", true, i64::MAX / 2).unwrap());
        request(&db, "k1");
        park(&db, "web:t1", "k1", "bash", "{}", true, i64::MAX / 2 + 5).unwrap();
        let again = get(&db, "k1").unwrap().unwrap();
        assert_eq!(again.status, PARKED);
        assert!(again.tainted);
    }

    #[test]
    fn a_row_held_by_a_pass_that_died_is_given_back() {
        let db = db();
        park_one(&db, "k1");
        let id = list_parked(&db).unwrap().remove(0).id;
        assert!(claim(&db, &id).unwrap());
        let now = chrono::Utc::now().timestamp();
        assert_eq!(
            recover_stale(&db, now - STALE_CLAIM_SECS).unwrap(),
            0,
            "just taken"
        );
        assert_eq!(recover_stale(&db, now + 1).unwrap(), 1);
        assert_eq!(list_parked(&db).unwrap().len(), 1);
    }

    #[test]
    fn the_recheck_row_follows_the_request_and_its_expiry() {
        let db = db();
        let item = request(&db, "k1");
        // The fallback is already past, but the request has its own expiry and the row follows it.
        park(&db, "web:t1", "k1", "bash", "{}", false, 1).unwrap();
        let expiry = crate::value_items::latest_item_by_dedup(&db, "k1")
            .unwrap()
            .and_then(|(_, at)| at)
            .unwrap()
            .timestamp();
        let parked = get(&db, "k1").unwrap().unwrap();
        assert_eq!(parked.expires_at, expiry);
        assert_eq!(parked.item_id.as_deref(), Some(item.as_str()));
        assert!(open_for_recheck(&db, "k1").unwrap().is_some());
        let id = list_parked(&db).unwrap().remove(0).id;
        settle(&db, &id, "resumed").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        request(&db, "k1");
        assert!(
            open_for_recheck(&db, "k1").unwrap().is_none(),
            "a newer request is not judged by the older row"
        );
    }

    fn request(db: &Database, key: &str) -> String {
        let item = hq_core::types::ValueItem::new(
            "owner-approval",
            hq_core::types::ValueKind::ActionNeeded,
            "t".to_string(),
            "b".to_string(),
        )
        .with_dedup_key(key.to_string());
        crate::value_items::insert(db, &item).unwrap();
        item.id
    }

    #[test]
    fn parking_a_call_that_is_being_resumed_says_so_instead_of_pretending() {
        let db = db();
        park_one(&db, "k1");
        let id = list_parked(&db).unwrap().remove(0).id;
        assert!(claim(&db, &id).unwrap());
        assert!(
            park(&db, "web:t1", "k1", "bash", "{}", false, i64::MAX / 2).is_err(),
            "no parked row was written, so the model must not be told one was"
        );
    }

    #[test]
    fn a_cancelled_call_is_not_parked_again_by_its_own_request_but_is_by_a_new_one() {
        let db = db();
        request(&db, "k1");
        park_one(&db, "k1");
        assert_eq!(cancel_all(&db).unwrap(), 1);
        // A turn that was still waiting when Stop was pressed reaches its timeout and parks.
        assert!(park(&db, "web:t1", "k1", "bash", "{}", false, i64::MAX / 2).is_err());
        assert!(list_parked(&db).unwrap().is_empty());
        // The same call asked again afterwards is a new request and parks.
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(reserve(&db, "web:t1", "k1", "bash", "{}", false, i64::MAX / 2).unwrap());
        request(&db, "k1");
        park(&db, "web:t1", "k1", "bash", "{}", false, i64::MAX / 2).unwrap();
        assert_eq!(list_parked(&db).unwrap().len(), 1);
    }

    fn fill(db: &Database, n: i64) {
        for i in 0..n {
            park(
                db,
                "web:t1",
                &format!("fill{i}"),
                "bash",
                "{}",
                false,
                i64::MAX / 2,
            )
            .unwrap();
        }
    }

    #[test]
    fn five_callers_at_fourteen_cannot_reach_nineteen() {
        let db = db();
        fill(&db, MAX_PARKED_PER_CHAT - 1);
        let granted = std::thread::scope(|s| {
            (0..5)
                .map(|i| {
                    let db = db.clone();
                    s.spawn(move || {
                        reserve(
                            &db,
                            "web:t1",
                            &format!("p{i}"),
                            "bash",
                            "{}",
                            false,
                            i64::MAX / 2,
                        )
                        .unwrap()
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(|got| *got)
                .count()
        });
        assert_eq!(granted, 1, "one slot was left");
        assert_eq!(count_parked(&db, "web:t1").unwrap(), MAX_PARKED_PER_CHAT);
    }

    #[test]
    fn park_enforces_the_bound_too_when_nothing_was_reserved() {
        let db = db();
        fill(&db, MAX_PARKED_PER_CHAT - 1);
        let parked = std::thread::scope(|s| {
            (0..5)
                .map(|i| {
                    let db = db.clone();
                    s.spawn(move || {
                        park(
                            &db,
                            "web:t1",
                            &format!("q{i}"),
                            "bash",
                            "{}",
                            false,
                            i64::MAX / 2,
                        )
                        .is_ok()
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(|ok| *ok)
                .count()
        });
        assert_eq!(parked, 1);
        assert_eq!(count_parked(&db, "web:t1").unwrap(), MAX_PARKED_PER_CHAT);
        // Another chat has its own bound.
        assert!(reserve(&db, "web:t2", "other", "bash", "{}", false, i64::MAX / 2).unwrap());
    }

    #[test]
    fn a_reservation_becomes_the_parked_row_or_is_given_back_or_swept() {
        let db = db();
        assert!(reserve(&db, "web:t1", "k1", "bash", "{}", false, i64::MAX / 2).unwrap());
        assert!(
            list_parked(&db).unwrap().is_empty(),
            "not parked until the wait ends"
        );
        request(&db, "k1");
        park(&db, "web:t1", "k1", "bash", "{}", false, i64::MAX / 2).unwrap();
        assert_eq!(list_parked(&db).unwrap().len(), 1);
        // The owner answered inside the wait: the slot goes back.
        assert!(reserve(&db, "web:t1", "k2", "bash", "{}", false, i64::MAX / 2).unwrap());
        unreserve(&db, "k2").unwrap();
        assert!(get(&db, "k2").unwrap().is_none());
        unreserve(&db, "k1").unwrap();
        assert_eq!(
            get(&db, "k1").unwrap().unwrap().status,
            PARKED,
            "a parked row stays"
        );
        // A turn that died inside its wait after its card was made: the card still waits, so the
        // call is parked and the owner's answer resumes the chat.
        assert!(reserve(&db, "web:t1", "k4", "bash", "{}", false, i64::MAX / 2).unwrap());
        let card = request(&db, "k4");
        let later = chrono::Utc::now().timestamp() + 1;
        recover_stale(&db, later).unwrap();
        let row = get(&db, "k4").unwrap().unwrap();
        assert_eq!((row.status.as_str(), row.item_id), (PARKED, Some(card)));
        // One that died before any card was made has nothing to wait for, and is swept.
        assert!(reserve(&db, "web:t1", "k3", "bash", "{}", false, i64::MAX / 2).unwrap());
        let now = chrono::Utc::now().timestamp();
        recover_stale(&db, now - STALE_CLAIM_SECS).unwrap();
        assert!(get(&db, "k3").unwrap().is_some(), "just made");
        recover_stale(&db, now + 5).unwrap();
        assert!(get(&db, "k3").unwrap().is_none());
    }

    #[test]
    fn a_reply_ended_while_asking_leaves_its_own_call_parked_and_no_other_chats() {
        let db = db();
        for (scope, key) in [("web:t1", "k1"), ("web:t2", "k2")] {
            assert!(reserve(&db, scope, key, "bash", "{}", false, i64::MAX / 2).unwrap());
            request(&db, key);
        }
        recover_ended_turn(&db, "web:t1").unwrap();
        assert_eq!(get(&db, "k1").unwrap().unwrap().status, PARKED);
        assert_eq!(get(&db, "k2").unwrap().unwrap().status, RESERVED);
    }

    #[test]
    fn stop_cancels_a_reservation_and_a_late_park_cannot_revive_it() {
        let db = db();
        assert!(reserve(&db, "web:t1", "k1", "bash", "{}", false, i64::MAX / 2).unwrap());
        request(&db, "k1");
        assert_eq!(cancel_all(&db).unwrap(), 1);
        assert!(park(&db, "web:t1", "k1", "bash", "{}", false, i64::MAX / 2).is_err());
        assert!(list_parked(&db).unwrap().is_empty());
    }
}
