//! The GitHub side of the native `hq-edge` harness: its [`Steps`] call HQ's own `github_clone`,
//! `github_write` and `github_read` tools directly from Rust (no model), and its coder loop is the
//! one the host process installed. This sits in `github`, above `harness_session`, so the session
//! code never names GitHub.

use super::{GithubCloneTool, GithubReadTool, GithubWriteTool};
use crate::harness_session::edge::Env;
use crate::harness_session::edge::live::{Backend, Coder, install_backend};
use crate::harness_session::edge::machine::{
    Ci, CoderDone, CoderRun, Limits, Publish, Pushed, Steps,
};
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

pub struct Live {
    coder: Arc<dyn Coder>,
    write_repos: Vec<String>,
    /// Bytes each session's clone downloaded, by workspace, until the machine reads them.
    downloaded: std::sync::Mutex<std::collections::HashMap<String, u64>>,
    /// The commit each session's clone turned out to be, by workspace.
    commits: std::sync::Mutex<std::collections::HashMap<String, String>>,
    /// What each session's last publish did, until the machine reads it.
    pushes: std::sync::Mutex<std::collections::HashMap<String, Pushed>>,
}

impl Live {
    pub fn new(coder: Arc<dyn Coder>, write_repos: Vec<String>) -> Self {
        Self {
            coder,
            write_repos,
            downloaded: Default::default(),
            commits: Default::default(),
            pushes: Default::default(),
        }
    }
}

/// Failed jobs as the text a fix is given: each job, its failed step and the step's own lines.
pub(super) fn tail_text(reply: &Value) -> String {
    let mut out = String::new();
    for job in reply["jobs"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "Job {} failed at step {}:\n",
            job["name"].as_str().unwrap_or("?"),
            job["failed_step"].as_str().unwrap_or("unknown")
        ));
        for line in job["tail_lines"].as_array().into_iter().flatten() {
            out.push_str(line.as_str().unwrap_or_default());
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

#[async_trait]
impl Steps for Live {
    async fn clone_repo(&self, workspace: &str, repo: &str, base: Option<&str>) -> Result<PathBuf> {
        let mut args = json!({ "repo": repo, "refresh": true, "workspace": workspace });
        if let Some(base) = base {
            args["branch"] = json!(base);
        }
        let reply = GithubCloneTool.execute(args).await?;
        if let Some(commit) = reply["commit"].as_str() {
            self.commits
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(workspace.to_string(), commit.to_string());
        }
        let path = reply["path"]
            .as_str()
            .map(PathBuf::from)
            .context("github_clone returned no path")?;
        // A checkout served from disk cost no network; a fresh download is about the size of
        // what it unpacked to (the archive travels compressed, so this is an upper bound).
        let bytes = match reply["cached"].as_bool() {
            Some(true) => 0,
            _ => crate::harness_session::edge::cache::dir_size(&path),
        };
        self.downloaded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(workspace.to_string(), bytes);
        Ok(path)
    }

    fn cloned_commit(&self, workspace: &str) -> Option<String> {
        self.commits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(workspace)
    }

    async fn clone_bytes(&self, workspace: &str) -> u64 {
        self.downloaded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(workspace)
            .unwrap_or(0)
    }

    async fn resume_branch(
        &self,
        checkout: &std::path::Path,
        branch: &str,
        sha: &str,
    ) -> Result<()> {
        // Only a git checkout can fetch another branch; a tarball checkout has no history.
        if !checkout.join(".git").exists() {
            bail!("this checkout has no git history, so it cannot continue an existing branch");
        }
        let dir = checkout.display().to_string();
        let git = |args: &[&str]| {
            let mut argv: Vec<String> = vec!["-C".into(), dir.clone()];
            argv.extend(args.iter().map(|a| a.to_string()));
            argv
        };
        let timeout = std::time::Duration::from_secs(120);
        super::run(
            "git",
            &git(&["fetch", "--depth", "50", "origin", branch]),
            timeout,
        )
        .await?;
        super::run("git", &git(&["checkout", "-B", branch, sha]), timeout).await?;
        Ok(())
    }

    fn models(&self) -> Vec<String> {
        self.coder.models()
    }

    async fn code(&self, run: CoderRun) -> Result<CoderDone> {
        self.coder.run(run).await
    }

    async fn preview(
        &self,
        workspace: &str,
        repo: &str,
    ) -> Result<Option<crate::harness_session::edge::scope::DiffStats>> {
        super::preview::diff_stats(workspace, repo).await.map(Some)
    }

    async fn publish(&self, p: Publish<'_>) -> Result<String> {
        let reply = GithubWriteTool::new(self.write_repos.clone())
            .execute(json!({
                "repo": p.repo, "branch": p.branch, "message": p.message,
                "title": p.title, "body": p.body, "workspace": p.workspace,
            }))
            .await?;
        let mut touched = Vec::new();
        for key in ["written", "deleted"] {
            for path in reply[key].as_array().into_iter().flatten() {
                if let Some(s) = path.as_str() {
                    touched.push(s.to_string());
                }
            }
        }
        crate::harness_session::edge::logs::record_files_touched(p.workspace, &touched);
        let count = |key: &str| reply[key].as_u64().unwrap_or(0);
        self.pushes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                p.workspace.to_string(),
                Pushed {
                    commit: reply["commit"].as_str().map(str::to_string),
                    parsed: count("syntax_parsed"),
                    changed: count("changed_count"),
                },
            );
        match reply["pull_request"].as_str() {
            Some(url) => Ok(url.to_string()),
            None => bail!("github_write opened no pull request"),
        }
    }

    fn pushed(&self, workspace: &str) -> Option<Pushed> {
        self.pushes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(workspace)
    }

    async fn format_report(&self, repo: &str, branch: &str) -> Result<String> {
        super::ci_failure::format_report(repo, branch).await
    }

    async fn ci(&self, repo: &str, branch: &str) -> Result<Ci> {
        let reply = GithubReadTool
            .execute(json!({ "action": "wait_ci", "repo": repo, "ref": branch }))
            .await?;
        Ok(match reply["ci"].as_str() {
            Some("passed") => Ci::Passed,
            Some("failed") => Ci::Failed,
            Some("none") => Ci::None,
            _ => Ci::Running,
        })
    }

    async fn ci_tail(&self, repo: &str, branch: &str) -> Result<String> {
        let reply = GithubReadTool
            .execute(json!({ "action": "ci_failure_tail", "repo": repo, "ref": branch }))
            .await?;
        let text = tail_text(&reply);
        if text.is_empty() {
            bail!("CI failed but no failed job could be read");
        }
        Ok(text)
    }
}

