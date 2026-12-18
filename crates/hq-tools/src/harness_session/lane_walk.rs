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
/// `host`. `auto` says HQ picked the lanes; see [`rest_failed_lane`].
pub(super) async fn fall_through<F, Fut>(
    db: &Database,
    host: &str,
    auto: bool,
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
            // The brain's own subscription: not this lane's fault, so it is not rested, and the
            // next lane is tried (a named lane that is refused is the only lane, so it ends there).
            Try::Failed(e) if super::brain_guard::is_refusal(&e) => {
                walk.passed_over.push((lane.clone(), e));
            }
            Try::Failed(e) if super::fallback::lane_unavailable(&e.to_string()) => {
                rest_failed_lane(db, host, &lane, &e.to_string(), auto);
                walk.passed_over.push((lane.clone(), e));
            }
            Try::Failed(e) => {
                rest_failed_lane(db, host, &lane, &e.to_string(), auto);
                walk.stopped = Some((lane.clone(), e));
                break;
            }
        }
    }
    walk
}

/// Rests a lane whose start failed with a sign-in or limit error, so the next automatic pick
/// passes it over for a while. A lane HQ picked (`auto`) also rests briefly when its agent never
/// came up; one the owner named does not.
pub(super) fn rest_failed_lane(db: &Database, host: &str, lane: &str, error: &str, auto: bool) {
    if let Some(kind) = super::fallback::unavailable_kind(error) {
        super::fallback::cool_down(db, host, lane, kind);
    } else if auto && super::fallback::startup_failed(error) {
        super::fallback::rest_unstarted(db, host, lane);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNSTARTED: &str = "harness 'codex' did not start on host 'laptop' within 30s";

    async fn walk(auto: bool, error: &str) -> (Database, Walk) {
        let db = Database::open_memory().unwrap();
        let lanes = ["codex", "cursor"].map(str::to_string);
        let w = fall_through(&db, "laptop", auto, lanes, |lane| {
            let first = lane == "codex";
            let error = error.to_string();
            async move {
                match first {
                    true => Try::Failed(anyhow::anyhow!(error)),
                    false => Try::Started(Value::Null),
                }
            }
        })
        .await;
        (db, w)
    }

    fn resting_secs(db: &Database) -> Option<i64> {
        let now = chrono::Utc::now().timestamp();
        hq_db::lane_health::active_for(db, "laptop", "codex", now)
            .unwrap()
            .map(|c| c.cooldown_until - now)
    }

    #[tokio::test]
    async fn an_unstarted_agent_stops_the_walk_and_rests_briefly_only_when_hq_picked_it() {
        let (db, w) = walk(true, UNSTARTED).await;
        assert!(w.stopped.is_some() && w.started.is_none());
        assert!(resting_secs(&db).is_some_and(|s| s <= 5 * 60));
        // A named harness, which is also how `spawn.rs` calls it for an owner-approved agent.
        let (db, w) = walk(false, UNSTARTED).await;
        assert!(w.stopped.is_some());
        assert_eq!(resting_secs(&db), None);
        for loaded in [
            "(no agent registered for the pane)",
            "(the host stopped answering: x)",
        ] {
            let (db, _) = walk(true, &format!("{UNSTARTED} {loaded}")).await;
            assert_eq!(resting_secs(&db), None, "{loaded}");
        }
    }

    #[tokio::test]
    async fn a_refused_login_rests_the_lane_and_the_walk_goes_on() {
        let (db, w) = walk(false, "Authentication required").await;
        assert_eq!(w.passed_over.len(), 1);
        assert_eq!(w.started.map(|(lane, _)| lane).as_deref(), Some("cursor"));
        assert!(resting_secs(&db).is_some_and(|s| s > 5 * 60));
    }
}
