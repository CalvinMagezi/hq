//! Full passes (`sql/296_full_passes.sql`): which outside agent may run anything on which of the
//! owner's computers, and until when. Only `hq_tools::full_pass` writes here, and it starts a pass
//! only for a card the owner said yes to.

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};

use crate::Database;

/// A pass the owner said yes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass {
    pub id: String,
    /// The caller as the gateway names it (`grant:<id>`, `pr_<name>`).
    pub actor: String,
    /// The same caller in words, as the card said it.
    pub name: String,
    pub hosts: Vec<String>,
    /// Unix seconds.
    pub started_at: i64,
    pub ends_at: i64,
}

/// A pass asked for that nobody has collected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub id: String,
    pub actor: String,
    pub name: String,
    pub hosts: Vec<String>,
    pub hours: u64,
    pub reason: String,
    pub asked_at: i64,
}

const PASS_COLUMNS: &str = "id, actor, name, hosts, started_at, ends_at";
const ASK_COLUMNS: &str = "id, actor, name, hosts, hours, reason, asked_at";

fn hosts_of(json: String) -> Vec<String> {
    serde_json::from_str(&json).unwrap_or_default()
}

fn pass_of(r: &Row<'_>) -> rusqlite::Result<Pass> {
    Ok(Pass {
        id: r.get(0)?,
        actor: r.get(1)?,
        name: r.get(2)?,
        hosts: hosts_of(r.get(3)?),
        started_at: r.get(4)?,
        ends_at: r.get(5)?,
    })
}

fn ask_of(r: &Row<'_>) -> rusqlite::Result<Ask> {
    Ok(Ask {
        id: r.get(0)?,
        actor: r.get(1)?,
        name: r.get(2)?,
        hosts: hosts_of(r.get(3)?),
        hours: r.get::<_, i64>(4)?.unsigned_abs(),
        reason: r.get(5)?,
        asked_at: r.get(6)?,
    })
}

/// Starts a pass, ending any other the same agent holds: an agent has one at a time.
pub fn start(db: &Database, pass: &Pass) -> Result<()> {
    let hosts = serde_json::to_string(&pass.hosts)?;
    db.with_conn(|c| {
        c.execute(
            "UPDATE full_passes SET ended_at = ?2 WHERE actor = ?1 AND ended_at IS NULL",
            params![pass.actor, pass.started_at],
        )?;
        c.execute(
            "INSERT INTO full_passes (id, actor, name, hosts, started_at, ends_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                pass.id,
                pass.actor,
                pass.name,
                hosts,
                pass.started_at,
                pass.ends_at
            ],
        )?;
        Ok(())
    })
}

/// The pass `id`, while it runs.
pub fn live_by_id(db: &Database, id: &str, now: i64) -> Result<Option<Pass>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {PASS_COLUMNS} FROM full_passes
                 WHERE id = ?1 AND ended_at IS NULL AND ends_at > ?2"
            ),
            params![id, now],
            pass_of,
        )
        .optional()?)
    })
}

/// The pass `actor` holds now.
pub fn live_for(db: &Database, actor: &str, now: i64) -> Result<Option<Pass>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {PASS_COLUMNS} FROM full_passes
                 WHERE actor = ?1 AND ended_at IS NULL AND ends_at > ?2
                 ORDER BY started_at DESC LIMIT 1"
            ),
            params![actor, now],
            pass_of,
        )
        .optional()?)
    })
}

/// Every pass running now, oldest first.
pub fn live(db: &Database, now: i64) -> Result<Vec<Pass>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {PASS_COLUMNS} FROM full_passes
             WHERE ended_at IS NULL AND ends_at > ?1 ORDER BY started_at, id"
        ))?;
        let rows = stmt
            .query_map(params![now], pass_of)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    })
}

/// Ends one pass; whether it was running.
pub fn end(db: &Database, id: &str, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE full_passes SET ended_at = ?2 WHERE id = ?1 AND ended_at IS NULL",
            params![id, now],
        )? > 0)
    })
}

/// Ends every pass and forgets every request (Stop everything). Returns how many were running.
pub fn end_all(db: &Database, now: i64) -> Result<usize> {
    db.with_conn(|c| {
        let ran = c.execute(
            "UPDATE full_passes SET ended_at = ?1 WHERE ended_at IS NULL AND ends_at > ?1",
            params![now],
        )?;
        c.execute("DELETE FROM full_pass_asks", [])?;
        Ok(ran)
    })
}

pub fn add_ask(db: &Database, ask: &Ask) -> Result<()> {
    let hosts = serde_json::to_string(&ask.hosts)?;
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO full_pass_asks (id, actor, name, hosts, hours, reason, asked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                ask.id,
                ask.actor,
                ask.name,
                hosts,
                i64::try_from(ask.hours).unwrap_or(i64::MAX),
                ask.reason,
                ask.asked_at
            ],
        )?;
        Ok(())
    })
}

/// `actor`'s requests no older than `since`, newest first. Older ones are deleted.
pub fn asks(db: &Database, actor: &str, since: i64) -> Result<Vec<Ask>> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM full_pass_asks WHERE asked_at < ?1",
            params![since],
        )?;
        let mut stmt = c.prepare(&format!(
            "SELECT {ASK_COLUMNS} FROM full_pass_asks WHERE actor = ?1 ORDER BY asked_at DESC, id"
        ))?;
        let rows = stmt
            .query_map(params![actor], ask_of)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    })
}

/// Forgets a request; whether it was still there, so one yes starts one pass.
pub fn take_ask(db: &Database, id: &str) -> Result<bool> {
    db.with_conn(|c| Ok(c.execute("DELETE FROM full_pass_asks WHERE id = ?1", params![id])? > 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pass(id: &str, actor: &str) -> Pass {
        Pass {
            id: id.into(),
            actor: actor.into(),
            name: "An agent".into(),
            hosts: vec!["laptop".into()],
            started_at: 100,
            ends_at: 200,
        }
    }

    #[test]
    fn an_agent_holds_one_pass_at_a_time_and_it_ends_by_itself() {
        let db = Database::open_memory().unwrap();
        start(&db, &pass("a", "pr_x")).unwrap();
        start(&db, &pass("b", "pr_x")).unwrap();
        start(&db, &pass("c", "pr_y")).unwrap();
        assert_eq!(live_for(&db, "pr_x", 150).unwrap().unwrap().id, "b");
        assert_eq!(live(&db, 150).unwrap().len(), 2);
        assert!(live_by_id(&db, "a", 150).unwrap().is_none());
        assert!(live_for(&db, "pr_x", 200).unwrap().is_none());
        assert_eq!(end_all(&db, 150).unwrap(), 2);
        assert!(live(&db, 150).unwrap().is_empty());
    }

    #[test]
    fn a_request_is_taken_once_and_old_ones_are_forgotten() {
        let db = Database::open_memory().unwrap();
        let ask = Ask {
            id: "q".into(),
            actor: "pr_x".into(),
            name: "An agent".into(),
            hosts: vec!["laptop".into()],
            hours: 4,
            reason: "build".into(),
            asked_at: 100,
        };
        add_ask(&db, &ask).unwrap();
        assert_eq!(asks(&db, "pr_x", 50).unwrap(), vec![ask.clone()]);
        assert!(take_ask(&db, "q").unwrap());
        assert!(!take_ask(&db, "q").unwrap());
        add_ask(&db, &ask).unwrap();
        assert!(asks(&db, "pr_x", 101).unwrap().is_empty());
        assert!(!take_ask(&db, "q").unwrap());
    }
}
