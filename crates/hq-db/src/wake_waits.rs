//! One-shot waits for an event (`sql/191_wake_waits.sql`). A feature that needs something that is
//! not there yet, such as a computer that is off, registers a wait; whoever sees the event calls
//! [`claim`], and each wait is handed to exactly one caller, so the owner hears once however many
//! sweeps, restarts or emitters see the same event.

use anyhow::{Result, bail};
use chrono::Utc;
use rusqlite::params;

use crate::Database;

/// The event raised when a host answers after being unreachable or just connected.
pub const HOST_UP: &str = "host_up";
/// A subject that matches any host.
pub const ANY: &str = "*";
const MAX_PURPOSE_CHARS: usize = 300;
const MAX_PAYLOAD_BYTES: usize = 4000;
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
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Wait> {
    Ok(Wait {
        id: r.get(0)?,
        event_kind: r.get(1)?,
        subject: r.get(2)?,
        purpose: r.get(3)?,
        payload: r.get(4)?,
        created_at: r.get(5)?,
    })
}

const COLS: &str = "id, event_kind, subject, purpose, payload, created_at";

/// Registers a wait. An identical pending wait (same kind, subject and purpose) is returned
/// instead of doubled, so asking twice reminds once.
pub fn add(
    db: &Database,
    event_kind: &str,
    subject: &str,
    purpose: &str,
    payload: &str,
) -> Result<Wait> {
    let (kind, subject, purpose) = (event_kind.trim(), subject.trim(), purpose.trim());
    if kind.is_empty() || purpose.is_empty() {
        bail!("a wait needs an event kind and a purpose");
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
    let subject = if subject.is_empty() { ANY } else { subject };
    db.with_conn(|c| {
        let dup = c.query_row(
            &format!(
                "SELECT {COLS} FROM wake_waits WHERE fired_at IS NULL \
                 AND event_kind = ?1 AND subject = ?2 AND purpose = ?3"
            ),
            params![kind, subject, purpose],
            row,
        );
        if let Ok(existing) = dup {
            return Ok(existing);
        }
        let pending: usize = c.query_row(
            "SELECT COUNT(*) FROM wake_waits WHERE fired_at IS NULL",
            [],
            |r| r.get(0),
        )?;
        if pending >= MAX_PENDING {
            bail!("{MAX_PENDING} waits are already pending; cancel some first");
        }
        let wait = Wait {
            id: format!("wk-{}", uuid::Uuid::new_v4().simple()),
            event_kind: kind.into(),
            subject: subject.into(),
            purpose: purpose.into(),
            payload: payload.into(),
            created_at: Utc::now().timestamp(),
        };
        c.execute(
            "INSERT INTO wake_waits (id, event_kind, subject, purpose, payload, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                wait.id,
                wait.event_kind,
                wait.subject,
                wait.purpose,
                wait.payload,
                wait.created_at
            ],
        )?;
        Ok(wait)
    })
}

/// Hands every pending wait that matches the event to this caller, once. The claim is one
/// statement, so two callers racing on the same event never both get a wait.
pub fn claim(db: &Database, event_kind: &str, subject: &str) -> Result<Vec<Wait>> {
    db.with_conn(|c| {
        let now = Utc::now().timestamp();
        let mut stmt = c.prepare(&format!(
            "UPDATE wake_waits SET fired_at = ?3 WHERE fired_at IS NULL AND event_kind = ?1 \
             AND (subject = ?2 OR subject = '{ANY}') RETURNING {COLS}"
        ))?;
        let waits = stmt
            .query_map(params![event_kind, subject, now], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(waits)
    })
}

/// Raises one reminder per wait the event claimed, and returns how many fired. Called by every
/// emitter of `host_up`; the claim makes it safe for several to see the same event.
pub fn fire_host_up(db: &Database, host: &str) -> Result<usize> {
    let waits = claim(db, HOST_UP, host)?;
    for wait in &waits {
        let item = hq_core::types::ValueItem::new(
            "wake-waits",
            hq_core::types::ValueKind::ActionNeeded,
            format!("'{host}' is back: {}", wait.purpose),
            format!(
                "The computer '{host}' is connected again, so this can start now: {}.\nTell HQ in the chat to go ahead. Details kept with the request: {}",
                wait.purpose, wait.payload
            ),
        )
        .with_link("/chat".to_string())
        .with_dedup_key(format!("wake-{}", wait.id));
        crate::value_items::emit(db, &item)?;
        set_item(db, &wait.id, &item.id)?;
    }
    Ok(waits.len())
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
        add(&db, HOST_UP, "laptop", "make the video", "{}").unwrap();
        assert!(claim(&db, HOST_UP, "other").unwrap().is_empty());
        assert_eq!(claim(&db, HOST_UP, "laptop").unwrap().len(), 1);
        assert!(
            claim(&db, HOST_UP, "laptop").unwrap().is_empty(),
            "never twice"
        );
    }

    #[test]
    fn a_wait_for_any_host_fires_for_the_first_one_up() {
        let db = db();
        add(&db, HOST_UP, "", "any computer will do", "{}").unwrap();
        assert_eq!(claim(&db, HOST_UP, "desktop").unwrap().len(), 1);
        assert!(claim(&db, HOST_UP, "laptop").unwrap().is_empty());
    }

    #[test]
    fn asking_twice_waits_once() {
        let db = db();
        let a = add(&db, HOST_UP, "laptop", "same", "{}").unwrap();
        let b = add(&db, HOST_UP, "laptop", "same", r#"{"x":1}"#).unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(pending(&db).unwrap().len(), 1);
    }

    #[test]
    fn firing_raises_one_reminder_and_a_second_event_adds_none() {
        let db = db();
        add(&db, HOST_UP, "laptop", "make the video", r#"{"task":"t1"}"#).unwrap();
        assert!(any_pending(&db));
        assert_eq!(fire_host_up(&db, "laptop").unwrap(), 1);
        assert_eq!(fire_host_up(&db, "laptop").unwrap(), 0);
        assert!(!any_pending(&db));
        let items =
            crate::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].title.contains("make the video"));
    }

    #[test]
    fn a_cancelled_wait_never_fires_and_bad_input_is_refused() {
        let db = db();
        let w = add(&db, HOST_UP, "laptop", "x", "{}").unwrap();
        assert!(cancel(&db, &w.id).unwrap());
        assert!(claim(&db, HOST_UP, "laptop").unwrap().is_empty());
        assert!(add(&db, HOST_UP, "laptop", "", "{}").is_err());
        assert!(add(&db, HOST_UP, "laptop", "x", "not json").is_err());
    }
}
