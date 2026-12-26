//! Running one verification review as a helper session (docs/TASK_VERIFICATION.md, "Reviews by a
//! helper").
//!
//! A review is a fresh session of purpose `review`: it starts under the `verifier` command policy
//! (read verbs and `git show`, `diff`, `log`, `status`; nothing is committed, built or pushed),
//! cannot publish or merge, and never moves its task. It is never the worker's own
//! session, because it is made here and belongs to no task. It reads only the evidence in its
//! prompt and hands its verdict back through `report_review`, which files it against the session
//! HQ made, not one the helper names. The lanes it may run on come from the owner's routing for
//! review work, minus any lane at its quota line, over its live cap, not installed, or without HQ
//! tools connected or no endpoint to reach them on (without them it could not report).

use super::choose::{Lane, lanes_for};
use super::launch::{SpawnRequest, spawn_on};
use super::origin::GoalText;
use super::{Purpose, checkout, control, cwd::workspace_start_dir, resolve_in};
use crate::agent_host::{self, AgentStatus, HostBackend};
use anyhow::{Result, bail};
use hq_core::command_policy;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::harness_sessions_registry::settle::review_verdict_of;
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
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
    review_lanes_on(db, cfg, None).await
}

/// [`review_lanes`] judged on `host_name`, the host a review will really start on.
pub async fn review_lanes_on(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host_name: Option<&str>,
) -> Result<Vec<Lane>> {
    let (db, cfg) = (db.clone(), cfg.clone());
    let host_name = host_name.map(str::to_string);
    agent_host::blocking(move || -> Result<Vec<Lane>> {
        let host = agent_host::host(host_name.as_deref())
            .map_err(|e| anyhow::anyhow!("host unreachable: {e}"))?;
        let mut lanes = lanes_for(&db, &cfg, &host, Purpose::Review, None);
        for lane in &mut lanes {
            if lane.unusable.is_none()
                && let Some(why) = no_hq_tools(&db, &host, &cfg, &lane.name)
            {
                lane.unusable = Some(why);
            }
        }
        Ok(lanes)
    })
    .await?
}

/// Why a lane would start without HQ tools, so a review on it could never report: the host takes
/// no MCP connection, the agent is not wired for one, or there is no endpoint for it to call
/// (`agent_host.agent_mcp_url`, or a bridge's own forward), which is the default.
fn no_hq_tools(
    db: &Arc<Database>,
    host: &dyn HostBackend,
    cfg: &HqConfig,
    lane: &str,
) -> Option<String> {
    if !host.accepts_mcp() {
        return Some("its host takes no HQ tools connection".to_string());
    }
    if !resolve_in(&cfg.agent_host, lane).is_ok_and(|h| super::launch::wants_session_mcp(&h)) {
        return Some("has no HQ tools connected".to_string());
    }
    endpoint_for(db, cfg, host.name())
        .is_none()
        .then(|| "has no HQ tools endpoint (agent_host.agent_mcp_url is not set)".to_string())
}

/// Where an agent on `host` reaches HQ's tools, the way a launch finds it (`launch::mcp_access`):
/// a paired machine's own forward, else `agent_host.agent_mcp_url`. Neither is set by default.
fn endpoint_for(db: &Arc<Database>, cfg: &HqConfig, host: &str) -> Option<String> {
    crate::agent_host::bridge_hosts::mcp_url_in(db, &cfg.agent_host, host)
        .or_else(|| cfg.agent_host.agent_mcp_url.clone())
}

/// The label every review session carries, which is how a stale one is told from any other.
const LABEL: &str = "verification review";
/// The label of a review of a branch before its pull request: a detached checkout that a publish
/// call is waiting on. The sweep leaves it alone while that call can still be waiting, and stops
/// it once it is older than any review is allowed to run (a crashed caller never will).
const PRE_PR_LABEL: &str = "pre-PR review";
/// How long a pre-PR reviewer may live before the sweep counts it abandoned: the longest wait for
/// a verdict plus time to stop it.
const PRE_PR_MAX_AGE: Duration = Duration::from_secs(15 * 60);
/// The event HQ records on a pre-PR reviewer it started itself. Anyone can give a session the
/// same label, so the sweep acts on this and not on the label alone.
const PRE_PR_MARK: &str = "pre_pr_reviewer";

