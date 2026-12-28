//! `github_read` action `ci_failure_tail`: what failed in CI, in a few lines.
//!
//! A failed run's log is mostly noise (runner setup, passing steps, timestamps, colour codes), and
//! reading it by hand through the `api` action costs a worker many calls and a full spill. This
//! finds the failed jobs and steps from the jobs list, fetches each failed job's log, and keeps
//! only the failing step's own lines, at most [`MAX_TAIL_LINES`] per job and [`MAX_TOTAL_CHARS`] in
//! all, so the reply never spills. No model takes part: the same log always gives the same tail.

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

use super::{
    COMMAND_TIMEOUT, ENDPOINT, MAX_DIFF_CHARS, MAX_LIMIT, TRUNCATED_MARK, app, app_token, number,
    path_repo, read_json, repo, run_capped,
    runs::{FROM_FORK, any_from_fork},
    step_for_path, text,
};

/// Lines kept for one failed job.
pub(crate) const MAX_TAIL_LINES: usize = 150;
/// A line longer than this is cut, so one minified bundle cannot fill the reply.
const MAX_LINE_CHARS: usize = 300;
/// All tail text in one reply, across jobs.
const MAX_TOTAL_CHARS: usize = 24_000;
/// Failed jobs reported in one reply; the rest are counted in `omitted_jobs`.
const MAX_JOBS: usize = 10;
/// Failed runs whose jobs are read.
const MAX_RUNS: usize = 5;
/// What a job keeps once the total budget is nearly gone.
const MIN_JOB_LINES: usize = 10;

const FAILED: [&str; 2] = ["failure", "timed_out"];
/// Groups the runner writes around every job, passing or not.
const SETUP_GROUPS: [&str; 14] = [
    "Runner Image",
    "Operating System",
    "Runner Image Provisioner",
    "GITHUB_TOKEN Permissions",
    "Secret source",
    "Prepare workflow directory",
    "Prepare all required actions",
    "Getting action download info",
    "Download action repository",
    "Complete job",
    "Set up job",
    "Post job cleanup",
    "Initialize containers",
    "Cleaning up orphan processes",
];

/// Colour and cursor codes, with the character set switches some tools send after a reset.
static ANSI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b[()][A-Z0-9]|[\x0e\x0f]").unwrap());
static STAMP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\u{feff}?\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z ?").unwrap()
});

/// One failed job, as the reply shows it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct JobTail {
    pub name: String,
    pub failed_step: Option<String>,
    pub conclusion: String,
    pub tail_lines: Vec<String>,
    pub truncated: bool,
}

impl JobTail {
    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "failed_step": self.failed_step,
            "conclusion": self.conclusion,
            "tail_lines": self.tail_lines,
            "truncated": self.truncated,
        })
    }
}

/// A log line with the runner's timestamp and colour codes removed.
fn clean_line(raw: &str) -> String {
    let no_cr = raw.trim_end_matches(['\r', '\n']);
    let no_stamp = STAMP.replace(no_cr, "");
    let plain = ANSI.replace_all(&no_stamp, "");
    let mut line = plain.trim_end().to_string();
    if line.chars().count() > MAX_LINE_CHARS {
        line = line.chars().take(MAX_LINE_CHARS).collect::<String>() + " [cut]";
    }
    line
}

fn group_title(line: &str) -> Option<&str> {
    line.strip_prefix("##[group]")
}

fn is_setup_group(title: &str) -> bool {
    SETUP_GROUPS.iter().any(|g| title.starts_with(g))
}

/// The failing step's lines of one job log, and whether older lines were dropped for the cap.
///
/// The section runs from the `##[group]` that opens before the first `##[error]` up to the last
/// `##[error]` line before the next group (the runner's own post steps). With no `##[error]` at
/// all the log's end is kept, minus the runner's setup and cleanup groups.
pub(crate) fn failing_tail(log: &str, max_lines: usize) -> (Vec<String>, bool) {
    let lines: Vec<String> = log.lines().map(clean_line).collect();
    let kept = match failing_section(&lines) {
        Some(section) => lines[section].to_vec(),
        None => without_setup(&lines),
    };
    let kept: Vec<String> = kept
        .into_iter()
        .filter(|l| l != "##[endgroup]" && !l.trim().is_empty())
        .collect();
    let truncated = kept.len() > max_lines;
    let from = kept.len().saturating_sub(max_lines);
    (kept[from..].to_vec(), truncated)
}

/// The failing step's lines, from its opening group to its last `##[error]`.
fn failing_section(lines: &[String]) -> Option<std::ops::RangeInclusive<usize>> {
    let is_error = |l: &String| l.starts_with("##[error]");
    let first = lines.iter().position(is_error)?;
    let start = lines[..first]
        .iter()
        .rposition(|l| group_title(l).is_some())
        .unwrap_or(0);
    let end = lines[first..]
        .iter()
        .position(|l| group_title(l).is_some())
        .map_or(lines.len(), |p| first + p);
    let last_error = lines[first..end]
        .iter()
        .rposition(is_error)
        .map(|p| first + p);
    Some(start..=last_error.unwrap_or(first))
}

