//! What HQ did besides writing notes while answering one message: topic moves and Needs-you
//! clears. The reply's Undo reads these through `turn_sessions` (session to message) and asks the
//! existing undo of each kind, so nothing here decides whether an action can still be taken back.

use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, params};

pub const KIND_TOPIC: &str = "topic";
pub const KIND_CLEAR: &str = "inbox_clear";

/// Most actions one turn's Undo takes back.
pub const MAX_ACTIONS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub id: i64,
    pub kind: String,
    /// A topic event id (`topic`) or an item id (`inbox_clear`).
    pub reference: String,
    pub undone: bool,
}

/// How many of each kind a turn did, counting those the owner has since taken back.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Counts {
    pub topics: usize,
    pub cleared: usize,
}

impl Counts {
    pub fn total(&self) -> usize {
        self.topics + self.cleared
    }
}

/// HQ did `kind` in session `session_id`. A blank session or reference records nothing.
pub fn record(conn: &Connection, session_id: &str, kind: &str, reference: &str) -> Result<()> {
    let (session_id, reference) = (session_id.trim(), reference.trim());
    if session_id.is_empty() || reference.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO turn_actions (session_id, kind, reference, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![session_id, kind, reference, Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

/// The argument the runtime sets on a native session's tool calls (`hq_tools::provenance::
/// NATIVE_SESSION_ARG`, which a test there keeps equal to this). A native session strips any
/// `_hq_*` key the model sent before it sets its own, so this is never the model's word.
pub const SESSION_ARG: &str = "_hq_native_session";

/// [`record`] for a tool call: the session is read from the call's own runtime argument. A call with
/// none (a background caller) records nothing.
pub fn record_for_call(
    conn: &Connection,
    args: &serde_json::Value,
    kind: &str,
    reference: &str,
) -> Result<()> {
    match args.get(SESSION_ARG).and_then(serde_json::Value::as_str) {
        Some(session) => record(conn, session, kind, reference),
        None => Ok(()),
    }
}

/// The actions of the turn that `message_id` started, newest first (the order to take them back).
pub fn for_message(conn: &Connection, message_id: &str) -> Result<Vec<Action>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.kind, a.reference, a.undone_at IS NOT NULL
           FROM turn_actions a JOIN turn_sessions t ON t.session_id = a.session_id
          WHERE t.message_id = ?1
          ORDER BY a.id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![message_id, MAX_ACTIONS as i64], |r| {
        Ok(Action {
            id: r.get(0)?,
            kind: r.get(1)?,
            reference: r.get(2)?,
            undone: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn counts(conn: &Connection, message_id: &str) -> Result<Counts> {
    let mut out = Counts::default();
    for a in for_message(conn, message_id)? {
        match a.kind.as_str() {
            KIND_TOPIC => out.topics += 1,
            KIND_CLEAR => out.cleared += 1,
            _ => {}
        }
    }
    Ok(out)
}

pub fn mark_undone(conn: &Connection, id: i64) -> Result<()> {
    conn.execute(
        "UPDATE turn_actions SET undone_at = ?2 WHERE id = ?1",
        params![id, Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

/// Drop actions older than `retention_days` (the same span as the turn links).
pub fn prune(conn: &Connection, retention_days: i64) -> Result<usize> {
    let cutoff = (Utc::now() - chrono::Duration::days(retention_days)).to_rfc3339();
    Ok(conn.execute("DELETE FROM turn_actions WHERE created_at < ?1", [cutoff])?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[test]
    fn a_turn_lists_its_actions_newest_first_and_counts_each_kind() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let t = crate::chat::main_thread(c)?;
            let m = crate::chat::add_message(c, &t.thread_id, "user", "tidy")?;
            crate::turn_sessions::record(c, "s-1", &m.message_id)?;
            record(c, "s-1", KIND_TOPIC, "7")?;
            record(c, "s-1", KIND_CLEAR, "item-a")?;
            record(c, "s-1", KIND_CLEAR, "item-b")?;
            record(c, "s-other", KIND_TOPIC, "9")?;
            record(c, " ", KIND_TOPIC, "10")?;
            record(c, "s-1", KIND_TOPIC, " ")?;

            let all = for_message(c, &m.message_id)?;
            assert_eq!(
                all.iter().map(|a| a.reference.as_str()).collect::<Vec<_>>(),
                ["item-b", "item-a", "7"]
            );
            assert_eq!(
                counts(c, &m.message_id)?,
                Counts {
                    topics: 1,
                    cleared: 2
                }
            );
            assert_eq!(counts(c, "nope")?.total(), 0);

            mark_undone(c, all[0].id)?;
            assert!(for_message(c, &m.message_id)?[0].undone);
            Ok(())
        })
        .unwrap();
    }
}