/// Stops review sessions still running from an earlier pass: the daemon restarted mid-review, so
/// nothing waits on them and nothing would stop them. Only a session with this label, no task and
/// no parent is touched, and a pre-PR one only when HQ marked it as its own. It also tries again
/// to remove a pre-PR checkout an earlier stop left behind. Call it before a pass starts any of
/// its own.
pub async fn stop_stale(db: &Arc<Database>) {
    let db = db.clone();
    let _ = agent_host::blocking(move || {
        let with_status = |status: &str| {
            db.with_conn(|c| registry::list(c, Some(status), 500))
                .unwrap_or_default()
        };
        for row in with_status(registry::STATUS_RUNNING)
            .iter()
            .filter(|r| is_stale_review(&db, r))
        {
            tracing::info!(session = %row.id, "stopping a review session left by an earlier pass");
            if let Err(error) = control::stop(&db, &row.id) {
                tracing::warn!(session = %row.id, %error, "could not stop a stale review session");
            }
        }
        for status in [registry::STATUS_STOPPED, registry::STATUS_EXITED] {
            for row in with_status(status)
                .iter()
                .filter(|r| has_checkout_left(&db, r))
            {
                match agent_host::host(Some(&row.host)) {
                    Ok(host) => {
                        checkout::release(&db, &host, &row.id);
                    }
                    Err(error) => {
                        tracing::warn!(session = %row.id, %error, "review checkout not removed yet");
                    }
                }
            }
        }
    })
    .await;
}

fn is_stale_review(db: &Database, row: &HarnessSessionRow) -> bool {
    let ours = row.mission_id.is_none()
        && row.parent_session_id.is_none()
        && row.purpose == Purpose::Review.as_str();
    match row.label.as_str() {
        LABEL => ours,
        PRE_PR_LABEL => {
            ours && older_than(&row.created_at, PRE_PR_MAX_AGE) && is_marked(db, &row.id)
        }
        _ => false,
    }
}

/// Whether HQ started this session as a pre-PR reviewer.
fn is_marked(db: &Database, id: &str) -> bool {
    db.with_conn(|c| registry::count_events(c, id, PRE_PR_MARK))
        .is_ok_and(|n| n > 0)
}

/// Whether a finished pre-PR reviewer of ours still has its checkout on disk.
fn has_checkout_left(db: &Database, row: &HarnessSessionRow) -> bool {
    row.label == PRE_PR_LABEL
        && is_marked(db, &row.id)
        && db
            .with_conn(|c| hq_db::session_checkouts::get(c, &row.id))
            .ok()
            .flatten()
            .is_some_and(|c| c.worktree.is_some() && c.removed_at.is_none())
}

/// Whether a stored timestamp (RFC 3339, or SQLite's `YYYY-MM-DD HH:MM:SS` in UTC) is older than
/// `age`. One that cannot be read is not old, so it is never swept by mistake.
fn older_than(stamp: &str, age: Duration) -> bool {
    let at = chrono::DateTime::parse_from_rfc3339(stamp)
        .map(|t| t.with_timezone(&chrono::Utc))
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M:%S").map(|t| t.and_utc())
        });
    at.is_ok_and(|t| {
        chrono::Utc::now().signed_duration_since(t)
            > chrono::Duration::from_std(age).unwrap_or_default()
    })
}

