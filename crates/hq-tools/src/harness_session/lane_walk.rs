//! One fall-through loop over a list of lanes, for a start (`tools/spawn.rs`) and for a move
//! after a failure (`failover.rs`).
//!
//! The caller owns what a start needs (the request, the slot, the folder); this owns the rule for
//! what a failed try means. A lane that is unavailable (a sign-in that ran out, a limit, the agent
//! cap) is rested so routing passes it over, and the next lane is tried. A lane the caller turns
//! down (a limit refused the slot) is skipped without resting it. Any other failure (a bad
//! folder, a refused policy) stops the walk, because another lane would fail the same way.

use std::future::Future;

use anyhow::Result;
use hq_db::Database;
use serde_json::Value;

/// What one try on one lane came to.
pub(super) enum Try {
    /// The lane took the work; the session's report.
    Started(Value),
    /// The caller did not start it here (a limit refused the slot). Not the lane's fault.
    Skipped(String),
    /// The start was tried and failed.
    Failed(anyhow::Error),
}

impl From<Result<Value>> for Try {
    fn from(result: Result<Value>) -> Self {
        match result {
            Ok(report) => Try::Started(report),
            Err(e) => Try::Failed(e),
        }
    }
}

/// How a walk ended.
pub(super) struct Walk {
    /// The lane that took the work and its report.
    pub started: Option<(String, Value)>,
    /// Lanes that were unavailable or skipped, in order, with why (fixed words or the start's
    /// own error; never a screen).
    pub passed_over: Vec<(String, anyhow::Error)>,
    /// A failure that is not the lane's: the walk stopped on it.
    pub stopped: Option<(String, anyhow::Error)>,
}

/// Tries `lanes` in order until one starts. Rests a lane whose start failed as unavailable on
/// `host`.
pub(super) async fn fall_through<F, Fut>(
    db: &Database,
    host: &str,
    lanes: impl IntoIterator<Item = String>,
    mut attempt: F,
) -> Walk
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Try>,
{
    let mut walk = Walk {
        started: None,
        passed_over: Vec::new(),
        stopped: None,
    };
    for lane in lanes {
        match attempt(lane.clone()).await {
            Try::Started(report) => {
                walk.started = Some((lane, report));
                break;
            }
            Try::Skipped(why) => walk.passed_over.push((lane.clone(), anyhow::anyhow!(why))),
            Try::Failed(e) if super::fallback::lane_unavailable(&e.to_string()) => {
                rest_failed_lane(db, host, &lane, &e.to_string());
                walk.passed_over.push((lane.clone(), e));
            }
            Try::Failed(e) => {
                rest_failed_lane(db, host, &lane, &e.to_string());
                walk.stopped = Some((lane.clone(), e));
                break;
            }
        }
    }
    walk
}

/// Rests a lane whose start failed with a sign-in or limit error, or whose agent never came up,
/// so the next automatic pick passes it over for a while.
pub(super) fn rest_failed_lane(db: &Database, host: &str, lane: &str, error: &str) {
    if let Some(kind) = super::fallback::unavailable_kind(error) {
        super::fallback::cool_down(db, host, lane, kind);
    } else if super::fallback::startup_failed(error) {
        // The table knows three kinds; "would not launch" is the sandbox one, with its own words.
        let kind = hq_db::lane_health::KIND_SANDBOX;
        super::fallback::rest(db, host, lane, kind, "it did not start");
    }
}