/// The repositories `hq-edge` may work in. With an App: those the person picked on GitHub (the
/// installation is the allowlist; `github_write.repos` is for running without one). A connection
/// that stopped working allows none, rather than falling back to the config list. Without an App:
/// the config list.
pub fn allowed_repos(
    config: &hq_core::config::HqConfig,
    app: &super::app::AppClient,
) -> Vec<String> {
    use super::app::{Standing, standing};
    let narrow = &config.github_write.repos;
    let Some(record) = app.store().load() else {
        return narrow.clone();
    };
    if standing(Some(&record)) != Standing::Connected {
        return Vec::new();
    }
    app.repositories()
        .into_iter()
        .filter(|r| r.picked())
        .map(|r| r.repo)
        .collect()
}

struct GithubBackend {
    coder: Arc<dyn Coder>,
}

impl Backend for GithubBackend {
    fn env(&self) -> Result<Env> {
        let cfg = hq_core::config::HqConfig::load_cached()?;
        let app = super::app::AppClient::standard()?;
        Ok(Env {
            steps: Arc::new(Live::new(
                self.coder.clone(),
                cfg.github_write.repos.clone(),
            )),
            allowed_repos: allowed_repos(&cfg, &app),
            limits: Limits::default(),
        })
    }
}

/// Makes `harness: "hq-edge"` startable in this process, with `coder` as its editing loop.
pub fn install(coder: Arc<dyn Coder>) {
    crate::harness_session::edge::live::install_coder(coder.clone());
    install_backend(Arc::new(GithubBackend { coder }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_failing_tail_reads_as_each_job_its_step_and_its_own_lines() {
        let reply = json!({ "repo": "o/r", "jobs": [
            { "name": "build", "failed_step": "cargo test", "conclusion": "failure",
              "tail_lines": ["error[E0425]: cannot find value `x`", "  --> src/lib.rs:3"], "truncated": false },
            { "name": "lint", "failed_step": null, "conclusion": "failure",
              "tail_lines": ["Diff in src/lib.rs"], "truncated": false } ] });
        assert_eq!(
            tail_text(&reply),
            "Job build failed at step cargo test:\nerror[E0425]: cannot find value `x`\n  --> src/lib.rs:3\n\nJob lint failed at step unknown:\nDiff in src/lib.rs\n\n"
        );
        assert_eq!(tail_text(&json!({ "jobs": [] })), "");
    }
}
