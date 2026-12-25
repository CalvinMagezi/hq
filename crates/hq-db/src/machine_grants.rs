//! What an outside agent may read about the owner's machines, and the record of every read it made
//! (`sql/248_machine_read_grants.sql`, `docs/plans/host-state-tools.md`, slice S5).
//!
//! A grant is made only from the owner's approval of a request card (`hq_tools::device_state`
//! checks the signed approval and calls [`grant`]); nothing an outside caller can reach writes one.
//! Every grant ends within [`MAX_TTL_SECS`], and Stop everything ends them all ([`revoke_all`]).
//! Never leaves the device.

use anyhow::{Result, bail};
use rusqlite::params;

use crate::Database;

/// The longest a grant may last.
pub const MAX_TTL_SECS: i64 = 24 * 60 * 60;
/// How many audit rows are kept; the newest win.
pub const AUDIT_KEEP: i64 = 5_000;
/// The machine list that means every machine.
pub const ALL: &str = "all";

/// What a grant lets a caller see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// Power, storage, memory, network.
    Basic,
    /// Basic, plus load, heat, uptime and the helper programs found.
    Detail,
}

impl Tier {
    pub fn word(self) -> &'static str {
        match self {
            Tier::Basic => "basic",
            Tier::Detail => "detail",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        match w {
            "basic" => Some(Tier::Basic),
            "detail" => Some(Tier::Detail),
            _ => None,
        }
    }

    /// The groups this tier may see.
    pub fn groups(self) -> &'static [&'static str] {
        match self {
            Tier::Basic => &["power", "storage", "memory", "network"],
            Tier::Detail => &[
                "power", "storage", "memory", "network", "data", "load", "thermal", "uptime",
                "tools", "attached",
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    pub id: i64,
    pub actor: String,
    /// Machine ids, or `["all"]`.
    pub machines: Vec<String>,
    pub tier: Tier,
    pub created_at: i64,
    pub expires_at: i64,
}

impl Grant {
    /// Whether the grant covers `machine`.
    pub fn covers(&self, machine: &str) -> bool {
        self.machines.iter().any(|m| m == ALL || m == machine)
    }
}

/// Makes a grant for `actor`. `ttl_secs` is cut to [`MAX_TTL_SECS`]; an empty machine list is
/// refused.
pub fn grant(
    db: &Database,
    actor: &str,
    machines: &[String],
    tier: Tier,
    now: i64,
    ttl_secs: i64,
) -> Result<i64> {
    if actor.is_empty() || machines.is_empty() {
        bail!("a machine read grant names an actor and at least one machine");
    }
    let ttl = ttl_secs.clamp(1, MAX_TTL_SECS);
    let list = serde_json::to_string(machines)?;
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO machine_read_grants (actor, machines, tier, created_at, expires_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![actor, list, tier.word(), now, now + ttl],
        )?;
        Ok(c.last_insert_rowid())
    })
}

/// The grants `actor` holds now (not expired, not revoked), newest first.
pub fn active_for(db: &Database, actor: &str, now: i64) -> Result<Vec<Grant>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, actor, machines, tier, created_at, expires_at FROM machine_read_grants \
             WHERE actor = ?1 AND revoked_at IS NULL AND expires_at > ?2 ORDER BY id DESC",
        )?;
        let rows = stmt.query_map(params![actor, now], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, actor, machines, tier, created_at, expires_at) = row?;
            let (Ok(machines), Some(tier)) = (
                serde_json::from_str::<Vec<String>>(&machines),
                Tier::from_word(&tier),
            ) else {
                continue;
            };
            out.push(Grant {
                id,
                actor,
                machines,
                tier,
                created_at,
                expires_at,
            });
        }
        Ok(out)
    })
}

/// Ends every grant that is still in force. Returns how many were.
pub fn revoke_all(db: &Database, now: i64) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE machine_read_grants SET revoked_at = ?1 \
             WHERE revoked_at IS NULL AND expires_at > ?1",
            params![now],
        )?)
    })
}

