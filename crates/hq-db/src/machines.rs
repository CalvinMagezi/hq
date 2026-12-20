//! The machine registry (`sql/237_machines.sql`): every computer or phone HQ knows, what it is
//! for, and the last typed facts it reported. A look at a machine writes its facts and when it was
//! seen; the owner's roles, priority and kind are never touched by a look. Never leaves the device.

use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, params};

use crate::Database;

/// The jobs a machine can be given. A role HQ does not know is refused rather than stored.
pub const ROLES: &[&str] = &[
    "leader_candidate",
    "voter",
    "standby",
    "helper_host",
    "blind_store",
    "model_worker",
    "device_agent",
];

/// The kinds a machine can be.
pub const KINDS: &[&str] = &["phone", "laptop", "desktop", "vps", "unknown"];

#[derive(Debug, Clone, PartialEq)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub roles: Vec<String>,
    pub priority: i64,
    /// The last facts as JSON (`hq_core::machine_facts::MachineFacts`).
    pub facts: Option<String>,
    pub facts_at: Option<i64>,
    /// JSON array of the targets the last facts were outside of.
    pub breaches: String,
    pub checked_at: Option<i64>,
    pub last_seen: Option<i64>,
    pub created_at: i64,
}

impl Machine {
    /// Whether the last look was answered (the machine was seen at the last look).
    pub fn reachable(&self) -> bool {
        matches!((self.checked_at, self.last_seen), (Some(c), Some(s)) if c == s)
    }
}

const COLUMNS: &str = "id, name, kind, roles, priority, facts, facts_at, breaches, checked_at, \
                       last_seen, created_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Machine> {
    let roles: String = r.get(3)?;
    Ok(Machine {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        roles: serde_json::from_str(&roles).unwrap_or_default(),
        priority: r.get(4)?,
        facts: r.get(5)?,
        facts_at: r.get(6)?,
        breaches: r.get(7)?,
        checked_at: r.get(8)?,
        last_seen: r.get(9)?,
        created_at: r.get(10)?,
    })
}

/// A look at `id` was answered at `now` with these facts. The row is made if it is new. `kind`
/// is only a guess: it is used for a new row and for one still `unknown`, never over the owner's.
#[allow(clippy::too_many_arguments)]
pub fn note_facts(
    db: &Database,
    id: &str,
    name: &str,
    kind_guess: &str,
    facts_json: &str,
    facts_at: i64,
    breaches_json: &str,
    now: i64,
) -> Result<()> {
    let kind = if KINDS.contains(&kind_guess) {
        kind_guess
    } else {
        "unknown"
    };
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO machines (id, name, kind, facts, facts_at, breaches, checked_at, last_seen, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?7) \
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, \
               kind = CASE WHEN machines.kind = 'unknown' THEN excluded.kind ELSE machines.kind END, \
               facts = excluded.facts, facts_at = excluded.facts_at, breaches = excluded.breaches, \
               checked_at = excluded.checked_at, last_seen = excluded.last_seen",
            params![id, name, kind, facts_json, facts_at, breaches_json, now],
        )?;
        Ok(())
    })
}

/// A look at `id` got no answer at `now`. What it last said stays, so it can still be read.
pub fn note_silent(db: &Database, id: &str, name: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO machines (id, name, checked_at, created_at) VALUES (?1, ?2, ?3, ?3) \
             ON CONFLICT(id) DO UPDATE SET checked_at = excluded.checked_at, name = excluded.name",
            params![id, name, now],
        )?;
        Ok(())
    })
}

/// A host answered, but without facts (a build too old to know `host.facts`): it is known and
/// seen, and says nothing more.
pub fn note_seen_only(db: &Database, id: &str, name: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO machines (id, name, checked_at, last_seen, created_at) VALUES (?1, ?2, ?3, ?3, ?3) \
             ON CONFLICT(id) DO UPDATE SET checked_at = excluded.checked_at, \
               last_seen = excluded.last_seen, name = excluded.name",
            params![id, name, now],
        )?;
        Ok(())
    })
}

pub fn list(db: &Database) -> Result<Vec<Machine>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM machines ORDER BY priority, name"
        ))?;
        let rows = stmt.query_map([], row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

pub fn get(db: &Database, id: &str) -> Result<Option<Machine>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLUMNS} FROM machines WHERE id = ?1"),
            params![id],
            row,
        )
        .optional()?)
    })
}

/// Sets what a machine is for. Unknown roles are an error. `Ok(false)` when there is no such machine.
pub fn set_roles(db: &Database, id: &str, roles: &[String]) -> Result<bool> {
    if let Some(bad) = roles.iter().find(|r| !ROLES.contains(&r.as_str())) {
        bail!("unknown role '{bad}' (roles: {})", ROLES.join(", "));
    }
    let mut roles = roles.to_vec();
    roles.sort();
    roles.dedup();
    let json = serde_json::to_string(&roles)?;
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE machines SET roles = ?2 WHERE id = ?1",
            params![id, json],
        )? > 0)
    })
}

/// Lower is chosen first. `Ok(false)` when there is no such machine.
pub fn set_priority(db: &Database, id: &str, priority: i64) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE machines SET priority = ?2 WHERE id = ?1",
            params![id, priority],
        )? > 0)
    })
}

