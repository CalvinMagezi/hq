//! The real [`World`]: reads and stops sessions through the host, pushes through the same gated
//! publish flow a helper uses, and starts the next session through `spawn_on` (a helper) or the
//! native edge spawn (`hq-edge`).

use super::decide::Checkout;
use super::engine::{Looked, Request, StartPlan, World};
use super::{EDGE, decide};
use crate::agent_host::{self, Host, WorktreeBase};
use crate::harness_session::choose::{Lane, lanes_for};
use crate::harness_session::{GoalText, Purpose, SpawnRequest};
use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::harness_sessions_registry::HarnessSessionRow;
use serde_json::{Value, json};
use std::path::Path as FsPath;
use std::sync::Arc;

pub struct Live {
    pub db: Arc<Database>,
    pub cfg: HqConfig,
    pub host: Host,
}

impl Live {
    fn worktree_path(&self, row: &HarnessSessionRow) -> Option<String> {
        let id = row.id.clone();
        let co = self
            .db
            .with_conn(move |c| hq_db::session_checkouts::get(c, &id))
            .ok()
            .flatten()?;
        Some(co.worktree.clone().unwrap_or(co.folder))
    }

    fn task_text(&self, row: &HarnessSessionRow) -> String {
        let Some(t) = row.mission_id.clone() else {
            return String::new();
        };
        self.db
            .with_conn(move |c| hq_db::tasks::get_task(c, &t))
            .ok()
            .flatten()
            .map(|t| format!("{}\n{}", t.title, t.description))
            .unwrap_or_default()
    }
}

#[async_trait]
impl World for Live {
    fn host_name(&self) -> String {
        self.host.name().to_string()
    }

    async fn lanes(&self) -> Vec<Lane> {
        let (db, cfg, host) = (self.db.clone(), self.cfg.clone(), self.host.clone());
        agent_host::blocking(move || lanes_for(&db, &cfg, &*host, Purpose::Code, None))
            .await
            .unwrap_or_default()
    }

    async fn inspect(&self, row: &HarnessSessionRow) -> Option<Looked> {
        if crate::harness_session::edge::is_edge(row) {
            let id = row.id.clone();
            let e = self
                .db
                .with_conn(move |c| hq_db::edge_sessions::get(c, &id))
                .ok()
                .flatten()?;
            return Some(Looked {
                branch: Some(e.branch),
                repo: Some(e.repo),
                edge_pushed: e.pr_url.is_some(),
                pr_url: e.pr_url,
                last_verification: e.blocked_reason,
                ..Default::default()
            });
        }
        let repo = crate::harness_session::edge::repo_for(&json!({}), &self.task_text(row)).ok();
        let path = self.worktree_path(row)?;
        let host = self.host.clone();
        let p = path.clone();
        let status = agent_host::blocking(move || host.worktree_status(&p, None))
            .await
            .ok()?
            .ok()?;
        let id = row.id.clone();
        let co = self
            .db
            .with_conn(move |c| hq_db::session_checkouts::get(c, &id))
            .ok()
            .flatten();
        let branch = status.branch.clone().or(co.and_then(|c| c.branch));
        let looked = Checkout {
            head_sha: status.head.clone(),
            dirty_files: status.changed as u32,
            ahead: status.ahead.unwrap_or(0),
            pushed: status.ahead.is_some(),
        };
        // This look is also the last one taken while the computer was reachable.
        let beat = hq_db::tasks::Heartbeat {
            session_id: row.id.clone(),
            branch: branch.clone(),
            head_sha: looked.head_sha.clone(),
            dirty_files: looked.dirty_files,
            ahead: looked.ahead,
            seen_at: chrono::Utc::now().timestamp(),
        };
        let _ = self
            .db
            .with_conn(move |c| hq_db::tasks::record_heartbeat(c, &beat));
        Some(Looked {
            checkout: Some(looked),
            branch,
            repo,
            ..Default::default()
        })
    }

    async fn wip_commit(&self, row: &HarnessSessionRow) -> Result<String> {
        if self.host.name() != "local" {
            bail!(
                "HQ can save uncommitted work only on this computer; the host is {}",
                self.host.name()
            );
        }
        let path = self
            .worktree_path(row)
            .ok_or_else(|| anyhow!("HQ keeps no record of where it writes"))?;
        for args in [
            vec!["add", "-A"],
            vec![
                "commit",
                "--no-verify",
                "-m",
                "WIP: safety commit before handover",
            ],
        ] {
            git(&path, &args).await?;
        }
        Ok(git(&path, &["rev-parse", "HEAD"]).await?.trim().to_string())
    }