/// One read an outside agent tried.
#[derive(Debug, Clone, PartialEq)]
pub struct Audit {
    pub at: i64,
    pub actor: String,
    pub machine: String,
    pub groups: String,
    pub fresh: bool,
    /// `allowed`, `no_grant`, `not_covered` or `group_not_allowed`.
    pub outcome: String,
}

/// Records one read, and drops the oldest rows past [`AUDIT_KEEP`].
pub fn record_audit(db: &Database, a: &Audit) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO machine_read_audit (at, actor, machine, groups, fresh, outcome) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![a.at, a.actor, a.machine, a.groups, a.fresh, a.outcome],
        )?;
        c.execute(
            "DELETE FROM machine_read_audit WHERE id <= \
             (SELECT MAX(id) FROM machine_read_audit) - ?1",
            params![AUDIT_KEEP],
        )?;
        Ok(())
    })
}

/// The newest `limit` reads, newest first.
pub fn audit_list(db: &Database, limit: usize) -> Result<Vec<Audit>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT at, actor, machine, groups, fresh, outcome FROM machine_read_audit \
             ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(Audit {
                at: r.get(0)?,
                actor: r.get(1)?,
                machine: r.get(2)?,
                groups: r.get(3)?,
                fresh: r.get(4)?,
                outcome: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn all() -> Vec<String> {
        vec![ALL.to_string()]
    }

    #[test]
    fn a_grant_covers_what_it_names_and_ends() {
        let db = Database::open_memory().unwrap();
        grant(&db, "pr_codex", &["a32".into()], Tier::Basic, NOW, 3600).unwrap();
        let g = &active_for(&db, "pr_codex", NOW + 10).unwrap()[0];
        assert!(g.covers("a32") && !g.covers("air"));
        assert_eq!(g.tier, Tier::Basic);
        assert!(active_for(&db, "pr_codex", NOW + 3601).unwrap().is_empty());
        assert!(active_for(&db, "pr_other", NOW + 10).unwrap().is_empty());
    }

    #[test]
    fn a_grant_for_all_covers_every_machine_and_nothing_lasts_past_a_day() {
        let db = Database::open_memory().unwrap();
        grant(&db, "grant:7", &all(), Tier::Detail, NOW, 10 * MAX_TTL_SECS).unwrap();
        let g = &active_for(&db, "grant:7", NOW).unwrap()[0];
        assert!(g.covers("anything"));
        assert_eq!(g.expires_at - g.created_at, MAX_TTL_SECS);
        assert!(grant(&db, "", &all(), Tier::Basic, NOW, 60).is_err());
        assert!(grant(&db, "pr_x", &[], Tier::Basic, NOW, 60).is_err());
    }

    #[test]
    fn stop_everything_ends_every_grant_once() {
        let db = Database::open_memory().unwrap();
        grant(&db, "pr_a", &all(), Tier::Basic, NOW, 3600).unwrap();
        grant(&db, "pr_b", &all(), Tier::Detail, NOW, 3600).unwrap();
        assert_eq!(revoke_all(&db, NOW + 5).unwrap(), 2);
        assert!(active_for(&db, "pr_a", NOW + 6).unwrap().is_empty());
        assert_eq!(revoke_all(&db, NOW + 6).unwrap(), 0);
    }

    #[test]
    fn tiers_name_their_groups() {
        assert!(!Tier::Basic.groups().contains(&"thermal"));
        assert!(Tier::Detail.groups().contains(&"thermal"));
        assert!(Tier::Detail.groups().contains(&"power"));
    }

    #[test]
    fn the_audit_keeps_the_newest_rows_newest_first() {
        let db = Database::open_memory().unwrap();
        for i in 0..3 {
            record_audit(
                &db,
                &Audit {
                    at: NOW + i,
                    actor: "pr_codex".into(),
                    machine: "a32".into(),
                    groups: "power".into(),
                    fresh: i == 2,
                    outcome: "allowed".into(),
                },
            )
            .unwrap();
        }
        let rows = audit_list(&db, 2).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].at, NOW + 2);
        assert!(rows[0].fresh && !rows[1].fresh);
    }
}
