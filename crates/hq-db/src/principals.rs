//! Outside agents that call HQ with a key of their own.
//!
//! A principal is one agent account on one surface (`pr_codex_laptop`, `pr_claude_cloud`). Each has
//! its own key, so HQ can say which agent made a call, give each one a tool profile, pause it, and
//! cut it off without touching the others. The key is shown once; only its hash is stored. The
//! owner's own keys, launched-session tokens and claude.ai connector grants are separate and
//! unchanged (`docs/security/AGENT_PRINCIPALS.md`).

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};

/// Recognisable prefix, so a leaked key is easy to spot and scan for.
pub const KEY_PREFIX: &str = "hqp_";
/// Every id starts with this.
pub const ID_PREFIX: &str = "pr_";
/// The profiles a principal may hold. `read` is the Spark list, `notes` adds note writes and tasks,
/// `agent` is `notes` without the session-log tools and with task history, note provenance and
/// task links (the profile for an outside agent).
pub const PROFILES: &[&str] = &["read", "notes", "agent"];
/// Where the agent comes from, for routing and quota later.
pub const VENDORS: &[&str] = &["openai", "google", "anthropic", "local", "other"];
/// How it reaches HQ, which will pick a default budget.
pub const SURFACES: &[&str] = &[
    "cli-local",
    "cli-remote",
    "chat-cloud",
    "routine-cloud",
    "other",
];
const MAX_NAME_CHARS: usize = 32;
/// `last_used_at` moves forward at most this often, so a busy agent does not write on every call.
const TOUCH_EVERY_SECS: i64 = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub id: String,
    pub label: String,
    pub vendor: String,
    pub surface: String,
    pub profile: String,
    pub key_hint: String,
    pub state: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub revoked_at: Option<String>,
    /// Waiting for the owner after a restore (`crate::copy_hold`). Its state reads as paused.
    pub held: bool,
}

/// A principal and the key it was made with. The key exists only in this value.
#[derive(Debug)]
pub struct Created {
    pub principal: Principal,
    pub key: String,
}

/// What a presented key means.
#[derive(Debug, PartialEq, Eq)]
pub enum Standing {
    Active(Principal),
    Paused(Principal),
    Revoked(Principal),
    /// Not a principal key at all.
    Unknown,
}

fn hash(key: &str) -> String {
    Sha256::digest(key.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn new_key() -> String {
    format!(
        "{KEY_PREFIX}{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// A held agent reads as paused, so everything that stops a paused key stops it.
const COLS: &str = "id, label, vendor, surface, profile, key_hint, \
     CASE WHEN hold IS NOT NULL AND state = 'active' THEN 'paused' ELSE state END AS state, \
     created_at, last_used_at, revoked_at, hold IS NOT NULL";

fn row(r: &Row<'_>) -> rusqlite::Result<Principal> {
    Ok(Principal {
        id: r.get(0)?,
        label: r.get(1)?,
        vendor: r.get(2)?,
        surface: r.get(3)?,
        profile: r.get(4)?,
        key_hint: r.get(5)?,
        state: r.get(6)?,
        created_at: r.get(7)?,
        last_used_at: r.get(8)?,
        revoked_at: r.get(9)?,
        held: r.get(10)?,
    })
}

/// `codex-laptop` becomes `pr_codex-laptop`. Lowercase letters, digits, `-` and `_` only, so the id
/// is safe in a path, a log line and an actor name.
pub fn id_for(name: &str) -> Result<String> {
    let name = name.trim().to_ascii_lowercase();
    let ok = !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !ok {
        bail!(
            "a name is 1 to {MAX_NAME_CHARS} characters: lowercase letters, digits, - and _ (for example codex-laptop)"
        );
    }
    Ok(format!("{ID_PREFIX}{name}"))
}

fn one_of(what: &str, value: &str, allowed: &[&str]) -> Result<()> {
    if !allowed.contains(&value) {
        bail!("{what} must be one of: {}", allowed.join(", "));
    }
    Ok(())
}

/// Make a principal and its key. Fails if the name is taken.
pub fn create(
    conn: &Connection,
    name: &str,
    vendor: &str,
    surface: &str,
    profile: &str,
) -> Result<Created> {
    let id = id_for(name)?;
    one_of("vendor", vendor, VENDORS)?;
    one_of("surface", surface, SURFACES)?;
    one_of("profile", profile, PROFILES)?;
    if get(conn, &id)?.is_some() {
        bail!("an agent named {id} already exists");
    }
    let key = new_key();
    let hint = key_hint(&key);
    conn.execute(
        "INSERT INTO principals (id, label, vendor, surface, profile, key_hash, key_hint)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, name.trim(), vendor, surface, profile, hash(&key), hint],
    )?;
    let principal = get(conn, &id)?.expect("just inserted");
    Ok(Created { principal, key })
}

/// The last four characters of a key, which the owner's list shows to tell keys apart.
fn key_hint(key: &str) -> String {
    let tail: Vec<char> = key.chars().rev().take(4).collect();
    tail.into_iter().rev().collect()
}

/// Give an agent a new key and end the old one at once, keeping the agent: its id, profile, state
/// and history stay, so every record that names it still reads true. Done by hand, when a key
/// leaks or a machine is retired; a key never ends on a timer. `None` for an agent that does not
/// exist or is revoked (a revoked agent has nothing to rotate).
pub fn rotate_key(conn: &Connection, id: &str) -> Result<Option<Created>> {
    let key = new_key();
    let changed = conn.execute(
        "UPDATE principals SET key_hash = ?2, key_hint = ?3 WHERE id = ?1 AND state != 'revoked'",
        params![id, hash(&key), key_hint(&key)],
    )?;
    if changed == 0 {
        return Ok(None);
    }
    let principal = get(conn, id)?.expect("just updated");
    Ok(Some(Created { principal, key }))
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Principal>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM principals WHERE id = ?1"),
            params![id],
            row,
        )
        .optional()?)
}

/// Every principal, newest first.
pub fn list(conn: &Connection) -> Result<Vec<Principal>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM principals ORDER BY created_at DESC, id"
    ))?;
    let rows = stmt.query_map([], row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// What a presented key means. A string without the key prefix is `Unknown` without a lookup.
pub fn standing(conn: &Connection, key: &str) -> Result<Standing> {
    if !key.starts_with(KEY_PREFIX) {
        return Ok(Standing::Unknown);
    }
    let found = conn
        .query_row(
            &format!("SELECT {COLS} FROM principals WHERE key_hash = ?1"),
            params![hash(key)],
            row,
        )
        .optional()?;
    Ok(match found {
        None => Standing::Unknown,
        Some(p) => match p.state.as_str() {
            "active" => Standing::Active(p),
            "paused" => Standing::Paused(p),
            _ => Standing::Revoked(p),
        },
    })
}

/// Note that a principal just called, at most once a minute.
pub fn touch(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE principals SET last_used_at = datetime('now')
         WHERE id = ?1 AND (last_used_at IS NULL OR last_used_at <= datetime('now', ?2))",
        params![id, format!("-{TOUCH_EVERY_SECS} seconds")],
    )?;
    Ok(())
}

