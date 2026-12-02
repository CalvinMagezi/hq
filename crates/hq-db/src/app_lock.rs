//! The app lock: one short PIN that keeps a lost phone from opening HQ and keeps Private chats out
//! of search until it is typed (`docs/plans/one-assistant.md`, Phase 1). Only an Argon2id hash of
//! the PIN is stored. Wrong guesses are counted in the database, so a restart does not reset the
//! wait: after [`FREE_TRIES`] wrong PINs each further one waits twice as long as the last, up to
//! an hour.
//!
//! A 4 to 8 digit PIN is short, so the hash alone would not stop someone who copied the database
//! file; the wait is what protects it in the app, and the phone's own storage protects the file.

use anyhow::{Context, Result, bail};
use argon2::{Algorithm, Argon2, Params, Version};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};

pub const MIN_PIN_DIGITS: usize = 4;
pub const MAX_PIN_DIGITS: usize = 8;
/// Wrong PINs allowed before the first wait.
pub const FREE_TRIES: i64 = 5;
const FIRST_WAIT_SECS: i64 = 30;
const MAX_WAIT_SECS: i64 = 60 * 60;

/// Kept small so a low-end phone checks a PIN in well under a second: 8 MiB, two passes.
const HASH_KIB: u32 = 8 * 1024;
const HASH_PASSES: u32 = 2;
const HASH_LEN: usize = 32;

/// Digits only, between [`MIN_PIN_DIGITS`] and [`MAX_PIN_DIGITS`] of them.
pub fn valid_pin(pin: &str) -> bool {
    (MIN_PIN_DIGITS..=MAX_PIN_DIGITS).contains(&pin.len())
        && pin.bytes().all(|b| b.is_ascii_digit())
}

/// What the lock looks like right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub set: bool,
    /// Seconds until another PIN is checked; 0 when one can be tried now.
    pub wait_secs: i64,
}

/// The answer to a PIN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Right,
    /// Wrong. `wait_secs` is how long before the next try is checked (0 while tries are free).
    Wrong {
        wait_secs: i64,
        tries_left: i64,
    },
    /// Not checked: still waiting after earlier wrong PINs.
    Waiting {
        wait_secs: i64,
    },
    /// No PIN is set.
    NotSet,
}

struct Row {
    hash: Vec<u8>,
    salt: Vec<u8>,
    failures: i64,
    blocked_until: Option<String>,
}

