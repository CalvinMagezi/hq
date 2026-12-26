//! One-shot waits for an event (`sql/191_wake_waits.sql`). A feature that needs something that is
//! not there yet, such as a computer that is off, registers a wait; whoever sees the event calls
//! [`claim`], and each wait is handed to exactly one caller, so the owner hears once however many
//! sweeps, restarts or emitters see the same event.

use anyhow::{Result, bail};
use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use crate::Database;

/// The event raised when a host answers after being unreachable or just connected.
pub const HOST_UP: &str = "host_up";
const MAX_PURPOSE_CHARS: usize = 300;
const MAX_PAYLOAD_BYTES: usize = 500;
/// New waits one hour may add, so a looping caller cannot fill the inbox with reminders.
pub const MAX_ADDED_PER_HOUR: usize = 10;
/// A fired wait is kept this long, then dropped.
const KEEP_FIRED_SECS: i64 = 30 * 24 * 3600;
/// Work parked longer ago than this is only reminded about: too much may have changed for HQ to
/// start it unasked.
const RESUME_PARKED_WITHIN_SECS: i64 = 3 * 24 * 3600;
/// A resume that has not started this long after its event is left to the reminder.
const RESUME_OFFER_SECS: i64 = 6 * 3600;
/// Parked pieces HQ picks up in one day. A computer that keeps dropping off cannot spend more.
const MAX_RESUMED_PER_DAY: i64 = 6;
/// A claimed resume with no outcome after this long is handed out again.
const STALE_RESUME_SECS: i64 = 300;
/// A claim with no reminder after this long is treated as lost and handed out again.
const STALE_CLAIM_SECS: i64 = 120;
/// Waits kept pending at once, so a loop of registrations cannot fill the table.
pub const MAX_PENDING: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub id: String,
    pub event_kind: String,
    pub subject: String,
    pub purpose: String,
    pub payload: String,
    pub created_at: i64,
    /// HQ carries this on in the owner's chat itself once the event comes; otherwise the owner
    /// is only reminded.
    pub resume: bool,
    /// The chat that parked it.
    pub owner_thread: Option<String>,
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Wait> {
    Ok(Wait {
        id: r.get(0)?,
        event_kind: r.get(1)?,
        subject: r.get(2)?,
        purpose: r.get(3)?,
        payload: r.get(4)?,
        created_at: r.get(5)?,
        resume: r.get(6)?,
        owner_thread: r.get(7)?,
    })
}

const COLS: &str = "id, event_kind, subject, purpose, payload, created_at, resume, owner_thread";

/// [`add_from`] with no chat of its own: it is carried on in the main chat.
pub fn add(
    db: &Database,
    event_kind: &str,
    subject: &str,
    purpose: &str,
    payload: &str,
    resume: bool,
) -> Result<Wait> {
    add_from(db, event_kind, subject, purpose, payload, resume, None)
}