    async fn push(
        &self,
        row: &HarnessSessionRow,
        branch: &str,
        repo: &str,
    ) -> Result<Option<String>> {
        let title = format!("{branch}: work in progress");
        let body = format!("Handed over from session {} (HQ handover).", row.id);
        let cfg = self.cfg.agent_host.publish.clone();
        let host = self.host.clone();
        let reply = crate::harness_session::publish::publish_for(
            &self.db,
            &cfg,
            &row.id,
            (&title, &body),
            move |_| Ok(host),
        )
        .await?;
        match reply["status"].as_str() {
            Some("published") => {
                if reply["repo"]
                    .as_str()
                    .is_some_and(|r| !r.eq_ignore_ascii_case(repo))
                {
                    bail!("the branch belongs to another repository than {repo}");
                }
                Ok(reply["url"].as_str().map(str::to_string))
            }
            Some("pending_owner_approval") => bail!(
                "the owner has not yet allowed pull requests for {repo}; HQ asked, and the handover can be asked for again once they answer"
            ),
            _ => bail!("publish did not report a result"),
        }
    }

    async fn stop(&self, row: &HarnessSessionRow) -> Result<()> {
        if crate::harness_session::edge::is_edge(row) {
            crate::harness_session::edge::stop(&self.db, &row.id)?;
            return Ok(());
        }
        let (db, host, row) = (self.db.clone(), self.host.clone(), row.clone());
        agent_host::blocking(move || {
            let agent = host.agent(&row.agent_name).ok().flatten();
            crate::harness_session::control::stop_on(&db, &host, &row, agent)
        })
        .await??;
        Ok(())
    }

    async fn start(&self, plan: &StartPlan) -> Result<String> {
        if plan.harness == EDGE {
            let reply = crate::harness_session::edge::spawn(
                &self.db,
                &json!({
                    "task_id": plan.task_id,
                    "repo": plan.packet.repo,
                    "branch": plan.packet.branch,
                    "start_sha": plan.packet.head_sha,
                    "pr_url": plan.packet.pr_url,
                    "prompt": plan.brief,
                    "label": plan.label,
                }),
            )
            .await?;
            return id_of(&reply);
        }
        let base = plan.branch.as_ref().map(|name| WorktreeBase::Branch {
            name: name.clone(),
            from: plan.from_ref.clone(),
        });
        let reply = crate::harness_session::spawn_on(
            &self.db,
            self.host.clone(),
            SpawnRequest {
                origin: Some(plan.origin.as_str()),
                host: Some(self.host.name()),
                harness: &plan.harness,
                prompt: Some(plan.brief.as_str()),
                cwd: FsPath::new(&plan.folder),
                label: &plan.label,
                mission_id: Some(plan.task_id.as_str()),
                watch: None,
                parent: None,
                goal: GoalText::default(),
                purpose: Some(Purpose::Code),
                observe: &[],
                model: None,
                worktree: base,
                owns: &plan.owns,
                policy: plan.policy.as_deref(),
            },
        )
        .await?;
        id_of(&reply)
    }
}

fn id_of(reply: &Value) -> Result<String> {
    reply["session_id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| anyhow!("the new session reported no id"))
}

async fn git(dir: &str, args: &[&str]) -> Result<String> {
    let out = tokio::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .output()
        .await?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What the supervisor (or any internal caller) asks for: hand over `session_id` because of
/// `cause`, on the host the session runs on.
pub async fn supervisor_command(
    db: &Arc<Database>,
    session_id: &str,
    cause: decide::Cause,
) -> Result<Value> {
    let cfg = HqConfig::load()?;
    let key = session_id.to_string();
    let row = db
        .with_conn(move |c| hq_db::harness_sessions_registry::get(c, &key))?
        .ok_or_else(|| anyhow!("no harness session '{session_id}'"))?;
    let host = agent_host::host(Some(row.host.as_str()))?;
    let world = Live {
        db: db.clone(),
        cfg,
        host,
    };
    super::engine::handover(
        db,
        &world,
        Request {
            session_id: session_id.to_string(),
            to: None,
            cause,
            repo: None,
            do_not_repeat: Vec::new(),
            grace_secs: decide::DEFAULT_GRACE_SECS,
            now: chrono::Utc::now().timestamp(),
        },
    )
    .await
}
