//! Running one verification review as a helper session (docs/TASK_VERIFICATION.md, "Reviews by a
//! helper").
//!
//! A review is a fresh session of purpose `review`: it starts under the `reviewer` command policy
//! (read-only), cannot publish or merge, and never moves its task. It is never the worker's own
//! session, because it is made here and belongs to no task. It reads only the evidence in its
//! prompt and hands its verdict back through `report_review`, which files it against the session
//! HQ made, not one the helper names. The lanes it may run on come from the owner's routing for
//! review work, minus any lane at its quota line, over its live cap, not installed, or without HQ
//! tools connected (without them it could not report).

use super::choose::{Lane, lanes_for};
use super::launch::{SpawnRequest, spawn_on};
use super::origin::GoalText;
use super::{Purpose, control, cwd::workspace_start_dir, resolve_in};
use crate::agent_host::{self, AgentStatus, HostBackend};
use anyhow::{Result, bail};
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::harness_sessions_registry::settle::review_verdict_of;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long one slice of waiting on the host lasts, so a verdict that landed is seen soon.
const SLICE: Duration = Duration::from_secs(5);

/// What a finished review hands back: the lane that really ran it (a quota fallback can change
/// it) and the verdict as the helper filed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub harness: String,
    pub verdict: String,
}

/// The review lanes in the owner's order. A lane that cannot take a review carries the reason.
/// An error means the host could not be reached at all.
pub async fn review_lanes(db: &Arc<Database>, cfg: &HqConfig) -> Result<Vec<Lane>> {
    let (db, cfg) = (db.clone(), cfg.clone());
    agent_host::blocking(move || -> Result<Vec<Lane>> {
        let host = agent_host::host(None).map_err(|e| anyhow::anyhow!("host unreachable: {e}"))?;
        let mut lanes = lanes_for(&db, &cfg, &host, Purpose::Review, None);
        for lane in &mut lanes {
            if lane.unusable.is_none() && !gets_hq_tools(&host, &cfg, &lane.name) {
                lane.unusable = Some("has no HQ tools connected".to_string());
            }
        }
        Ok(lanes)
    })
    .await?
}

fn gets_hq_tools(host: &dyn HostBackend, cfg: &HqConfig, lane: &str) -> bool {
    host.accepts_mcp()
        && resolve_in(&cfg.agent_host, lane).is_ok_and(|h| super::launch::wants_session_mcp(&h))
}

/// Stops the review session however the wait ends, a cut-off pass included.
struct StopOnDrop(Arc<Database>, String);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let (db, id) = (self.0.clone(), self.1.clone());
        std::thread::spawn(move || {
            let _ = control::stop(&db, &id);
        });
    }
}

/// The one shape a review session starts in: purpose `review` (so the `reviewer` command policy,
/// no publish, no merge, and it never moves a task), on no task, with no parent and no worktree.
/// It is a new session, so it can never be the worker's own.
fn review_request<'a>(
    lane: &'a str,
    prompt: &'a str,
    cwd: &'a std::path::Path,
) -> SpawnRequest<'a> {
    SpawnRequest {
        host: None,
        harness: lane,
        prompt: Some(prompt),
        cwd,
        label: "verification review",
        mission_id: None,
        watch: None,
        parent: None,
        goal: GoalText::default(),
        purpose: Some(Purpose::Review),
        observe: &[],
        model: None,
        worktree: None,
        owns: &[],
        policy: None,
    }
}

/// Starts a review session on `lane` with `prompt` and waits up to `timeout` for its verdict.
pub async fn run(db: &Arc<Database>, lane: &str, prompt: &str, timeout: Duration) -> Result<Ran> {
    let host = agent_host::host(None).map_err(|e| anyhow::anyhow!("host unreachable: {e}"))?;
    let dir = {
        let (h, l) = (host.clone(), lane.to_string());
        agent_host::blocking(move || workspace_start_dir(&h, None, "verification review", &l))
            .await??
    };
    let report = spawn_on(db, host, review_request(lane, prompt, &dir.path)).await?;
    let id = report["session_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("the review session reported no id"))?
        .to_string();
    let harness = report["harness"].as_str().unwrap_or(lane).to_string();
    let _stop = StopOnDrop(db.clone(), id.clone());
    let deadline = Instant::now() + timeout;
    loop {
        let verdict = {
            let (d, i) = (db.clone(), id.clone());
            db_read(d, i).await?
        };
        if let Some(verdict) = verdict {
            return Ok(Ran { harness, verdict });
        }
        if Instant::now() >= deadline {
            bail!("{harness} gave no verdict within {}s", timeout.as_secs());
        }
        let (d, i) = (db.clone(), id.clone());
        let waited = agent_host::blocking(move || {
            control::wait(&d, &i, &[AgentStatus::Done, AgentStatus::Blocked], SLICE)
        })
        .await??;
        match waited["agent_status"].as_str() {
            Some("blocked") => bail!("{harness} stopped at a dialog before it gave a verdict"),
            Some("done") => {
                let (d, i) = (db.clone(), id.clone());
                return match db_read(d, i).await? {
                    Some(verdict) => Ok(Ran { harness, verdict }),
                    None => bail!("{harness} ended without a verdict"),
                };
            }
            _ => {}
        }
    }
}

async fn db_read(db: Arc<Database>, id: String) -> Result<Option<String>> {
    Ok(tokio::task::spawn_blocking(move || db.with_conn(|c| review_verdict_of(c, &id))).await??)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_review_session_is_read_only_belongs_to_no_task_and_is_never_the_workers() {
        let dir = std::path::Path::new("/tmp/review");
        let req = review_request("codex", "p", dir);
        assert_eq!(req.purpose, Some(Purpose::Review));
        assert!(req.mission_id.is_none() && req.parent.is_none() && req.worktree.is_none());
        assert!(req.owns.is_empty() && req.observe.is_empty());
        // No policy asked for: the purpose's own, the read-only reviewer one.
        let db = Arc::new(Database::open_memory().unwrap());
        let policy = super::super::policy::choose(&db, req.policy, Purpose::Review, None)
            .unwrap()
            .expect("a review runs under a command policy");
        assert_eq!(policy.name, hq_core::command_policy::REVIEWER);
        assert!(!Purpose::Review.does_the_tasks_work());
    }
}
