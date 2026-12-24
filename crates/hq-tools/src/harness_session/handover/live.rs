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

    /// Resolves a real git repository folder on `self.host` for an `EdgeToLaptop` handover so we
    /// never pass the synthetic `edge-work/<id>` placeholder to `worktree_add_with`.
    async fn resolve_edge_to_laptop_folder(&self, plan: &StartPlan) -> Result<String> {
        let trimmed = plan.folder.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with("edge-work/")
            && FsPath::new(trimmed).is_absolute()
        {
            return Ok(trimmed.to_string());
        }
        let repo = plan.packet.repo.as_deref().ok_or_else(|| {
            anyhow!(
                "no repository name on the handover packet, so HQ cannot locate a checkout on host '{}'; pass `folder` with the repository folder",
                self.host.name()
            )
        })?;
        let repo_name = repo
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("invalid repository name '{repo}'"))?
            .to_string();
        let host = self.host.clone();
        let work_roots = self.cfg.agent_host.host_run_work_roots.clone();
        let found = agent_host::blocking(move || {
            let mut candidates: Vec<String> = Vec::new();
            if let Ok(ws) = host.workspace()
                && let Some(root) = ws["root"].as_str().map(str::trim).filter(|s| !s.is_empty())
            {
                candidates.push(format!("{}/{repo_name}", root.trim_end_matches('/')));
            }
            if !work_roots.is_empty() {
                if let Some(rp) = host.realpaths(&work_roots) {
                    for p in rp.resolved {
                        let p = p.trim();
                        if !p.is_empty() {
                            candidates.push(format!("{}/{repo_name}", p.trim_end_matches('/')));
                        }
                    }
                }
                for root in &work_roots {
                    let r = root.trim();
                    if FsPath::new(r).is_absolute() {
                        candidates.push(format!("{}/{repo_name}", r.trim_end_matches('/')));
                    }
                }
            }
            candidates.dedup();
            candidates
                .into_iter()
                .find(|c| host.worktree_status(c, None).is_ok())
        })
        .await?;
        found.ok_or_else(|| {
            anyhow!(
                "no local git checkout of {repo} was found on host '{}'; clone {repo} on '{}' or hand over manually with a folder",
                self.host.name(),
                self.host.name()
            )
        })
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
        let branch = status
            .branch
            .clone()
            .or(co.as_ref().and_then(|c| c.branch.clone()));
        let looked = Checkout {
            head_sha: status.head.clone(),
            dirty_files: status.changed as u32,
            ahead: status.ahead.unwrap_or(0),
            pushed: status.ahead.is_some(),
        };
        // This look is also the last one taken while the computer was reachable.
        let repo_folder = co.as_ref().and_then(|c| {
            // Only a session in a worktree has a different folder to come back to.
            c.worktree.as_ref().map(|_| c.folder.clone())
        });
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
            repo_folder,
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
        let skipped = stage_for_wip(&path).await?;
        if !skipped.is_empty() {
            tracing::warn!(files = ?skipped, "handover left secret-looking untracked files out of the safety commit");
        }
        git(
            &path,
            &[
                "commit",
                "--no-verify",
                "--allow-empty",
                "-m",
                "WIP: safety commit before handover",
            ],
        )
        .await?;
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
            other => bail!(
                "publish did not open the pull request ({}): {}",
                other.unwrap_or("no status"),
                reply["message"].as_str().unwrap_or("no reason given")
            ),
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
            crate::harness_session::control::stop_on(
                &db,
                &host,
                &row,
                agent,
                hq_db::harness_sessions_registry::STOP_HANDOVER,
            )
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
        let wanted = if plan.path == decide::Path::EdgeToLaptop {
            self.resolve_edge_to_laptop_folder(plan).await?
        } else {
            plan.folder.clone()
        };
        // The folder the next helper starts in passes the same checks as a `harness_session_spawn`
        // `cwd`: absolute, no home directory, the deny list, the handoff allow list, and never the
        // vault or HQ's own folders.
        let folder = crate::harness_session::require_cwd_in(
            Some(&wanted),
            &self.cfg.agent_host,
            crate::harness_session::CwdBound::Handoff,
        )?;
        crate::harness_session::check_cwd_outside_vault(
            &folder,
            self.host.name(),
            &self.cfg.agent_host.default_host,
            &self.cfg.vault_path,
        )?;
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
                cwd: folder.as_path(),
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

