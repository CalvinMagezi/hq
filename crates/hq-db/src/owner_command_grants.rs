//! Kinds of command the owner allowed on one computer, in one folder, for one chat
//! (`sql/180_owner_command_grants.sql`). Inside a live grant, that chat's `host_run` calls of that
//! kind run without an approval each. Written only by the owner's answer route and revoked only
//! through the owner's web routes; no tool a model can call reaches either. The caller decides
//! what a "kind" is (`hq_tools::host_run`); this module stores and matches it.

use anyhow::Result;
use chrono::Utc;
use rusqlite::params;

use crate::Database;

/// How long a grant lasts when the owner does not say otherwise.
pub const DEFAULT_TTL_SECS: i64 = 8 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct OwnerCommandGrant {
    pub id: i64,
    pub host: String,
    pub cwd: String,
    pub kind: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub uses: i64,
}

/// Allows `kind` on `host` in `cwd` for chat `scope` until `now + ttl_secs`. A second grant of a
/// live one restarts its clock instead of adding a row.
pub fn grant(
    db: &Database,
    scope: &str,
    host: &str,
    cwd: &str,
    kind: &str,
    ttl_secs: i64,
) -> Result<()> {
    grant_at(db, scope, host, cwd, kind, ttl_secs, Utc::now().timestamp())
}

fn grant_at(
    db: &Database,
    scope: &str,
    host: &str,
    cwd: &str,
    kind: &str,
    ttl_secs: i64,
    now: i64,
) -> Result<()> {
    db.with_conn(|c| {
        let scope = &crate::chat::allow_scope(c, scope);
        // A lapsed grant still holds the unique slot until it is revoked: retire it first.
        c.execute(
            "UPDATE owner_command_grants SET revoked_at = ?5
             WHERE scope = ?1 AND host = ?2 AND cwd = ?3 AND kind = ?4
               AND revoked_at IS NULL AND expires_at <= ?5",
            params![scope, host, cwd, kind, now],
        )?;
        c.execute(
            "INSERT INTO owner_command_grants (scope, host, cwd, kind, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(scope, host, cwd, kind) WHERE revoked_at IS NULL
             DO UPDATE SET expires_at = excluded.expires_at",
            params![scope, host, cwd, kind, now, now + ttl_secs],
        )?;
        Ok(())
    })
}

/// Whether a live grant of `scope` covers exactly this kind, computer and folder.
pub fn allows(db: &Database, scope: &str, host: &str, cwd: &str, kind: &str) -> Result<bool> {
    allows_at(db, scope, host, cwd, kind, Utc::now().timestamp())
}

fn allows_at(
    db: &Database,
    scope: &str,
    host: &str,
    cwd: &str,
    kind: &str,
    now: i64,
) -> Result<bool> {
    db.with_conn(|c| {
        let scope = &crate::chat::allow_scope(c, scope);
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM owner_command_grants
             WHERE scope = ?1 AND host = ?2 AND cwd = ?3 AND kind = ?4
               AND revoked_at IS NULL AND expires_at > ?5)",
            params![scope, host, cwd, kind, now],
            |r| r.get(0),
        )?)
    })
}

/// Counts one call a grant let through.
pub fn record_use(db: &Database, scope: &str, host: &str, cwd: &str, kind: &str) -> Result<()> {
    db.with_conn(|c| {
        let scope = &crate::chat::allow_scope(c, scope);
        c.execute(
            "UPDATE owner_command_grants SET uses = uses + 1, last_used_at = ?5
             WHERE scope = ?1 AND host = ?2 AND cwd = ?3 AND kind = ?4 AND revoked_at IS NULL",
            params![scope, host, cwd, kind, Utc::now().timestamp()],
        )?;
        Ok(())
    })
}

