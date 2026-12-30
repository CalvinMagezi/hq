//! The sweep of work HQ cannot see: every hour it reads the open and just merged pull requests of
//! the owner's repositories and records which task each belongs to
//! (`hq_db::tasks::match_work`). No model call. It never blocks a merge and never changes a
//! task's status, and it keeps ids and numbers only: no title, body or commit message.

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::Value;

use crate::github::{api_list, app::AppClient, edge::allowed_repos, is_valid_repo};

/// Pull requests read per list, newest activity first.
const PER_PAGE: usize = 30;
/// Commits read for one pull request.
const COMMITS: usize = 100;
/// A merge older than this is no longer looked at.
const MERGED_DAYS: i64 = 7;

#[derive(Debug, Clone)]
pub struct PullRequest {
    pub number: i64,
    pub head_sha: String,
    pub branch: String,
    pub body: String,
    pub merged: bool,
}

#[derive(Debug, Clone)]
pub struct Commit {
    pub message: String,
    /// When it was made, as GitHub writes it.
    pub at: String,
}

/// Where pull requests are read from.
#[async_trait]
pub trait Forge: Send + Sync {
    /// The open pull requests and the ones merged this week.
    async fn pulls(&self, repo: &str) -> Result<Vec<PullRequest>>;
    async fn commits(&self, repo: &str, number: i64) -> Result<Vec<Commit>>;
}

/// GitHub, through the owner's `gh` login or HQ's App.
pub struct GitHub;

fn text(v: &Value, pointer: &str) -> String {
    v.pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn pull(v: &Value) -> Option<PullRequest> {
    Some(PullRequest {
        number: v.get("number")?.as_i64()?,
        head_sha: text(v, "/head/sha"),
        branch: text(v, "/head/ref"),
        body: text(v, "/body"),
        merged: !text(v, "/merged_at").is_empty(),
    })
}

fn merged_since(v: &Value, since: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(&text(v, "/merged_at")).is_ok_and(|at| at >= since)
}

#[async_trait]
impl Forge for GitHub {
    async fn pulls(&self, repo: &str) -> Result<Vec<PullRequest>> {
        let list = |state: &str| {
            format!(
                "repos/{repo}/pulls?state={state}&sort=updated&direction=desc&per_page={PER_PAGE}"
            )
        };
        let open = api_list(&list("open")).await?;
        let since = Utc::now() - Duration::days(MERGED_DAYS);
        let closed = api_list(&list("closed")).await?;
        Ok(open
            .iter()
            .chain(closed.iter().filter(|v| merged_since(v, since)))
            .filter_map(pull)
            .collect())
    }

    async fn commits(&self, repo: &str, number: i64) -> Result<Vec<Commit>> {
        let path = format!("repos/{repo}/pulls/{number}/commits?per_page={COMMITS}");
        Ok(api_list(&path)
            .await?
            .iter()
            .map(|v| Commit {
                message: text(v, "/commit/message"),
                at: text(v, "/commit/committer/date"),
            })
            .collect())
    }
}

/// What one pass did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Swept {
    pub matched: usize,
    pub unheld: usize,
    pub unnamed: usize,
    /// Repositories or pull requests that could not be read this time.
    pub failed: usize,
}

impl Swept {
    fn count(&mut self, result: &str) {
        match result {
            "matched" => self.matched += 1,
            "unheld" => self.unheld += 1,
            _ => self.unnamed += 1,
        }
    }
}

/// Looks at one pull request. One already matched and unchanged is not read again; anything else
/// is, since a claim made since the last pass can cover it now.
async fn look(
    db: &Database,
    forge: &dyn Forge,
    repo: &str,
    pr: &PullRequest,
    ttl_secs: i64,
) -> Result<t::OutsidePr> {
    let state = if pr.merged { "merged" } else { "open" };
    let before = db.with_conn(|c| t::outside_pr(c, repo, pr.number))?;
    let new_push = before.as_ref().is_none_or(|b| b.head_sha != pr.head_sha);
    if let Some(b) = &before
        && !new_push
        && b.state == state
        && b.result == t::WorkResult::Matched.as_str()
    {
        db.with_conn(|c| t::save_outside_pr(c, b))?;
        return Ok(b.clone());
    }
    let commits = forge.commits(repo, pr.number).await?;
    let mut texts = vec![pr.body.clone()];
    texts.extend(commits.iter().map(|c| c.message.clone()));
    let clues = t::Clues {
        texts,
        branch: pr.branch.clone(),
        pushed_at: commits
            .iter()
            .map(|c| c.at.clone())
            .max()
            .unwrap_or_default(),
    };
    db.with_conn(|c| {
        let found = t::match_work(c, &clues, ttl_secs)?;
        if new_push
            && !pr.merged
            && let Some(lease) = &found.lease_id
        {
            t::sign_of_life(c, lease, &clues.pushed_at)?;
        }
        let row = t::OutsidePr {
            repo: repo.to_string(),
            number: pr.number,
            head_sha: pr.head_sha.clone(),
            state: state.to_string(),
            task_id: found.task_id,
            result: found.result.as_str().to_string(),
        };
        t::save_outside_pr(c, &row)?;
        Ok(row)
    })
}

/// One pass over `repos`. A repository that cannot be read is skipped and keeps what was known.
pub async fn sweep(
    db: &Database,
    forge: &dyn Forge,
    repos: &[String],
    ttl_secs: i64,
) -> Result<Swept> {
    let mut out = Swept::default();
    for repo in repos.iter().filter(|r| is_valid_repo(r)) {
        let pulls = match forge.pulls(repo).await {
            Ok(pulls) => pulls,
            Err(e) => {
                tracing::debug!(error = %e, "work sweep: a repository could not be read");
                out.failed += 1;
                continue;
            }
        };
        for pr in &pulls {
            match look(db, forge, repo, pr, ttl_secs).await {
                Ok(row) => out.count(&row.result),
                Err(e) => {
                    tracing::debug!(error = %e, "work sweep: a pull request could not be read");
                    out.failed += 1;
                }
            }
        }
        let listed: Vec<i64> = pulls.iter().map(|p| p.number).collect();
        db.with_conn(|c| t::drop_unlisted(c, repo, &listed))?;
    }
    Ok(out)
}

/// The daemon's pass, over the repositories the owner picked for HQ (or `github_write.repos`).
pub async fn run(db: &Database, config: &HqConfig) -> Result<Swept> {
    let repos = allowed_repos(config, &AppClient::standard()?);
    if repos.is_empty() {
        return Ok(Swept::default());
    }
    sweep(db, &GitHub, &repos, config.tasks.lease_ttl_secs as i64).await
}

#[cfg(test)]
mod tests;
