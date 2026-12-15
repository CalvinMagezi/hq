//! A helper that stopped at a sign-in, quota or sandbox failure before doing anything is moved to
//! the next lane here, and only when that fails does the owner hear of it (`alerts.rs`). The
//! decision and the restart are `hq_tools::harness_session::failover`; this is the daemon's side:
//! find the host, ask, write down what came of it.

use super::*;
use hq_tools::harness_session::failover::{self, Failure, Outcome};

/// What came of an attempt to move a failed helper.
pub(super) enum Tried {
    /// The work runs on a new session on another lane.
    Moved,
    /// The session had already done work, so its screen is its own output and not a lane failure.
    Worked,
    /// HQ did not move it, and why (HQ's own words, never screen text).
    Declined(String),
}

pub(super) async fn try_move(
    db: &Database,
    cfg: Option<&HqConfig>,
    row: &registry::HarnessSessionRow,
    failure: &Failure,
    resolve: &HostResolver,
) -> Tried {
    let Some(cfg) = cfg else {
        return Tried::Declined("lane failover is not configured here".into());
    };
    let host = match (resolve.as_ref())(&row.host) {
        Ok(host) => host,
        Err(e) => return Tried::Declined(format!("its host cannot be reached: {e}")),
    };
    let arc = Arc::new(db.clone());
    match failover::attempt(&arc, cfg, row, failure, host).await {
        Outcome::Moved(moved) => {
            tracing::info!(
                session = %row.id,
                to = %moved.session,
                from_lane = %moved.from_harness,
                lane = %moved.harness,
                kind = failure.kind.as_str(),
                "session-supervisor: a helper that failed before any work was moved to another lane"
            );
            alerts::refresh_digest(db);
            Tried::Moved
        }
        Outcome::Worked(why) => {
            tracing::debug!(session = %row.id, %why, "session-supervisor: not a lane failure");
            Tried::Worked
        }
        Outcome::Declined(why) => {
            tracing::info!(session = %row.id, %why, "session-supervisor: a failed helper was not moved");
            record_event(
                db,
                &row.id,
                "failover_declined",
                serde_json::json!({ "why": why, "kind": failure.kind.as_str() }),
            );
            Tried::Declined(why)
        }
    }
}

/// The sentence the owner's item adds when HQ tried and could not move the work.
pub(super) fn declined_line(why: &str) -> String {
    format!(" HQ tried to move the work to another lane first and could not: {why}.")
}