/// Registers a wait. An identical pending wait (same kind, subject and purpose) is returned
/// instead of doubled, so asking twice reminds once. The check and the insert are one immediate
/// transaction, so two callers cannot both add it.
pub fn add_from(
    db: &Database,
    event_kind: &str,
    subject: &str,
    purpose: &str,
    payload: &str,
    resume: bool,
    owner_thread: Option<&str>,
) -> Result<Wait> {
    let (kind, subject, purpose) = (event_kind.trim(), subject.trim(), purpose.trim());
    if kind.is_empty() || subject.is_empty() || purpose.is_empty() {
        bail!("a wait needs an event kind, a subject and a purpose");
    }
    if purpose.chars().count() > MAX_PURPOSE_CHARS {
        bail!("purpose is longer than {MAX_PURPOSE_CHARS} characters");
    }
    if payload.len() > MAX_PAYLOAD_BYTES {
        bail!("payload is larger than {MAX_PAYLOAD_BYTES} bytes");
    }
    if serde_json::from_str::<serde_json::Value>(payload).is_err() {
        bail!("payload must be JSON");
    }
    db.with_conn(|c| {
        let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
        let now = Utc::now().timestamp();
        tx.execute(
            "DELETE FROM wake_waits WHERE fired_at IS NOT NULL AND fired_at < ?1",
            params![now - KEEP_FIRED_SECS],
        )?;
        let dup = tx
            .query_row(
                &format!(
                    "SELECT {COLS} FROM wake_waits WHERE fired_at IS NULL \
                     AND event_kind = ?1 AND subject = ?2 COLLATE NOCASE AND purpose = ?3"
                ),
                params![kind, subject, purpose],
                row,
            )
            .optional()?;
        if let Some(mut existing) = dup {
            // Asked again, the newer word on who carries it on stands.
            tx.execute(
                "UPDATE wake_waits SET resume = ?2, owner_thread = ?3 WHERE id = ?1",
                params![existing.id, resume, owner_thread],
            )?;
            tx.commit()?;
            existing.resume = resume;
            existing.owner_thread = owner_thread.map(str::to_string);
            return Ok(existing);
        }
        let (pending, recent): (usize, usize) = tx.query_row(
            "SELECT COALESCE(SUM(fired_at IS NULL), 0), COALESCE(SUM(created_at >= ?1), 0) FROM wake_waits",
            params![now - 3600],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if pending >= MAX_PENDING {
            bail!("{MAX_PENDING} waits are already pending; cancel some first");
        }
        if recent >= MAX_ADDED_PER_HOUR {
            bail!("{MAX_ADDED_PER_HOUR} waits were added in the last hour; wait before adding more");
        }
        let wait = Wait {
            id: format!("wk-{}", uuid::Uuid::new_v4().simple()),
            event_kind: kind.into(),
            subject: subject.into(),
            purpose: purpose.into(),
            payload: payload.into(),
            created_at: now,
            resume,
            owner_thread: owner_thread.map(str::to_string),
        };
        tx.execute(
            "INSERT INTO wake_waits \
             (id, event_kind, subject, purpose, payload, created_at, resume, owner_thread) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![wait.id, wait.event_kind, wait.subject, wait.purpose, wait.payload, wait.created_at, wait.resume, wait.owner_thread],
        )?;
        tx.commit()?;
        Ok(wait)
    })
}

/// Hands every pending wait that matches the event to this caller, once. The claim is one
/// statement, so two callers racing on the same event never both get a wait. A claim that was
/// never turned into a reminder (the process died in between) is handed out again after
/// `STALE_CLAIM_SECS`.
pub fn claim(db: &Database, event_kind: &str, subject: &str) -> Result<Vec<Wait>> {
    db.with_conn(|c| {
        let now = Utc::now().timestamp();
        let mut stmt = c.prepare(&format!(
            "UPDATE wake_waits SET fired_at = ?3 WHERE event_kind = ?1 AND subject = ?2 COLLATE NOCASE \
             AND (fired_at IS NULL OR (item_id IS NULL AND fired_at < ?3 - {STALE_CLAIM_SECS})) \
             RETURNING {COLS}"
        ))?;
        let waits = stmt
            .query_map(params![event_kind, subject, now], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(waits)
    })
}

/// Gives a claimed wait back, so a reminder that could not be raised is tried again at the next
/// event instead of being lost.
fn release(db: &Database, id: &str) {
    let _ = db.with_conn(|c| {
        c.execute(
            "UPDATE wake_waits SET fired_at = NULL WHERE id = ?1 AND item_id IS NULL",
            params![id],
        )?;
        Ok(())
    });
}

/// Raises one reminder per wait the event claimed, and returns how many fired. Called by every
/// emitter of `host_up`; the claim makes it safe for several to see the same event. A reminder
/// that cannot be raised puts its wait, and the ones after it, back.
pub fn fire_host_up(db: &Database, host: &str) -> Result<usize> {
    let waits = claim(db, HOST_UP, host)?;
    for (done, wait) in waits.iter().enumerate() {
        if let Err(e) = remind(db, host, wait) {
            for left in &waits[done..] {
                release(db, &left.id);
            }
            return Err(e);
        }
    }
    Ok(waits.len())
}

/// Whether HQ itself will pick `wait` up, at `now`.
fn resumes(wait: &Wait, now: i64) -> bool {
    wait.resume && now - wait.created_at <= RESUME_PARKED_WITHIN_SECS
}

fn remind(db: &Database, host: &str, wait: &Wait) -> Result<()> {
    let (kind, body) = if resumes(wait, Utc::now().timestamp()) {
        (
            hq_core::types::ValueKind::Fyi,
            format!(
                "The computer '{host}' is connected again. HQ is picking this up in the chat: \"{}\". If nothing happens there, tell HQ to go ahead.",
                wait.purpose
            ),
        )
    } else {
        (
            hq_core::types::ValueKind::ActionNeeded,
            format!(
                "The computer '{host}' is connected again. Waiting to start, as the owner asked: \"{}\".\nTell HQ in the chat to go ahead. Kept for the restart: {}",
                wait.purpose, wait.payload
            ),
        )
    };
    let item =
        hq_core::types::ValueItem::new("wake-waits", kind, format!("'{host}' is back"), body)
            .with_link("/chat".to_string())
            .with_dedup_key(format!("wake-{}", wait.id));
    crate::value_items::emit(db, &item)?;
    set_item(db, &wait.id, &item.id)
}

/// Which fired waits are still to be carried on, as a condition on a row: `?1` is now, and
/// [`resume_params`] gives the rest.
const RESUME_DUE: &str = "resume = 1 AND resumed_at IS NULL AND item_id IS NOT NULL \
     AND fired_at >= ?1 - ?2 AND created_at >= ?1 - ?3 \
     AND (resume_claimed_at IS NULL OR resume_claimed_at < ?1 - ?4)";

fn resume_params(now: i64) -> [i64; 4] {
    [
        now,
        RESUME_OFFER_SECS,
        RESUME_PARKED_WITHIN_SECS,
        STALE_RESUME_SECS,
    ]
}

/// Whether a fired wait is due to be carried on, a cheap check for the web driver's pass.
pub fn any_resume_due(db: &Database, now: i64) -> bool {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM wake_waits WHERE {RESUME_DUE})"),
            rusqlite::params_from_iter(resume_params(now)),
            |r| r.get::<_, bool>(0),
        )?)
    })
    .unwrap_or(false)
}