/// What a step's name or command says when it checks formatting.
static FORMAT_STEP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bfmt\b|format|gofmt|prettier").unwrap());

/// The failing section of a formatter check's log with every line kept whole, since a diff cut
/// or trimmed no longer applies. `None` when the failed step is not a formatter check.
pub(crate) fn format_section(log: &str, failed_step: Option<&str>) -> Option<String> {
    let lines: Vec<String> = log
        .lines()
        .map(|raw| {
            let no_stamp = STAMP.replace(raw.trim_end_matches('\r'), "");
            ANSI.replace_all(&no_stamp, "").into_owned()
        })
        .collect();
    let section = &lines[failing_section(&lines)?];
    // The step's command is its group: the title and the lines down to the end of the group.
    let command = section
        .iter()
        .take_while(|l| l.as_str() != "##[endgroup]")
        .filter(|l| !l.trim_start().starts_with("env:"));
    let is_check = failed_step.is_some_and(|s| FORMAT_STEP.is_match(s))
        || command.into_iter().any(|l| FORMAT_STEP.is_match(l));
    is_check.then(|| section.join("\n"))
}

/// Every line outside the runner's setup and cleanup groups.
fn without_setup(lines: &[String]) -> Vec<String> {
    let mut in_setup = false;
    let mut out = Vec::new();
    for line in lines {
        if let Some(title) = group_title(line) {
            in_setup = is_setup_group(title);
        } else if line == "##[endgroup]" {
            in_setup = false;
            continue;
        }
        if !in_setup && !line.starts_with("Current runner version") {
            out.push(line.clone());
        }
    }
    out
}

/// The jobs of a run's jobs list that failed, each with its first failed step, paired with
/// the log fetched for it by `log_of`.
pub(crate) fn failed_job_entries(jobs: &Value) -> Vec<(Option<u64>, JobTail)> {
    let list = jobs["jobs"].as_array().cloned().unwrap_or_default();
    list.iter()
        .filter_map(|job| {
            let conclusion = job["conclusion"].as_str()?;
            if !FAILED.contains(&conclusion) {
                return None;
            }
            let failed_step = job["steps"].as_array().and_then(|steps| {
                steps
                    .iter()
                    .find(|s| {
                        s["conclusion"]
                            .as_str()
                            .is_some_and(|c| FAILED.contains(&c))
                    })
                    .and_then(|s| s["name"].as_str().map(str::to_string))
            });
            let tail = JobTail {
                name: job["name"].as_str().unwrap_or("(unnamed job)").to_string(),
                failed_step,
                conclusion: conclusion.to_string(),
                tail_lines: Vec::new(),
                truncated: false,
            };
            Some((job["id"].as_u64(), tail))
        })
        .collect()
}

/// Shrinks the jobs so their tail text fits `MAX_TOTAL_CHARS`, keeping the end of each tail
/// (where the error is). Earlier jobs keep the most; none drops below `MIN_JOB_LINES` lines
/// unless it had fewer.
pub(crate) fn fit_budget(jobs: &mut [JobTail], budget: usize) {
    let mut left = budget;
    for job in jobs.iter_mut() {
        let mut keep = job.tail_lines.len();
        let size = |lines: &[String]| lines.iter().map(|l| l.chars().count() + 1).sum::<usize>();
        while keep > MIN_JOB_LINES.min(job.tail_lines.len())
            && size(&job.tail_lines[job.tail_lines.len() - keep..]) > left
        {
            keep -= 1;
        }
        if keep < job.tail_lines.len() {
            job.tail_lines.drain(..job.tail_lines.len() - keep);
            job.truncated = true;
        }
        left = left.saturating_sub(size(&job.tail_lines));
    }
}

/// The reply for the jobs found.
pub(crate) fn report(repo: &str, commit: Option<&str>, mut jobs: Vec<JobTail>) -> Value {
    let omitted = jobs.len().saturating_sub(MAX_JOBS);
    jobs.truncate(MAX_JOBS);
    fit_budget(&mut jobs, MAX_TOTAL_CHARS);
    let mut reply = json!({
        "repo": repo,
        "jobs": jobs.iter().map(JobTail::to_json).collect::<Vec<_>>(),
    });
    if let Some(sha) = commit {
        reply["commit"] = json!(sha);
    }
    if omitted > 0 {
        reply["omitted_jobs"] = json!(omitted);
    }
    reply
}