/// Stop new calls but keep the agent and its key. Returns whether anything changed.
pub fn pause(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE principals SET state = 'paused' WHERE id = ?1 AND state = 'active'",
        params![id],
    )? > 0)
}

/// Pause every active agent at once (the owner's stop-everything). Returns how many were paused.
/// Resuming is one at a time, on purpose.
pub fn pause_all(conn: &Connection) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE principals SET state = 'paused' WHERE state = 'active'",
        [],
    )?)
}

/// Let a paused or held agent call again. A revoked one stays revoked.
pub fn resume(conn: &Connection, id: &str) -> Result<bool> {
    crate::write_tx::atomically(conn, "resume_agent", || {
        let held: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM principals
              WHERE id = ?1 AND hold IS NOT NULL AND state != 'revoked')",
            params![id],
            |r| r.get(0),
        )?;
        let changed = conn.execute(
            "UPDATE principals SET state = 'active', hold = NULL
              WHERE id = ?1 AND (state = 'paused' OR (state = 'active' AND hold IS NOT NULL))",
            params![id],
        )?;
        if held && changed > 0 {
            crate::copy_hold::resumed_agent(conn, id, chrono::Utc::now().timestamp())?;
        }
        Ok(changed > 0)
    })
}

/// End the agent for good: its key stops working and cannot be revived.
pub fn revoke(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE principals SET state = 'revoked', revoked_at = datetime('now')
         WHERE id = ?1 AND state != 'revoked'",
        params![id],
    )? > 0)
}