/// The live grants of `scope`, for the chat's Details panel.
pub fn list(db: &Database, scope: &str) -> Result<Vec<OwnerCommandGrant>> {
    let now = Utc::now().timestamp();
    db.with_conn(|c| {
        let scope = &crate::chat::allow_scope(c, scope);
        let mut stmt = c.prepare(
            "SELECT id, host, cwd, kind, created_at, expires_at, uses FROM owner_command_grants
             WHERE scope = ?1 AND revoked_at IS NULL AND expires_at > ?2 ORDER BY host, cwd, kind",
        )?;
        let rows = stmt.query_map(params![scope, now], |r| {
            Ok(OwnerCommandGrant {
                id: r.get(0)?,
                host: r.get(1)?,
                cwd: r.get(2)?,
                kind: r.get(3)?,
                created_at: r.get(4)?,
                expires_at: r.get(5)?,
                uses: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Revokes grant `id`, but only if it belongs to `scope`. True when one was revoked.
pub fn revoke(db: &Database, scope: &str, id: i64) -> Result<bool> {
    db.with_conn(|c| {
        let scope = &crate::chat::allow_scope(c, scope);
        let n = c.execute(
            "UPDATE owner_command_grants SET revoked_at = ?3
             WHERE id = ?1 AND scope = ?2 AND revoked_at IS NULL",
            params![id, scope, Utc::now().timestamp()],
        )?;
        Ok(n > 0)
    })
}

/// Revokes every grant of `scope` (the chat was archived or deleted).
pub fn revoke_all(db: &Database, scope: &str) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE owner_command_grants SET revoked_at = ?2 WHERE scope = ?1 AND revoked_at IS NULL",
            params![scope, Utc::now().timestamp()],
        )?)
    })
}

/// Revokes every live grant of every chat: the owner's "stop everything". Returns how many.
pub fn revoke_every(db: &Database) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE owner_command_grants SET revoked_at = ?1 WHERE revoked_at IS NULL AND expires_at > ?1",
            params![Utc::now().timestamp()],
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Database {
        Database::open_memory().unwrap()
    }

    #[test]
    fn a_grant_covers_exactly_its_kind_computer_folder_and_chat_until_it_lapses() {
        let db = db();
        grant_at(
            &db,
            "web:t1",
            "mac",
            "/Users/alice/p",
            "git commit",
            100,
            1_000,
        )
        .unwrap();
        let ok = |scope, host, cwd, kind, at| allows_at(&db, scope, host, cwd, kind, at).unwrap();
        assert!(ok("web:t1", "mac", "/Users/alice/p", "git commit", 1_050));
        assert!(!ok("web:t1", "mac", "/Users/alice/p", "git commit", 1_100));
        assert!(!ok("web:t2", "mac", "/Users/alice/p", "git commit", 1_050));
        assert!(!ok(
            "web:t1",
            "other",
            "/Users/alice/p",
            "git commit",
            1_050
        ));
        assert!(!ok("web:t1", "mac", "/Users/alice/q", "git commit", 1_050));
        assert!(!ok("web:t1", "mac", "/Users/alice/p", "git add", 1_050));
    }

    #[test]
    fn granting_again_restarts_the_clock_and_a_lapsed_grant_can_be_granted_anew() {
        let db = db();
        grant_at(&db, "web:t1", "mac", "/w", "cargo test", 100, 1_000).unwrap();
        grant_at(&db, "web:t1", "mac", "/w", "cargo test", 100, 1_080).unwrap();
        assert!(allows_at(&db, "web:t1", "mac", "/w", "cargo test", 1_150).unwrap());
        grant_at(&db, "web:t1", "mac", "/w", "cargo test", 100, 5_000).unwrap();
        assert!(allows_at(&db, "web:t1", "mac", "/w", "cargo test", 5_050).unwrap());
    }

    #[test]
    fn revoke_needs_the_owning_chat_and_uses_are_counted() {
        let db = db();
        grant(&db, "web:t1", "mac", "/w", "git add", DEFAULT_TTL_SECS).unwrap();
        record_use(&db, "web:t1", "mac", "/w", "git add").unwrap();
        let g = list(&db, "web:t1").unwrap().remove(0);
        assert_eq!(g.uses, 1);
        assert!(!revoke(&db, "web:t2", g.id).unwrap());
        assert!(revoke(&db, "web:t1", g.id).unwrap());
        assert!(!allows(&db, "web:t1", "mac", "/w", "git add").unwrap());
    }

    #[test]
    fn revoke_all_clears_a_chat() {
        let db = db();
        grant(&db, "web:t1", "mac", "/w", "git add", DEFAULT_TTL_SECS).unwrap();
        grant(&db, "web:t1", "mac", "/w", "git commit", DEFAULT_TTL_SECS).unwrap();
        assert_eq!(revoke_all(&db, "web:t1").unwrap(), 2);
        assert!(list(&db, "web:t1").unwrap().is_empty());
    }
}