fn row(conn: &Connection) -> Result<Option<Row>> {
    conn.query_row(
        "SELECT pin_hash, salt, failures, blocked_until FROM app_lock WHERE id = 1",
        [],
        |r| {
            Ok(Row {
                hash: r.get(0)?,
                salt: r.get(1)?,
                failures: r.get(2)?,
                blocked_until: r.get(3)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

fn hash(pin: &str, salt: &[u8]) -> Result<Vec<u8>> {
    let params = Params::new(HASH_KIB, HASH_PASSES, 1, Some(HASH_LEN))
        .map_err(|e| anyhow::anyhow!("argon2 params: {e}"))?;
    let mut out = vec![0u8; HASH_LEN];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pin.as_bytes(), salt, &mut out)
        .map_err(|e| anyhow::anyhow!("hashing the PIN: {e}"))?;
    Ok(out)
}

/// Equal without returning early on the first differing byte.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn wait_left(blocked_until: Option<&str>, now: DateTime<Utc>) -> i64 {
    blocked_until
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| (t.with_timezone(&Utc) - now).num_seconds().max(0))
        .unwrap_or(0)
}

/// Whether a PIN is set.
pub fn is_set(conn: &Connection) -> Result<bool> {
    Ok(row(conn)?.is_some())
}

pub fn status(conn: &Connection, now: DateTime<Utc>) -> Result<Status> {
    Ok(match row(conn)? {
        None => Status {
            set: false,
            wait_secs: 0,
        },
        Some(r) => Status {
            set: true,
            wait_secs: wait_left(r.blocked_until.as_deref(), now),
        },
    })
}

/// Sets or replaces the PIN and clears any count of wrong guesses. The caller checks the old PIN
/// first when one is set.
pub fn set_pin(conn: &Connection, pin: &str, now: DateTime<Utc>) -> Result<()> {
    if !valid_pin(pin) {
        bail!("a PIN is {MIN_PIN_DIGITS} to {MAX_PIN_DIGITS} digits");
    }
    let salt = uuid::Uuid::new_v4().into_bytes().to_vec();
    let hashed = hash(pin, &salt)?;
    conn.execute(
        "INSERT INTO app_lock (id, pin_hash, salt, failures, blocked_until, updated_at)
              VALUES (1, ?1, ?2, 0, NULL, ?3)
         ON CONFLICT(id) DO UPDATE SET pin_hash = excluded.pin_hash, salt = excluded.salt,
                failures = 0, blocked_until = NULL, updated_at = excluded.updated_at",
        params![hashed, salt, now.to_rfc3339()],
    )
    .context("saving the PIN")?;
    Ok(())
}

/// Keeps the public key a phone holds behind its screen lock (an X.509 `SubjectPublicKeyInfo`),
/// replacing any earlier one. Nothing happens when no PIN is set.
pub fn set_reset_key(conn: &Connection, key: &[u8]) -> Result<()> {
    conn.execute(
        "UPDATE app_lock SET reset_key = ?1 WHERE id = 1",
        params![key],
    )?;
    Ok(())
}

/// The phone's reset key, when one was given with the PIN.
pub fn reset_key(conn: &Connection) -> Result<Option<Vec<u8>>> {
    Ok(conn
        .query_row("SELECT reset_key FROM app_lock WHERE id = 1", [], |r| {
            r.get::<_, Option<Vec<u8>>>(0)
        })
        .optional()?
        .flatten())
}

/// Removes the PIN. True when there was one.
pub fn clear(conn: &Connection) -> Result<bool> {
    Ok(conn.execute("DELETE FROM app_lock WHERE id = 1", [])? > 0)
}

/// Checks a PIN, counting a wrong one. While a wait runs nothing is checked or counted, so
/// guessing faster gains nothing.
pub fn check(conn: &Connection, pin: &str, now: DateTime<Utc>) -> Result<Check> {
    let Some(r) = row(conn)? else {
        return Ok(Check::NotSet);
    };
    let waiting = wait_left(r.blocked_until.as_deref(), now);
    if waiting > 0 {
        return Ok(Check::Waiting { wait_secs: waiting });
    }
    // A malformed PIN is a wrong one, never an error: it must count like any other guess.
    let right = valid_pin(pin) && same(&hash(pin, &r.salt)?, &r.hash);
    if right {
        conn.execute(
            "UPDATE app_lock SET failures = 0, blocked_until = NULL WHERE id = 1",
            [],
        )?;
        return Ok(Check::Right);
    }
    let failures = r.failures + 1;
    let wait_secs = if failures >= FREE_TRIES {
        let doublings = (failures - FREE_TRIES).min(20) as u32;
        (FIRST_WAIT_SECS.saturating_mul(1 << doublings)).min(MAX_WAIT_SECS)
    } else {
        0
    };
    let blocked_until = (wait_secs > 0).then(|| (now + Duration::seconds(wait_secs)).to_rfc3339());
    conn.execute(
        "UPDATE app_lock SET failures = ?1, blocked_until = ?2 WHERE id = 1",
        params![failures, blocked_until],
    )?;
    Ok(Check::Wrong {
        wait_secs,
        tries_left: (FREE_TRIES - failures).max(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        conn
    }

    #[test]
    fn a_pin_is_four_to_eight_digits() {
        assert!(valid_pin("1234"));
        assert!(valid_pin("12345678"));
        assert!(!valid_pin("123"));
        assert!(!valid_pin("123456789"));
        assert!(!valid_pin("12a4"));
        assert!(
            !valid_pin("١٢٣٤"),
            "only ASCII digits, which every number pad types"
        );
    }

    #[test]
    fn the_right_pin_opens_and_a_wrong_one_does_not() {
        let conn = db();
        let now = Utc::now();
        assert_eq!(check(&conn, "1234", now).unwrap(), Check::NotSet);
        assert!(!status(&conn, now).unwrap().set);
        set_pin(&conn, "2580", now).unwrap();
        assert!(status(&conn, now).unwrap().set);
        assert_eq!(check(&conn, "2580", now).unwrap(), Check::Right);
        assert!(matches!(
            check(&conn, "0000", now).unwrap(),
            Check::Wrong { tries_left: 4, .. }
        ));
        let stored: Vec<u8> = conn
            .query_row("SELECT pin_hash FROM app_lock", [], |r| r.get(0))
            .unwrap();
        assert_ne!(stored, b"2580".to_vec(), "only a hash is kept");
    }

    #[test]
    fn wrong_guesses_wait_longer_each_time_and_a_wait_checks_nothing() {
        let conn = db();
        let now = Utc::now();
        set_pin(&conn, "2580", now).unwrap();
        for _ in 0..FREE_TRIES - 1 {
            assert!(matches!(
                check(&conn, "1111", now).unwrap(),
                Check::Wrong { wait_secs: 0, .. }
            ));
        }
        assert_eq!(
            check(&conn, "1111", now).unwrap(),
            Check::Wrong {
                wait_secs: 30,
                tries_left: 0
            }
        );
        // Even the right PIN is not checked while the wait runs.
        assert!(matches!(
            check(&conn, "2580", now).unwrap(),
            Check::Waiting { .. }
        ));
        assert_eq!(status(&conn, now).unwrap().wait_secs, 30);
        let later = now + Duration::seconds(31);
        assert_eq!(
            check(&conn, "1111", later).unwrap(),
            Check::Wrong {
                wait_secs: 60,
                tries_left: 0
            }
        );
        let much_later = later + Duration::seconds(61);
        assert_eq!(check(&conn, "2580", much_later).unwrap(), Check::Right);
        // The right PIN starts the count again.
        assert!(matches!(
            check(&conn, "1111", much_later).unwrap(),
            Check::Wrong { wait_secs: 0, .. }
        ));
    }

    #[test]
    fn the_wait_never_passes_an_hour() {
        let conn = db();
        let mut now = Utc::now();
        set_pin(&conn, "2580", now).unwrap();
        let mut last = 0;
        for _ in 0..40 {
            if let Check::Wrong { wait_secs, .. } = check(&conn, "1111", now).unwrap() {
                last = wait_secs;
            }
            now += Duration::seconds(MAX_WAIT_SECS + 1);
        }
        assert_eq!(last, MAX_WAIT_SECS);
    }

    #[test]
    fn a_new_pin_replaces_the_old_and_clear_removes_it() {
        let conn = db();
        let now = Utc::now();
        set_pin(&conn, "2580", now).unwrap();
        set_pin(&conn, "13579", now).unwrap();
        assert!(matches!(
            check(&conn, "2580", now).unwrap(),
            Check::Wrong { .. }
        ));
        assert_eq!(check(&conn, "13579", now).unwrap(), Check::Right);
        assert!(set_pin(&conn, "12", now).is_err());
        set_reset_key(&conn, b"key").unwrap();
        set_pin(&conn, "24680", now).unwrap();
        assert_eq!(
            reset_key(&conn).unwrap().as_deref(),
            Some(&b"key"[..]),
            "a new PIN keeps the phone's reset key"
        );
        assert!(clear(&conn).unwrap());
        assert!(!is_set(&conn).unwrap());
        assert_eq!(reset_key(&conn).unwrap(), None);
        assert!(!clear(&conn).unwrap());
    }
}