/// Stops the review session however the wait ends, a cut-off pass included.
struct StopOnDrop(Arc<Database>, Option<String>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if let Some(id) = self.1.take() {
            let db = self.0.clone();
            std::thread::spawn(move || {
                if let Err(error) = control::stop(&db, &id) {
                    tracing::warn!(session = %id, %error, "could not stop review session");
                }
            });
        }
    }
}

/// The one shape a review session starts in: purpose `review` (so the `reviewer` command policy,
/// no publish, no merge, and it never moves a task), on no task, with no parent and no worktree.
/// It is a new session, so it can never be the worker's own.
fn review_request<'a>(
    lane: &'a str,
    prompt: &'a str,
    cwd: &'a std::path::Path,
    worktree: Option<agent_host::WorktreeBase>,
) -> SpawnRequest<'a> {
    // A review of a checkout is a pre-PR one; every other review is a task verification.
    let label = if worktree.is_some() {
        PRE_PR_LABEL
    } else {
        LABEL
    };
    SpawnRequest {
        origin: None,
        host: None,
        harness: lane,
        prompt: Some(prompt),
        cwd,
        label,
        mission_id: None,
        watch: None,
        parent: None,
        goal: GoalText::default(),
        purpose: Some(Purpose::Review),
        observe: &[],
        model: None,
        worktree,
        owns: &[],
        policy: Some(command_policy::VERIFIER),
    }
}

/// Starts a review session on `lane` with `prompt` and waits up to `timeout` for its verdict.
pub async fn run(db: &Arc<Database>, lane: &str, prompt: &str, timeout: Duration) -> Result<Ran> {
    run_in(db, lane, prompt, timeout, None).await
}

/// A commit of a repository a review reads, checked out detached for it alone.
pub struct Checkout<'a> {
    /// The host that holds the folder.
    pub host: &'a str,
    /// Any folder of the repository, such as the helper's own worktree.
    pub repo_dir: &'a std::path::Path,
    pub commit: &'a str,
}