/// Change the tool profile. Takes effect on the next call.
pub fn set_profile(conn: &Connection, id: &str, profile: &str) -> Result<bool> {
    one_of("profile", profile, PROFILES)?;
    Ok(conn.execute(
        "UPDATE principals SET profile = ?2 WHERE id = ?1 AND state != 'revoked'",
        params![id, profile],
    )? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn db() -> Database {
        Database::open_memory().unwrap()
    }

    #[test]
    fn a_new_agent_gets_a_key_shown_once_and_only_its_hash_is_stored() {
        db().with_conn(|c| {
            let made = create(c, "codex-laptop", "openai", "cli-local", "notes")?;
            assert_eq!(made.principal.id, "pr_codex-laptop");
            assert!(made.key.starts_with(KEY_PREFIX));
            let stored: String =
                c.query_row("SELECT key_hash FROM principals", [], |r| r.get(0))?;
            assert_ne!(stored, made.key);
            assert_eq!(stored.len(), 64);
            assert_eq!(made.principal.key_hint, &made.key[made.key.len() - 4..]);
            let listed = format!("{:?}", list(c)?);
            assert!(!listed.contains(&made.key), "the key never comes back out");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_key_names_its_agent_and_a_look_alike_names_nobody() {
        db().with_conn(|c| {
            let a = create(c, "a", "openai", "cli-local", "read")?;
            let b = create(c, "b", "google", "cli-local", "notes")?;
            assert!(matches!(standing(c, &a.key)?, Standing::Active(p) if p.id == "pr_a"));
            assert!(matches!(standing(c, &b.key)?, Standing::Active(p) if p.id == "pr_b"));
            assert_eq!(standing(c, "hqp_nope")?, Standing::Unknown);
            assert_eq!(standing(c, "")?, Standing::Unknown);
            assert_eq!(standing(c, &a.key[KEY_PREFIX.len()..])?, Standing::Unknown);
            assert_eq!(standing(c, &format!("{}x", a.key))?, Standing::Unknown);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn pause_resume_and_revoke_move_one_agent_and_revoke_is_final() {
        db().with_conn(|c| {
            let a = create(c, "a", "openai", "cli-local", "read")?;
            let b = create(c, "b", "openai", "cli-local", "read")?;
            assert!(pause(c, "pr_a")?);
            assert!(!pause(c, "pr_a")?, "already paused");
            assert!(matches!(standing(c, &a.key)?, Standing::Paused(_)));
            assert!(matches!(standing(c, &b.key)?, Standing::Active(_)));
            assert!(resume(c, "pr_a")?);
            assert!(revoke(c, "pr_a")?);
            assert!(!resume(c, "pr_a")?, "a revoked agent stays revoked");
            assert!(!set_profile(c, "pr_a", "notes")?);
            assert!(matches!(standing(c, &a.key)?, Standing::Revoked(_)));
            assert!(!revoke(c, "pr_a")?);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn rotating_a_key_ends_the_old_one_and_keeps_the_agent() {
        db().with_conn(|c| {
            let a = create(c, "a", "openai", "cli-local", "agent")?;
            let b = create(c, "b", "openai", "cli-local", "read")?;
            pause(c, "pr_a")?;
            let new = rotate_key(c, "pr_a")?.expect("rotated");
            assert_ne!(new.key, a.key);
            assert_eq!(new.principal.id, "pr_a");
            assert_eq!(new.principal.profile, "agent");
            assert_eq!(new.principal.state, "paused", "rotating does not resume");
            assert!(new.key.ends_with(&new.principal.key_hint));
            assert!(matches!(standing(c, &a.key)?, Standing::Unknown));
            assert!(matches!(standing(c, &new.key)?, Standing::Paused(_)));
            assert!(
                matches!(standing(c, &b.key)?, Standing::Active(_)),
                "another agent's key is untouched"
            );
            assert!(rotate_key(c, "pr_nobody")?.is_none());
            revoke(c, "pr_a")?;
            assert!(
                rotate_key(c, "pr_a")?.is_none(),
                "a revoked agent stays revoked"
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn pause_all_stops_every_active_agent_and_leaves_revoked_ones_revoked() {
        db().with_conn(|c| {
            for n in ["a", "b", "c"] {
                create(c, n, "openai", "cli-local", "read")?;
            }
            revoke(c, "pr_c")?;
            assert_eq!(pause_all(c)?, 2);
            assert_eq!(pause_all(c)?, 0);
            assert_eq!(get(c, "pr_a")?.unwrap().state, "paused");
            assert_eq!(get(c, "pr_c")?.unwrap().state, "revoked");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn names_profiles_and_duplicates_are_checked() {
        db().with_conn(|c| {
            for bad in ["", "Has Space", "../x", &"a".repeat(33)] {
                assert!(
                    create(c, bad, "openai", "cli-local", "read").is_err(),
                    "{bad}"
                );
            }
            assert!(create(c, "x", "nobody", "cli-local", "read").is_err());
            assert!(create(c, "x", "openai", "moon", "read").is_err());
            assert!(create(c, "x", "openai", "cli-local", "full").is_err());
            create(c, "x", "openai", "cli-local", "read")?;
            assert!(create(c, "x", "openai", "cli-local", "read").is_err());
            assert!(
                create(c, "X", "openai", "cli-local", "read").is_err(),
                "case folds"
            );
            assert!(set_profile(c, "pr_x", "notes")?);
            assert_eq!(get(c, "pr_x")?.unwrap().profile, "notes");
            assert!(set_profile(c, "pr_x", "full").is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn last_use_moves_at_most_once_a_minute() {
        db().with_conn(|c| {
            create(c, "x", "openai", "cli-local", "read")?;
            assert_eq!(get(c, "pr_x")?.unwrap().last_used_at, None);
            touch(c, "pr_x")?;
            let first = get(c, "pr_x")?.unwrap().last_used_at;
            assert!(first.is_some());
            c.execute(
                "UPDATE principals SET last_used_at = '2000-01-01 00:00:00'",
                [],
            )?;
            touch(c, "pr_x")?;
            assert_ne!(
                get(c, "pr_x")?.unwrap().last_used_at.as_deref(),
                Some("2000-01-01 00:00:00")
            );
            Ok(())
        })
        .unwrap();
    }
}