fn run_id_arg(args: &Value) -> Result<Option<u64>> {
    match args.get("run_id") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            .map(Some)
            .context("`run_id` must be a number"),
    }
}

/// The PR number: `pr`, or `number` as the other actions name it.
fn pr_arg(args: &Value) -> Result<Option<String>> {
    match args.get("pr") {
        None | Some(Value::Null) => match args.get("number") {
            None | Some(Value::Null) => Ok(None),
            _ => number(args).map(Some),
        },
        Some(_) => number(&json!({ "number": args["pr"] })).map(Some),
    }
}

/// A GET with room for a whole job log, which a normal read would cut at 100,000 characters.
pub(super) async fn read_big(path: &str) -> Result<String> {
    if super::use_gh() {
        let argv = ["api".into(), "--method".into(), "GET".into(), path.into()];
        return run_capped("gh", &argv, COMMAND_TIMEOUT, MAX_DIFF_CHARS).await;
    }
    let app = app::AppClient::standard()?;
    let token = match path_repo(path) {
        Some(repo) => app_token(&app, &repo, step_for_path(path)).await?,
        None => super::connection_token(&app).await?,
    };
    let secret = token.as_ref().map(app::AppToken::secret);
    super::http_get_as(path, "application/vnd.github+json", MAX_DIFF_CHARS, secret).await
}

/// The failed runs to read.
struct FailedRuns {
    commit: Option<String>,
    ids: Vec<u64>,
    /// One of them ran a change from outside the repository.
    from_fork: bool,
}

/// Where the failed runs are: one run, or every run of a commit, a branch or a pull request.
async fn runs_to_read(repo: &str, args: &Value) -> Result<FailedRuns> {
    if let Some(id) = run_id_arg(args)? {
        let run = read_json(&format!("repos/{repo}/actions/runs/{id}")).await?;
        return Ok(FailedRuns {
            commit: None,
            ids: vec![id],
            from_fork: any_from_fork(&[run], repo),
        });
    }
    let sha = match (pr_arg(args)?, text(args, "ref")) {
        (Some(n), _) => {
            let pull = read_json(&format!("repos/{repo}/pulls/{n}")).await?;
            pull["head"]["sha"]
                .as_str()
                .context("GitHub returned no head commit for that pull request")?
                .to_string()
        }
        (None, Some(git_ref)) => {
            if !ENDPOINT.is_match(git_ref) || git_ref.contains("..") {
                bail!("`ref` must be a plain branch, tag or commit");
            }
            let commit = read_json(&format!("repos/{repo}/commits/{git_ref}")).await?;
            commit["sha"]
                .as_str()
                .context("GitHub returned no commit")?
                .to_string()
        }
        (None, None) => bail!("give `run_id`, `pr` or `ref`"),
    };
    let path = format!("repos/{repo}/actions/runs?head_sha={sha}&per_page={MAX_LIMIT}");
    let body = read_json(&path).await?;
    let failed: Vec<Value> = body["workflow_runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| {
            r["conclusion"]
                .as_str()
                .is_some_and(|c| FAILED.contains(&c))
        })
        .take(MAX_RUNS)
        .cloned()
        .collect();
    Ok(FailedRuns {
        commit: Some(sha),
        ids: failed.iter().filter_map(|r| r["id"].as_u64()).collect(),
        from_fork: any_from_fork(&failed, repo),
    })
}

/// The action: failed jobs of the named run, commit, branch or pull request, each cut to the
/// failing step's tail. Passing CI answers an empty `jobs` list.
pub(crate) async fn ci_failure_tail(args: &Value) -> Result<Value> {
    let repo = repo(args)?;
    let failed = runs_to_read(&repo, args).await?;
    let mut jobs = Vec::new();
    for run in failed.ids {
        let listing = read_json(&format!(
            "repos/{repo}/actions/runs/{run}/jobs?per_page={MAX_LIMIT}"
        ))
        .await?;
        for (id, mut tail) in failed_job_entries(&listing) {
            let log = match id {
                Some(id) => read_big(&format!("repos/{repo}/actions/jobs/{id}/logs")).await,
                None => Err(anyhow::anyhow!("the job has no id")),
            };
            match log {
                Ok(log) => {
                    let cut = log.ends_with(TRUNCATED_MARK);
                    let (lines, truncated) = failing_tail(&log, MAX_TAIL_LINES);
                    tail.tail_lines = lines;
                    tail.truncated = truncated || cut;
                }
                Err(e) => tail.tail_lines = vec![format!("(log not readable: {e})")],
            }
            jobs.push(tail);
        }
    }
    let mut reply = report(&repo, failed.commit.as_deref(), jobs);
    if failed.from_fork {
        reply[FROM_FORK] = json!(true);
    }
    Ok(reply)
}