/// Takes the fired waits HQ is to carry on, each exactly once, oldest first and no more than the
/// day's limit allows. The caller then calls [`finish_resumes`] or [`release_resumes`].
pub fn claim_resumes(db: &Database, now: i64) -> Result<Vec<Wait>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "UPDATE wake_waits SET resume_claimed_at = ?1 WHERE id IN ( \
               SELECT id FROM wake_waits WHERE {RESUME_DUE} ORDER BY created_at, id \
               LIMIT MAX(0, {MAX_RESUMED_PER_DAY} - \
                 (SELECT COUNT(*) FROM wake_waits WHERE resumed_at > ?1 - 86400))) \
             RETURNING {COLS}"
        ))?;
        let mut waits = stmt
            .query_map(rusqlite::params_from_iter(resume_params(now)), row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        waits.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        Ok(waits)
    })
}

/// The turn that carries these on has started (or never can): they are done.
pub fn finish_resumes(db: &Database, waits: &[Wait], now: i64) -> Result<()> {
    db.with_conn(|c| {
        for wait in waits {
            c.execute(
                "UPDATE wake_waits SET resumed_at = ?2 WHERE id = ?1",
                params![wait.id, now],
            )?;
        }
        Ok(())
    })
}

/// The chat was busy: hands these back for the next pass.
pub fn release_resumes(db: &Database, waits: &[Wait]) -> Result<()> {
    db.with_conn(|c| {
        for wait in waits {
            c.execute(
                "UPDATE wake_waits SET resume_claimed_at = NULL WHERE id = ?1",
                params![wait.id],
            )?;
        }
        Ok(())
    })
}

/// Stop everything: nothing parked starts by itself any more. The reminders stay. Returns how
/// many would have.
pub fn stop_resumes(db: &Database) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE wake_waits SET resume = 0 WHERE resume = 1 AND resumed_at IS NULL",
            [],
        )?)
    })
}

/// Whether any wait is pending, a cheap check for hot paths such as a connection handshake.
pub fn any_pending(db: &Database) -> bool {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM wake_waits WHERE fired_at IS NULL)",
            [],
            |r| r.get::<_, bool>(0),
        )?)
    })
    .unwrap_or(false)
}

/// Records the inbox item a claimed wait raised.
pub fn set_item(db: &Database, id: &str, item_id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE wake_waits SET item_id = ?2 WHERE id = ?1",
            params![id, item_id],
        )?;
        Ok(())
    })
}

