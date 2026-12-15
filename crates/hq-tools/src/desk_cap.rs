//! What happens when a desk (a harness session) reaches the spending cap its owner set: the desk is
//! paused, and ONE Sign-off item asks the owner to raise the cap or stop the desk.
//!
//! This module only reads caps and pauses. Setting, raising and clearing a cap belong to the owner's
//! web routes; a test in `hq-web` fails if any tool, the agent or the MCP gateway names those.

use anyhow::{Result, bail};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::desk_caps;
use hq_db::harness_sessions_registry as registry;

/// Inbox source of the cap question. The web app answers it with [`RAISE_ACTION`] or [`STOP_ACTION`].
pub const DESK_CAP_SOURCE: &str = "desk-cap";
/// The dedup key is this, the session id, `:` and the cap in cents, so a raised cap can ask again.
pub const DESK_CAP_KEY_PREFIX: &str = "desk-cap:";
pub const RAISE_ACTION: &str = "raise_cap";
pub const STOP_ACTION: &str = "stop_desk";
const CENTS: f64 = 100.0;

/// The session id inside a desk-cap dedup key.
pub fn session_of_key(key: &str) -> Option<&str> {
    let rest = key.strip_prefix(DESK_CAP_KEY_PREFIX)?;
    rest.rsplit_once(':').map(|(session, _)| session)
}

/// Refuses new input to a desk that is paused at its cap.
pub fn refuse_if_paused(db: &Database, session_id: &str) -> Result<()> {
    crate::harness_session::envelope::refuse_if_paused(db, session_id)?;
    let id = session_id.to_string();
    if db.with_conn(move |c| desk_caps::is_paused(c, &id))? {
        bail!(
            "session {session_id} is paused: it reached the spending cap its owner set. The owner can raise the cap or stop it in Sign-off."
        );
    }
    Ok(())
}

/// Pauses every desk that has reached its cap and raises one Sign-off item for each.
pub fn enforce(db: &Database) -> Result<usize> {
    let hit = db.with_conn(desk_caps::reached)?;
    let mut raised = 0;
    for (session, spent, cap) in hit {
        let first = db.with_conn(|c| desk_caps::pause(c, &session))?;
        if !first {
            continue;
        }
        let label = db
            .with_conn(|c| registry::get(c, &session))?
            .map(|r| r.label)
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| session.clone());
        let item = ValueItem::new(
            DESK_CAP_SOURCE,
            ValueKind::ActionNeeded,
            format!("{label} reached its spending cap"),
            format!(
                "{label} has spent ${spent:.2} of its ${cap:.2} cap. HQ sends it no more work until \
                 you answer. Raise the cap by the same amount again, or stop the desk."
            ),
        )
        .with_dedup_key(format!(
            "{DESK_CAP_KEY_PREFIX}{session}:{}",
            (cap * CENTS).round() as i64
        ))
        .owner_only(true);
        hq_db::value_items::emit(db, &item)?;
        raised += 1;
    }
    Ok(raised)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::task_outcomes::{TaskOutcome, insert_if_new};

    fn spend(db: &Database, session: &str, usd: f64, ext: &str) {
        let mut o = TaskOutcome::now(session, 0, "m", "claude", "harness");
        o.origin = "harness".into();
        o.cost_usd = usd;
        o.external_id = Some(ext.into());
        db.with_conn(|c| insert_if_new(c, &o)).unwrap();
    }

    #[test]
    fn reaching_the_cap_pauses_and_asks_once() {
        let db = Database::open_memory().unwrap();
        // Raw SQL on purpose: the tools crate never calls the owner's cap writers.
        db.with_conn(|c| {
            Ok(c.execute(
                "INSERT INTO desk_caps (session_id, cap_usd, step_usd, updated_at) VALUES ('s1', 1.0, 1.0, 1)",
                [],
            )?)
        })
        .unwrap();
        spend(&db, "s1", 0.4, "a");
        assert_eq!(enforce(&db).unwrap(), 0);
        refuse_if_paused(&db, "s1").unwrap();
        spend(&db, "s1", 0.7, "b");
        assert_eq!(enforce(&db).unwrap(), 1);
        assert_eq!(enforce(&db).unwrap(), 0, "one item per pause");
        assert!(refuse_if_paused(&db, "s1").is_err());
        let items =
            hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
        let ask: Vec<_> = items
            .iter()
            .filter(|i| i.source_task == DESK_CAP_SOURCE)
            .collect();
        assert_eq!(ask.len(), 1);
        assert!(ask[0].owner_only);
        assert_eq!(
            session_of_key(ask[0].dedup_key.as_deref().unwrap()),
            Some("s1")
        );
    }
}
