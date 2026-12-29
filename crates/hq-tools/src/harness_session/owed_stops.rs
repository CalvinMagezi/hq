//! Helpers Stop everything could not reach. Their computer was asleep or cut off at the press, so
//! HQ writes down that they are still to be stopped and the daemon's minute tick tries again until
//! each one is (`hq_db::helper_stops`).

use std::sync::Arc;

use anyhow::Result;
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use hq_db::helper_stops;

/// Records every helper in `rows` as one to stop, before any is tried: a press cut short part way
/// is still finished. The owner's own desktop terminals are not HQ's to stop.
pub fn record(db: &Database, rows: &[HarnessSessionRow], now: i64) -> Result<()> {
    for row in rows {
        if row.origin != registry::ORIGIN_DESKTOP {
            helper_stops::owe(db, &row.id, now)?;
        }
    }
    Ok(())
}

/// Forgets the ones that are over, however they ended.
pub fn settle(db: &Database) -> Result<()> {
    for id in helper_stops::owed(db)? {
        let row = db.with_conn(|c| registry::get(c, &id))?;
        let over = row.is_none_or(|r| {
            r.status == registry::STATUS_STOPPED || r.status == registry::STATUS_EXITED
        });
        if over {
            helper_stops::settled(db, &id)?;
        }
    }
    Ok(())
}

/// Whether anything is still owed. One small query.
pub fn any(db: &Database) -> Result<bool> {
    Ok(!helper_stops::owed(db)?.is_empty())
}

/// Tries each owed stop once and returns how many went through now.
pub fn deliver(db: &Arc<Database>) -> Result<usize> {
    deliver_with(db, &|id| super::stop(db, id).map(|_| ()))
}

fn deliver_with(db: &Database, stop: &dyn Fn(&str) -> Result<()>) -> Result<usize> {
    settle(db)?;
    let mut delivered = 0;
    for id in helper_stops::owed(db)? {
        match stop(&id) {
            Ok(()) => {
                helper_stops::settled(db, &id)?;
                delivered += 1;
            }
            Err(e) => tracing::debug!(session = %id, error = %e, "owed stop: still cannot stop it"),
        }
    }
    Ok(delivered)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_with(ids: &[&str]) -> Database {
        let db = Database::open_memory().unwrap();
        for id in ids {
            helper_stops::owe(&db, id, 10).unwrap();
            db.with_conn(|c| {
                registry::insert(
                    c,
                    &registry::NewSession {
                        id,
                        harness: "claude-code",
                        label: "auth fix",
                        cwd: "/tmp",
                        mission_id: None,
                        placement: registry::Placement {
                            host: "mac",
                            agent_name: id,
                            workspace_id: "w",
                            pane_id: "p",
                        },
                        purpose: None,
                    },
                )
            })
            .unwrap();
        }
        db
    }

    #[test]
    fn a_stop_is_tried_until_it_goes_through() {
        let db = db_with(&["hs-a"]);
        let cut_off = |_: &str| anyhow::bail!("mac did not answer");
        assert_eq!(deliver_with(&db, &cut_off).unwrap(), 0);
        assert!(any(&db).unwrap(), "still owed");
        assert_eq!(deliver_with(&db, &|_| Ok(())).unwrap(), 1);
        assert!(!any(&db).unwrap());
    }

    #[test]
    fn a_helper_that_ended_by_itself_is_not_stopped_again() {
        let db = db_with(&["hs-a"]);
        db.with_conn(|c| registry::set_status(c, "hs-a", registry::STATUS_EXITED))
            .unwrap();
        let asked = |_: &str| -> Result<()> { panic!("nothing to stop") };
        assert_eq!(deliver_with(&db, &asked).unwrap(), 0);
        assert!(!any(&db).unwrap());
    }
}