/// File names a safety commit must not sweep up from the untracked set: HQ cannot tell a new
/// source file from a key someone dropped in the folder, so anything that looks like a credential
/// stays where it is.
pub(super) fn looks_secret(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    name == ".env"
        || name.starts_with(".env.")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name.starts_with("id_ecdsa")
        || name.contains("secret")
        || name.contains("credential")
        || name.contains("token")
        || [
            ".pem",
            ".key",
            ".p12",
            ".pfx",
            ".keystore",
            ".kdbx",
            ".npmrc",
            ".netrc",
        ]
        .iter()
        .any(|ext| name.ends_with(ext))
}

/// Stages what the safety commit holds: every change to tracked files, plus untracked files that
/// are not ignored and do not look like credentials. Returns the untracked files it left out.
pub(super) async fn stage_for_wip(dir: &str) -> Result<Vec<String>> {
    git(dir, &["add", "-u"]).await?;
    let untracked = git(dir, &["ls-files", "--others", "--exclude-standard", "-z"]).await?;
    let (mut skipped, mut keep) = (Vec::new(), Vec::new());
    for f in untracked.split('\0').filter(|f| !f.is_empty()) {
        match looks_secret(f) {
            true => skipped.push(f.to_string()),
            false => keep.push(f.to_string()),
        }
    }
    for chunk in keep.chunks(100) {
        let mut args = vec!["add", "--"];
        args.extend(chunk.iter().map(String::as_str));
        git(dir, &args).await?;
    }
    Ok(skipped)
}

fn id_of(reply: &Value) -> Result<String> {
    reply["session_id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| anyhow!("the new session reported no id"))
}

/// Git in the helper's own folder, whose configuration, hooks and filters the helper may have
/// written: run with every program they name turned off (`hq_host::hardened_git`).
async fn git(dir: &str, args: &[&str]) -> Result<String> {
    #[cfg(unix)]
    let mut cmd = hq_host::hardened_git(FsPath::new(dir))
        .map(tokio::process::Command::from)
        .ok_or_else(|| {
            anyhow!("git cannot be run safely in {dir}: its filter settings could not be read")
        })?;
    // No coding-agent host runs there, so no helper wrote the folder.
    #[cfg(not(unix))]
    let mut cmd = {
        let mut cmd = tokio::process::Command::new("git");
        cmd.arg("-C").arg(dir);
        cmd
    };
    let out = cmd
        .args(args)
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
    let cfg = HqConfig::load_cached()?;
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
            target_folder: None,
        },
    )
    .await
}

/// A helper that ran out of quota or lost its sign-in after real work: hand its work to the next
/// lane (the move failover leaves alone, since that one only moves a helper that changed nothing).
/// The same capped, same-error-checked handover as every other automatic one. Once it has moved,
/// the failed lane rests, so routing does not send the next start straight back to it. The result
/// is the engine's report; `handover` is `moved` only when the work now runs on another lane.
pub async fn hand_over_failed_lane(
    db: &Arc<Database>,
    row: &HarnessSessionRow,
    failure: &crate::harness_session::failover::Failure,
) -> Result<Value> {
    let sig = hq_core::approval_key::args_digest(&json!(failure.line.to_lowercase()));
    let report = supervisor_command(
        db,
        &row.id,
        decide::Cause::LaneFailure {
            kind: failure.kind.as_str().into(),
            sig: Some(sig),
        },
    )
    .await?;
    if report.get("handover").and_then(Value::as_str) == Some("moved") {
        crate::harness_session::fallback::cool_down_for(
            db,
            &row.host,
            &row.harness,
            failure.kind,
            failure.words(),
        );
    }
    Ok(report)
}