pub fn set_kind(db: &Database, id: &str, kind: &str) -> Result<bool> {
    if !KINDS.contains(&kind) {
        bail!("unknown kind '{kind}' (kinds: {})", KINDS.join(", "));
    }
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE machines SET kind = ?2 WHERE id = ?1",
            params![id, kind],
        )? > 0)
    })
}

/// Removes a machine the owner no longer has. Nothing removes one on its own: a host that is
/// silent for a week is still a machine.
pub fn forget(db: &Database, id: &str) -> Result<bool> {
    db.with_conn(|c| Ok(c.execute("DELETE FROM machines WHERE id = ?1", params![id])? > 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_makes_the_row_and_keeps_the_owners_roles_and_kind() {
        let db = Database::open_memory().unwrap();
        note_facts(
            &db,
            "native",
            "This computer",
            "laptop",
            "{\"a\":1}",
            90,
            "[]",
            100,
        )
        .unwrap();
        set_roles(
            &db,
            "native",
            &["voter".into(), "leader_candidate".into(), "voter".into()],
        )
        .unwrap();
        set_priority(&db, "native", 10).unwrap();
        set_kind(&db, "native", "desktop").unwrap();
        note_facts(
            &db,
            "native",
            "This computer",
            "laptop",
            "{\"a\":2}",
            190,
            "[\"x\"]",
            200,
        )
        .unwrap();
        let m = get(&db, "native").unwrap().unwrap();
        assert_eq!(m.roles, ["leader_candidate", "voter"]);
        assert_eq!((m.priority, m.kind.as_str()), (10, "desktop"));
        assert_eq!(m.facts.as_deref(), Some("{\"a\":2}"));
        assert_eq!(
            (m.facts_at, m.last_seen, m.created_at),
            (Some(190), Some(200), 100)
        );
        assert_eq!(m.breaches, "[\"x\"]");
        assert!(m.reachable());
    }

    #[test]
    fn a_kind_guess_fills_an_unknown_one_only() {
        let db = Database::open_memory().unwrap();
        note_silent(&db, "mac", "mac", 50).unwrap();
        assert_eq!(get(&db, "mac").unwrap().unwrap().kind, "unknown");
        note_facts(&db, "mac", "mac", "laptop", "{}", 60, "[]", 60).unwrap();
        assert_eq!(get(&db, "mac").unwrap().unwrap().kind, "laptop");
        note_facts(&db, "mac", "mac", "desktop", "{}", 70, "[]", 70).unwrap();
        assert_eq!(get(&db, "mac").unwrap().unwrap().kind, "laptop");
        // A guess that is not a kind is stored as unknown, never as text from a machine.
        note_facts(&db, "new", "new", "toaster", "{}", 70, "[]", 70).unwrap();
        assert_eq!(get(&db, "new").unwrap().unwrap().kind, "unknown");
    }

    #[test]
    fn a_silent_look_keeps_the_last_facts_and_says_it_was_not_answered() {
        let db = Database::open_memory().unwrap();
        note_facts(&db, "mac", "mac", "laptop", "{\"free\":9}", 100, "[]", 100).unwrap();
        note_silent(&db, "mac", "mac", 700).unwrap();
        let m = get(&db, "mac").unwrap().unwrap();
        assert_eq!(m.facts.as_deref(), Some("{\"free\":9}"));
        assert_eq!((m.checked_at, m.last_seen), (Some(700), Some(100)));
        assert!(!m.reachable());
    }

    #[test]
    fn a_host_too_old_for_facts_is_seen_and_has_none() {
        let db = Database::open_memory().unwrap();
        note_seen_only(&db, "air", "air", 100).unwrap();
        let m = get(&db, "air").unwrap().unwrap();
        assert!(m.reachable() && m.facts.is_none());
    }

    #[test]
    fn roles_and_kinds_the_registry_does_not_know_are_refused() {
        let db = Database::open_memory().unwrap();
        note_silent(&db, "mac", "mac", 1).unwrap();
        assert!(set_roles(&db, "mac", &["emperor".into()]).is_err());
        assert!(set_kind(&db, "mac", "toaster").is_err());
        assert_eq!(
            get(&db, "mac").unwrap().unwrap().roles,
            Vec::<String>::new()
        );
        // No such machine is a plain no, not an error.
        assert!(!set_roles(&db, "ghost", &["voter".into()]).unwrap());
        assert!(!set_priority(&db, "ghost", 1).unwrap());
    }

    #[test]
    fn machines_list_by_priority_then_name_and_are_forgotten_only_on_request() {
        let db = Database::open_memory().unwrap();
        for (id, p) in [("b", 100), ("a", 100), ("z", 5)] {
            note_silent(&db, id, id, 1).unwrap();
            set_priority(&db, id, p).unwrap();
        }
        let ids: Vec<String> = list(&db).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["z", "a", "b"]);
        assert!(forget(&db, "a").unwrap());
        assert!(!forget(&db, "a").unwrap());
        assert_eq!(list(&db).unwrap().len(), 2);
    }
}