/// What the failed formatter checks of `git_ref` printed, whole. Empty when none failed, and
/// for a run from a fork, whose output is someone else's.
pub(crate) async fn format_report(repo_name: &str, git_ref: &str) -> Result<String> {
    let args = json!({ "repo": repo_name, "ref": git_ref });
    let repo = repo(&args)?;
    let failed = runs_to_read(&repo, &args).await?;
    let mut out = String::new();
    if failed.from_fork {
        return Ok(out);
    }
    for run in failed.ids {
        let listing = read_json(&format!(
            "repos/{repo}/actions/runs/{run}/jobs?per_page={MAX_LIMIT}"
        ))
        .await?;
        for (id, tail) in failed_job_entries(&listing).into_iter().take(MAX_JOBS) {
            let Some(id) = id else { continue };
            let log = read_big(&format!("repos/{repo}/actions/jobs/{id}/logs")).await?;
            if let Some(section) = format_section(&log, tail.failed_step.as_deref()) {
                out.push_str(&section);
                out.push('\n');
            }
        }
    }
    Ok(out)
}

/// The failure tail of a pull request's CI, for the reactive `pr_watch` wake.
pub(crate) async fn tail_for_pr(repo_name: &str, number: u64) -> Result<Value> {
    ci_failure_tail(&json!({ "repo": repo_name, "pr": number })).await
}

/// The names of the jobs that failed on the latest commit of the repository's default branch, by
/// the jobs list only (no logs are read). Empty when that commit's runs passed or are still
/// running. Names only: nothing from a log reaches the caller.
pub(crate) async fn failing_jobs_on_default_branch(repo_name: &str) -> Result<Vec<String>> {
    if !super::is_valid_repo(repo_name) {
        bail!("not a repository I can read");
    }
    let info = read_json(&format!("repos/{repo_name}")).await?;
    let branch = info["default_branch"]
        .as_str()
        .context("GitHub named no default branch")?;
    let failed = runs_to_read(repo_name, &json!({ "repo": repo_name, "ref": branch })).await?;
    let mut names = Vec::new();
    for run in failed.ids {
        let listing = read_json(&format!(
            "repos/{repo_name}/actions/runs/{run}/jobs?per_page={MAX_LIMIT}"
        ))
        .await?;
        names.extend(
            failed_job_entries(&listing)
                .into_iter()
                .map(|(_, t)| t.name),
        );
    }
    Ok(names)
}

/// Runs the failed jobs of every failed run of `sha` again (`rerun-failed-jobs`), and returns how
/// many runs were asked. Uses the local `gh` login only: with none, nothing is re-run and the
/// caller reports it. Bounded by [`MAX_RUNS`].
pub(crate) async fn rerun_failed(repo_name: &str, sha: &str) -> Result<usize> {
    if !super::is_valid_repo(repo_name)
        || sha.is_empty()
        || !sha.chars().all(|c| c.is_ascii_hexdigit())
    {
        bail!("not a repository and commit I can re-run");
    }
    let app = app::AppClient::standard()?;
    let token = super::connection_token(&app).await?;
    if token.is_none() && which::which("gh").is_err() {
        bail!(
            "GitHub is not connected and `gh` is not installed, so CI cannot be re-run from here"
        );
    }
    let path = format!("repos/{repo_name}/actions/runs?head_sha={sha}&per_page={MAX_LIMIT}");
    let body = read_json(&path).await?;
    let ids: Vec<u64> = body["workflow_runs"]
        .as_array()
        .map(|runs| {
            runs.iter()
                .filter(|r| {
                    r["conclusion"]
                        .as_str()
                        .is_some_and(|c| FAILED.contains(&c))
                })
                .filter_map(|r| r["id"].as_u64())
                .take(MAX_RUNS)
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty() {
        bail!("no failed run of that commit was found to re-run");
    }
    for id in &ids {
        let path = format!("repos/{repo_name}/actions/runs/{id}/rerun-failed-jobs");
        match &token {
            Some(token) => post_empty(&path, token).await?,
            None => {
                let argv = ["api".to_string(), "--method".into(), "POST".into(), path];
                run_capped("gh", &argv, COMMAND_TIMEOUT, 2_000).await?;
            }
        }
    }
    Ok(ids.len())
}

/// A POST with no body, as the owner.
async fn post_empty(path: &str, token: &app::AppToken) -> Result<()> {
    let client = super::pinned_client(COMMAND_TIMEOUT)?;
    let status = client
        .post(format!("{}{path}", super::API_HOST_URL))
        .header("Accept", "application/vnd.github+json")
        .header("Content-Length", "0")
        .bearer_auth(token.secret())
        .send()
        .await?
        .status();
    if !status.is_success() {
        bail!("GitHub would not run it again ({})", status.as_u16());
    }
    Ok(())
}

#[cfg(test)]
#[path = "ci_failure_tests.rs"]
mod tests;
