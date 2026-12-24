//! What each session is held to: the command policy it started with
//! (`sql/105_session_policies.sql`) and the strict sandbox (`sql/159_session_strict.sql`).

use anyhow::Result;
use hq_core::command_policy::Policy;
use rusqlite::{Connection, OptionalExtension, params};

/// Stores the policy `session_id` started with. A resume stores it again.
pub fn record(c: &Connection, session_id: &str, policy: &Policy) -> Result<()> {
    c.execute(
        "INSERT INTO session_policies (session_id, name, rules) VALUES (?1, ?2, ?3) \
         ON CONFLICT(session_id) DO UPDATE SET name = excluded.name, rules = excluded.rules",
        params![session_id, policy.name, serde_json::to_string(policy)?],
    )?;
    Ok(())
}

/// The policy `session_id` started with; `None` when it has none (or its rules no longer
/// read, which leaves every dialog to the owner).
pub fn get(c: &Connection, session_id: &str) -> Result<Option<Policy>> {
    let rules: Option<String> = c
        .query_row(
            "SELECT rules FROM session_policies WHERE session_id = ?1",
            params![session_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(rules.and_then(|r| serde_json::from_str(&r).ok()))
}

/// "Stop everything": no session keeps a command line the owner approved for it on top of its
/// policy, so one resumed later asks again. The policy itself stays. Returns how many lines went.
pub fn forget_approved_commands(c: &Connection) -> Result<usize> {
    let ids: Vec<String> = c
        .prepare("SELECT session_id FROM session_policies")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut gone = 0;
    for id in ids {
        let Some(mut policy) = get(c, &id)?.filter(|p| !p.approved.is_empty()) else {
            continue;
        };
        gone += policy.approved.len();
        policy.approved.clear();
        record(c, &id, &policy)?;
    }
    Ok(gone)
}

/// Holds `session_id` to the strict sandbox for every later launch. There is no way back.
pub fn hold_strict(c: &Connection, session_id: &str) -> Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO session_strict (session_id) VALUES (?1)",
        params![session_id],
    )?;
    Ok(())
}

/// Whether `session_id` is held to the strict sandbox.
pub fn is_held_strict(c: &Connection, session_id: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_strict WHERE session_id = ?1)",
        params![session_id],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[test]
    fn a_session_held_strict_stays_so() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            assert!(!is_held_strict(c, "hs-1")?);
            hold_strict(c, "hs-1")?;
            hold_strict(c, "hs-1")?;
            assert!(is_held_strict(c, "hs-1")?);
            assert!(!is_held_strict(c, "hs-2")?);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn forgetting_approved_commands_leaves_the_policy_it_was_added_to() {
        let db = Database::open_memory().unwrap();
        let builder = hq_core::command_policy::resolve("builder", &Default::default())
            .unwrap()
            .unwrap();
        db.with_conn(|c| {
            record(
                c,
                "hs-1",
                &builder.clone().with_approved("git push origin x"),
            )?;
            record(c, "hs-2", &builder)?;
            assert_eq!(forget_approved_commands(c)?, 1);
            assert_eq!(get(c, "hs-1")?.as_ref(), Some(&builder));
            assert_eq!(forget_approved_commands(c)?, 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_policy_is_stored_whole_and_read_back() {
        let db = Database::open_memory().unwrap();
        let builder = hq_core::command_policy::resolve("builder", &Default::default())
            .unwrap()
            .unwrap();
        db.with_conn(|c| {
            assert_eq!(get(c, "hs-1")?, None);
            record(c, "hs-1", &builder)?;
            assert_eq!(get(c, "hs-1")?.as_ref(), Some(&builder));
            Ok(())
        })
        .unwrap();
    }
}