/// [`run`], with the reviewer started in a detached worktree of `checkout` when one is given.
pub async fn run_in(
    db: &Arc<Database>,
    lane: &str,
    prompt: &str,
    timeout: Duration,
    checkout: Option<Checkout<'_>>,
) -> Result<Ran> {
    let host_name = checkout.as_ref().map(|c| c.host);
    let host = agent_host::host(host_name).map_err(|e| anyhow::anyhow!("host unreachable: {e}"))?;
    let dir = match &checkout {
        Some(c) => c.repo_dir.to_path_buf(),
        None => {
            let (h, l) = (host.clone(), lane.to_string());
            agent_host::blocking(move || workspace_start_dir(&h, None, LABEL, &l))
                .await??
                .path
        }
    };
    let pre_pr_commit = checkout.as_ref().map(|c| c.commit.to_string());
    let base = checkout.map(|c| agent_host::WorktreeBase::Detached(c.commit.to_string()));
    let report = spawn_on(db, host.clone(), review_request(lane, prompt, &dir, base)).await?;
    let id = report["session_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("the review session reported no id"))?
        .to_string();
    let harness = report["harness"].as_str().unwrap_or(lane).to_string();
    let mut stop = StopOnDrop(db.clone(), Some(id.clone()));
    if pre_pr_commit.is_some() {
        db.with_conn(|c| registry::record_event(c, &id, PRE_PR_MARK, "hq", None))?;
    }
    let result = wait_for_verdict(db, &id, harness, timeout).await;
    let Some(commit) = pre_pr_commit else {
        return result;
    };
    // The reviewer is stopped before its checkout is looked at, so it cannot write afterwards.
    // One that cannot be stopped may still be writing: its verdict does not stand.
    let stopped = {
        let (db, id) = (db.clone(), id.clone());
        agent_host::blocking(move || stop_keeping_checkout(&db, &id)).await
    };
    match stopped {
        Ok(Ok(_)) => stop.1 = None,
        Ok(Err(e)) | Err(e) => {
            bail!("the reviewer could not be stopped, so its verdict does not stand: {e}")
        }
    }
    // A reviewer that changed the checkout or moved its HEAD reviewed something else than the
    // commit that would be pushed: its verdict does not stand.
    let result = match result {
        Ok(ran) => untouched_checkout(db, &id, host_name, &commit).map(|()| ran),
        failed => failed,
    };
    let released = {
        let (db, id) = (db.clone(), id.clone());
        agent_host::blocking(move || checkout::release(&db, &host, &id)).await?
    };
    // A checkout left behind is not a clean cleanup. The sweep tries it again.
    if let Some(kept) = released.as_ref().and_then(|r| r["kept"].as_str()) {
        bail!("the review checkout was kept at {kept}, so the review is not clean");
    }
    result
}

/// `control::stop`, leaving the worktree where it is, so it can be looked at once the agent is
/// gone and then released.
fn stop_keeping_checkout(db: &Arc<Database>, id: &str) -> Result<serde_json::Value> {
    let row = control::get_row_to_act(db, id)?;
    let (host, agent) = control::locate(&row)?;
    control::stop_on_with_checkout(db, &host, &row, agent, true, registry::STOP_OWNER)
}

/// Fails unless the review checkout still sits at `commit` with nothing changed in it.
fn untouched_checkout(
    db: &Arc<Database>,
    id: &str,
    host: Option<&str>,
    commit: &str,
) -> Result<()> {
    let mut view = serde_json::json!({});
    control::add_worktree_status_on(db, id, || agent_host::host(host), &mut view);
    let status = &view["worktree_status"];
    if status.is_null() {
        bail!("could not confirm the review checkout was left alone");
    }
    if status["head"].as_str() != Some(commit) || status["changed"].as_u64() != Some(0) {
        bail!("the reviewer changed the checkout it was given");
    }
    Ok(())
}

async fn wait_for_verdict(
    db: &Arc<Database>,
    id: &str,
    harness: String,
    timeout: Duration,
) -> Result<Ran> {
    let deadline = Instant::now() + timeout;
    loop {
        let verdict = {
            let (d, i) = (db.clone(), id.to_string());
            db_read(d, i).await?
        };
        if let Some(verdict) = verdict {
            return Ok(Ran { harness, verdict });
        }
        if Instant::now() >= deadline {
            bail!("{harness} gave no verdict within {}s", timeout.as_secs());
        }
        let (d, i) = (db.clone(), id.to_string());
        let waited = agent_host::blocking(move || {
            control::wait(&d, &i, &[AgentStatus::Done, AgentStatus::Blocked], SLICE)
        })
        .await??;
        match waited["agent_status"].as_str() {
            Some("blocked") => bail!("{harness} stopped at a dialog before it gave a verdict"),
            Some("done") => {
                let (d, i) = (db.clone(), id.to_string());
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
    tokio::task::spawn_blocking(move || db.with_conn(|c| review_verdict_of(c, &id))).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lane_with_no_hq_tools_endpoint_is_not_usable() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        assert_eq!(
            endpoint_for(&db, &cfg, "native"),
            None,
            "the default has none"
        );
        cfg.agent_host.agent_mcp_url = Some("http://127.0.0.1:1/mcp".into());
        assert!(endpoint_for(&db, &cfg, "native").is_some());
    }

    #[test]
    fn only_a_running_unattached_review_session_is_stale() {
        use hq_db::harness_sessions_registry::{self as registry, NewSession, Placement};
        let db = Database::open_memory().unwrap();
        let mk = |id: &str, label: &str, mission: Option<&str>, purpose: &str| {
            db.with_conn(|c| {
                registry::insert(
                    c,
                    &NewSession {
                        id,
                        harness: "codex",
                        label,
                        cwd: "/t",
                        mission_id: mission,
                        placement: Placement {
                            host: "native",
                            agent_name: id,
                            workspace_id: id,
                            pane_id: id,
                        },
                        purpose: Some(purpose),
                    },
                )
            })
            .unwrap();
        };
        mk("hs-stale", LABEL, None, "review");
        mk("hs-task-review", LABEL, Some("tk-1"), "review");
        mk("hs-other-label", "my review", None, "review");
        mk("hs-code", LABEL, None, "code");
        mk("hs-pre-pr", PRE_PR_LABEL, None, "review");
        mk("hs-hand-made", PRE_PR_LABEL, None, "review");
        db.with_conn(|c| {
            registry::record_event(c, "hs-pre-pr", PRE_PR_MARK, "hq", None)?;
            c.execute(
                "UPDATE harness_sessions SET created_at = '2000-01-01 00:00:00' WHERE id LIKE 'hs-%'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let mut stale: Vec<String> = db
            .with_conn(|c| registry::list(c, Some(registry::STATUS_RUNNING), 50))
            .unwrap()
            .iter()
            .filter(|r| is_stale_review(&db, r))
            .map(|r| r.id.clone())
            .collect();
        stale.sort();
        // The one with the same label that HQ never marked is someone's own, however old.
        assert_eq!(stale, ["hs-pre-pr", "hs-stale"]);
    }

    #[test]
    fn only_a_marked_pre_pr_reviewer_with_its_checkout_still_there_is_cleaned_up() {
        use hq_db::harness_sessions_registry::{NewSession, Placement};
        use hq_db::session_checkouts::{self as checkouts, NewCheckout};
        let db = Database::open_memory().unwrap();
        for id in ["hs-left", "hs-removed", "hs-hand-made"] {
            db.with_conn(|c| {
                registry::insert(
                    c,
                    &NewSession {
                        id,
                        harness: "codex",
                        label: PRE_PR_LABEL,
                        cwd: "/t",
                        mission_id: None,
                        placement: Placement {
                            host: "native",
                            agent_name: id,
                            workspace_id: id,
                            pane_id: id,
                        },
                        purpose: Some("review"),
                    },
                )?;
                checkouts::record(
                    c,
                    &NewCheckout {
                        session_id: id,
                        folder: "/t/w",
                        worktree: Some("/t/w"),
                        repo: Some("/t"),
                        branch: None,
                        detached: Some("abc"),
                        owns: &[],
                        head: None,
                    },
                )?;
                if id != "hs-hand-made" {
                    registry::record_event(c, id, PRE_PR_MARK, "hq", None)?;
                }
                if id == "hs-removed" {
                    checkouts::mark_removed(c, id)?;
                }
                Ok(())
            })
            .unwrap();
        }
        let left: Vec<String> = db
            .with_conn(|c| registry::list(c, None, 50))
            .unwrap()
            .iter()
            .filter(|r| has_checkout_left(&db, r))
            .map(|r| r.id.clone())
            .collect();
        assert_eq!(left, ["hs-left"]);
    }

    #[test]
    fn a_review_session_is_read_only_belongs_to_no_task_and_is_never_the_workers() {
        let dir = std::path::Path::new("/tmp/review");
        let req = review_request("codex", "p", dir, None);
        assert_eq!(req.purpose, Some(Purpose::Review));
        assert!(req.mission_id.is_none() && req.parent.is_none() && req.worktree.is_none());
        assert!(req.owns.is_empty() && req.observe.is_empty());
        // It asks for the read-only verifier policy, not the reviewer one other sessions use.
        let db = Arc::new(Database::open_memory().unwrap());
        let policy = super::super::policy::choose(&db, req.policy, Purpose::Review, None)
            .unwrap()
            .expect("a review runs under a command policy");
        assert_eq!(policy.name, command_policy::VERIFIER);
        assert!(policy.decide("git push origin main").as_str() == "deny");
        assert!(policy.decide("git commit -m x").as_str() == "deny");
        assert!(policy.decide("cargo build").as_str() == "deny");
        assert!(!Purpose::Review.does_the_tasks_work());
    }
}