/// Pending waits, oldest first.
pub fn pending(db: &Database) -> Result<Vec<Wait>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLS} FROM wake_waits WHERE fired_at IS NULL ORDER BY created_at, id"
        ))?;
        Ok(stmt
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Cancels a pending wait. False when it was already fired or never existed.
pub fn cancel(db: &Database, id: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "DELETE FROM wake_waits WHERE id = ?1 AND fired_at IS NULL",
            params![id],
        )? > 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Database {
        Database::open_memory().unwrap()
    }

    #[test]
    fn a_wait_fires_once_for_its_host_and_not_for_another() {
        let db = db();
        add(&db, HOST_UP, "laptop", "make the video", "{}", false).unwrap();
        assert!(claim(&db, HOST_UP, "other").unwrap().is_empty());
        assert_eq!(claim(&db, HOST_UP, "laptop").unwrap().len(), 1);
        assert!(
            claim(&db, HOST_UP, "laptop").unwrap().is_empty(),
            "never twice"
        );
    }

    #[test]
    fn the_host_name_matches_whatever_its_case() {
        let db = db();
        add(&db, HOST_UP, "Laptop", "x", "{}", false).unwrap();
        assert_eq!(claim(&db, HOST_UP, "laptop").unwrap().len(), 1);
    }

    #[test]
    fn a_reminder_that_cannot_be_raised_puts_the_wait_back() {
        let db = db();
        let w = add(&db, HOST_UP, "laptop", "x", "{}", false).unwrap();
        db.with_conn(|c| Ok(c.execute("DROP TABLE value_items", [])?))
            .unwrap();
        assert!(fire_host_up(&db, "laptop").is_err());
        assert_eq!(pending(&db).unwrap().len(), 1, "still waiting: {}", w.id);
    }

    #[test]
    fn a_claim_that_never_became_a_reminder_is_handed_out_again_later() {
        let db = db();
        let w = add(&db, HOST_UP, "laptop", "x", "{}", false).unwrap();
        assert_eq!(claim(&db, HOST_UP, "laptop").unwrap().len(), 1);
        assert!(claim(&db, HOST_UP, "laptop").unwrap().is_empty());
        db.with_conn(|c| {
            Ok(c.execute(
                "UPDATE wake_waits SET fired_at = fired_at - 1000 WHERE id = ?1",
                params![w.id],
            )?)
        })
        .unwrap();
        assert_eq!(claim(&db, HOST_UP, "laptop").unwrap().len(), 1);
    }

    #[test]
    fn a_loop_of_adds_stops_at_the_hourly_cap() {
        let db = db();
        for i in 0..MAX_ADDED_PER_HOUR {
            add(&db, HOST_UP, "laptop", &format!("job {i}"), "{}", false).unwrap();
        }
        assert!(add(&db, HOST_UP, "laptop", "one more", "{}", false).is_err());
    }

    #[test]
    fn asking_twice_waits_once() {
        let db = db();
        let a = add(&db, HOST_UP, "laptop", "same", "{}", false).unwrap();
        let b = add(&db, HOST_UP, "laptop", "same", r#"{"x":1}"#, false).unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(pending(&db).unwrap().len(), 1);
    }

    #[test]
    fn firing_raises_one_reminder_and_a_second_event_adds_none() {
        let db = db();
        add(
            &db,
            HOST_UP,
            "laptop",
            "make the video",
            r#"{"task":"t1"}"#,
            false,
        )
        .unwrap();
        assert!(any_pending(&db));
        assert_eq!(fire_host_up(&db, "laptop").unwrap(), 1);
        assert_eq!(fire_host_up(&db, "laptop").unwrap(), 0);
        assert!(!any_pending(&db));
        let items =
            crate::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].body.contains("make the video"));
    }

    #[test]
    fn a_cancelled_wait_never_fires_and_bad_input_is_refused() {
        let db = db();
        let w = add(&db, HOST_UP, "laptop", "x", "{}", false).unwrap();
        assert!(cancel(&db, &w.id).unwrap());
        assert!(claim(&db, HOST_UP, "laptop").unwrap().is_empty());
        assert!(add(&db, HOST_UP, "laptop", "", "{}", false).is_err());
        assert!(add(&db, HOST_UP, "", "x", "{}", false).is_err());
        assert!(add(&db, HOST_UP, "laptop", "x", "not json", false).is_err());
    }

    #[test]
    fn a_wait_from_the_owners_chat_is_carried_on_once_and_a_busy_chat_gets_it_back() {
        let db = db();
        add(&db, HOST_UP, "laptop", "run the tests", "{}", true).unwrap();
        add(&db, HOST_UP, "laptop", "only remind me", "{}", false).unwrap();
        let now = Utc::now().timestamp();
        assert!(!any_resume_due(&db, now), "not before the computer is back");
        assert_eq!(fire_host_up(&db, "laptop").unwrap(), 2);
        assert!(any_resume_due(&db, now));

        let taken = claim_resumes(&db, now).unwrap();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].purpose, "run the tests");
        assert!(claim_resumes(&db, now).unwrap().is_empty(), "claimed once");
        release_resumes(&db, &taken).unwrap();
        let again = claim_resumes(&db, now).unwrap();
        finish_resumes(&db, &again, now).unwrap();
        assert!(!any_resume_due(&db, now + 3600));
    }

    #[test]
    fn old_parked_work_a_full_day_and_stop_everything_leave_it_to_the_reminder() {
        let db = db();
        let now = Utc::now().timestamp();
        for n in 0..8 {
            add(&db, HOST_UP, "laptop", &format!("job {n}"), "{}", true).unwrap();
        }
        fire_host_up(&db, "laptop").unwrap();
        // Parked days before it fired: too old to start unasked.
        assert!(!any_resume_due(&db, now + RESUME_PARKED_WITHIN_SECS + 60));
        // Fired hours ago and never started: the computer is likely gone again.
        assert!(!any_resume_due(&db, now + RESUME_OFFER_SECS + 60));

        let first = claim_resumes(&db, now).unwrap();
        assert_eq!(first.len(), MAX_RESUMED_PER_DAY as usize);
        finish_resumes(&db, &first, now).unwrap();
        assert!(
            claim_resumes(&db, now).unwrap().is_empty(),
            "the day is full"
        );

        assert_eq!(stop_resumes(&db).unwrap(), 2);
        assert!(!any_resume_due(&db, now));
    }
}
