//! Publishing a helper's committed work: the host pushes the branch and opens the pull request
//! with its own login, so the sandboxed agent never holds a credential. Everything is checked
//! mechanically first and a refusal says exactly why. Never merges, approves, deletes a ref or
//! pushes a tag, and never forces except for one case the owner allowed: a rebased `hq/*` branch
//! HQ pushed itself, replaced only while the remote branch is still at the exact commit named in
//! [`Request::replace`] (`--force-with-lease` pinned to that commit). The pull request is opened by `gh` run from a folder that is not the
//! agent's repository, so nothing the agent wrote into that repository's configuration runs.

mod private;
pub use private::check_outgoing;

use crate::worktree::{WORKTREES_DIR, WorktreeError, check_ours, current_branch, git};
use hq_core::private_words::PrivateWords;
use hq_core::publish_check::{
    MAX_BODY_CHARS, MAX_TITLE_CHARS, MAX_WORKFLOW_DIFF_BYTES, MAX_WORKFLOW_FILES, check_branch,
    env_secrets, holds_secret, is_protected_branch, is_workflow_file, refused_path,
    repo_slug_of_url,
};
use serde::Serialize;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const REMOTE: &str = "origin";
const MODE_SUBMODULE: &str = "160000";
const MODE_SYMLINK: &str = "120000";
const STATUS_DELETED: &str = "D";
/// Fallback default branches when the remote's HEAD was never recorded locally.
const COMMON_DEFAULTS: [&str; 2] = ["main", "master"];
/// Blobs a push may carry in total across its commits, so a check always finishes.
const MAX_HISTORY_BLOBS: usize = 5000;

/// What to publish, and the caps it must stay under.
pub struct Request<'a> {
    pub path: &'a Path,
    pub branch: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    /// The repository the caller expects `origin` to be. Required unless `check_only`.
    pub repo_slug: Option<&'a str>,
    /// Run every check and report, push nothing.
    pub check_only: bool,
    pub max_files: usize,
    pub max_bytes: u64,
    /// Replace a branch HQ pushed before with its rebased self: the commit the remote branch must
    /// still be at. Only an `hq/*` branch, only after a rebase onto the current base.
    pub replace: Option<&'a str>,
    /// The commit the caller reviewed and approved: the push is refused if the branch is anywhere else.
    pub expect_head: Option<&'a str>,
    /// The merge base the caller reviewed against: the push is refused if the branch now forks
    /// from the base anywhere else, since the change the reviewer read would differ.
    pub expect_merge_base: Option<&'a str>,
    /// Compute the facts a pre-PR review reads (size, paths, the patch); off, the report has none.
    pub review: bool,
    /// Carry GitHub workflow files: reported with their patch, and pushed only at `expect_head`.
    /// The hub sets it for a change the owner reads on a card first.
    pub workflows: bool,
}

/// One changed workflow file and its whole patch, for the owner to read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkflowChange {
    pub path: String,
    pub diff: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub repo: String,
    pub branch: String,
    pub base: String,
    pub files: usize,
    pub bytes: u64,
    pub commits: u32,
    /// The pull request, once opened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The pull request already existed for this branch.
    pub existing: bool,
    /// The commit the checks ran on, which a review of this branch is keyed by.
    pub head: String,
    /// The commit the branch forks from the base at, so a review names the exact change it read.
    pub merge_base: String,
    /// Lines added and removed across the whole change.
    pub lines: u32,
    /// Every changed line is a comment or blank, or every changed file is documentation.
    pub docs_or_comments_only: bool,
    /// The changed paths, as git lists them.
    pub paths: Vec<String>,
    /// The unified diff, only when it is small enough to read in one message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    /// The workflow files the branch changes, only when the request carries them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub workflows: Vec<WorkflowChange>,
}

struct Change {
    status: String,
    mode: String,
    /// The version before, all zeros for a new file.
    old_sha: String,
    sha: String,
    path: String,
}

fn refuse<T>(why: impl Into<String>) -> Result<T, WorktreeError> {
    Err(WorktreeError::Refused(why.into()))
}

/// [`publish_with`] with the host's own `gh` and the owner's private words.
pub fn publish(root: &Path, req: &Request) -> Result<Report, WorktreeError> {
    let gh = hq_sandbox::trusted_program("gh");
    publish_with(root, req, gh.as_deref(), PrivateWords::load())
}

pub fn publish_with(
    root: &Path,
    req: &Request,
    gh: Option<&Path>,
    words: Result<PrivateWords, String>,
) -> Result<Report, WorktreeError> {
    check_text(req)?;
    if req.workflows && !req.check_only && req.expect_head.is_none() {
        return refuse("workflow files are pushed only at the commit the owner approved");
    }
    let holder = root.join(WORKTREES_DIR).canonicalize()?;
    let path = req.path.canonicalize()?;
    check_ours(&holder, &path)?;
    check_branch(req.branch).map_err(|e| WorktreeError::Refused(e.into()))?;
    if current_branch(&path).as_deref() != Some(req.branch) {
        return refuse(format!(
            "the worktree is not on branch {}; publish the branch it has checked out",
            req.branch
        ));
    }
    let (url, slug) = origin(&path, req)?;
    let default = default_branch(&path)?;
    if is_protected_branch(req.branch, Some(&default)) {
        return refuse(format!(
            "{} is a protected branch; work on a branch of its own",
            req.branch
        ));
    }
    if !git(&path, &["status", "--porcelain"])?.is_empty() {
        return refuse("there are uncommitted changes; commit them first");
    }
    let base = format!("{REMOTE}/{default}");
    let head = git(&path, &["rev-parse", "HEAD"])?;
    let base_tip = git(&path, &["rev-parse", "--verify", &base])?;
    if let Some(old) = req.replace {
        check_replace(&path, req.branch, old, &base_tip, &head)?;
    }
    if let Some(want) = req.expect_head
        && !head.eq_ignore_ascii_case(want)
    {
        return refuse(format!(
            "the branch is at {head}, not the reviewed commit {want}; publish again so the new commit is reviewed"
        ));
    }
    let merge_base = git(&path, &["merge-base", &base_tip, &head])
        .map_err(|_| WorktreeError::Refused(format!("{base} and this branch share no history")))?;
    if let Some(want) = req.expect_merge_base
        && !merge_base.eq_ignore_ascii_case(want)
    {
        return refuse(format!(
            "the branch now forks from {base} at {merge_base}, not the reviewed {want}; publish again so the change is reviewed again"
        ));
    }
    let commits = commits_ahead(&path, &base_tip, &head, &base)?;
    let changes = changes_since(&path, &merge_base, &head)?;
    let bytes = check_changes(&path, &changes, req)?;
    check_history(&path, &base_tip, &head, &changes, req)?;
    let workflows = if req.workflows {
        workflow_changes(&path, &changes, &merge_base, &head)?
    } else {
        Vec::new()
    };
    let sent = repo_commits(&path, &[&format!("{base_tip}..{head}")])?;
    let texts = [
        ("the title", req.title),
        ("the description", req.body),
        ("the branch name", req.branch),
    ];
    private::check(&path, &sent, &slug, &texts, gh, words)?;
    // Only a pre-PR review reads these facts; with the gate off the host does no more than before.
    let review = if req.review {
        facts_of(&path, &changes, &merge_base, &head)?
    } else {
        Report::default()
    };
    let mut report = Report {
        repo: slug.clone(),
        branch: req.branch.into(),
        base: default.clone(),
        files: changes.len(),
        bytes,
        commits,
        url: None,
        existing: false,
        head: head.clone(),
        merge_base,
        paths: changes.iter().map(|c| c.path.clone()).collect(),
        workflows,
        ..review
    };
    if req.check_only {
        return Ok(report);
    }
    push(&path, &url, &head, req.branch, req.replace)?;
    let (url, existing) = open_pr(gh, root, &slug, &default, req)?;
    report.url = Some(url);
    report.existing = existing;
    Ok(report)
}

/// What must hold before a branch may replace the one HQ pushed: the owner's one allowed force.
/// The name is an `hq/*` one, the commit it replaces is a full commit id, the branch really moved,
/// and it was rebased: the base's tip is part of its history.
fn check_replace(
    path: &Path,
    branch: &str,
    old: &str,
    base: &str,
    head: &str,
) -> Result<(), WorktreeError> {
    if !branch.starts_with("hq/") {
        return refuse("only an hq/* branch can replace the one HQ pushed");
    }
    if !matches!(old.len(), 40 | 64) || !old.chars().all(|c| c.is_ascii_hexdigit()) {
        return refuse("the commit to replace must be a full commit id");
    }
    if head.eq_ignore_ascii_case(old) {
        return refuse("the branch is where HQ pushed it; there is nothing to replace");
    }
    if git(path, &["merge-base", "--is-ancestor", base, head]).is_err() {
        return refuse(format!(
            "the branch is not rebased onto {base}; fetch it and rebase first"
        ));
    }
    Ok(())
}

/// Added and removed lines, and those that are more than comment or blank. Only lines inside a
/// hunk count, so a `--- a/f` header is skipped but a removed line that reads `-- note` is not.
fn count_changed_lines(diff: &str) -> (u32, u32) {
    let (mut lines, mut code_lines) = (0u32, 0u32);
    let mut in_hunk = false;
    for l in diff.lines() {
        if l.starts_with("diff --git ") {
            in_hunk = false;
        } else if l.starts_with("@@") {
            in_hunk = true;
        }
        if !in_hunk {
            continue;
        }
        let body = match (l.strip_prefix('+'), l.strip_prefix('-')) {
            (Some(b), _) | (_, Some(b)) => b,
            _ => continue,
        };
        lines += 1;
        if !is_comment_or_blank(body) {
            code_lines += 1;
        }
    }
    (lines, code_lines)
}

/// What a reviewer's risk sort needs: size, whether the change is only prose, and a small diff.
fn facts_of(
    path: &Path,
    changes: &[Change],
    fork: &str,
    head: &str,
) -> Result<Report, WorktreeError> {
    let diff = git(
        path,
        &[
            "diff",
            "-U0",
            "--no-renames",
            "--no-textconv",
            "--no-ext-diff",
            fork,
            head,
        ],
    )?;
    let (lines, code_lines) = count_changed_lines(&diff);
    let diff = withhold_removed_secrets(&diff);
    let all_docs = changes
        .iter()
        .all(|c| hq_core::publish_check::is_doc_path(&c.path));
    // `-U0` shows nothing for a binary file or a bare mode change, so a diff that names fewer
    // files than changed, or says a file is binary, is not the whole change.
    let named = diff
        .lines()
        .filter(|l| l.starts_with("diff --git "))
        .count();
    let whole = named == changes.len()
        && !diff
            .lines()
            .any(|l| l.starts_with("Binary files ") || l.starts_with("GIT binary patch"))
        && !diff
            .lines()
            .any(|l| l.starts_with("old mode ") || l.starts_with("new mode "));
    // A binary or mode change shows in the patch as a line saying so, so the patch is sent as
    // long as it names every file and fits.
    let sendable = named == changes.len() && diff.len() <= MAX_REVIEW_DIFF_BYTES;
    Ok(Report {
        repo: String::new(),
        branch: String::new(),
        base: String::new(),
        files: 0,
        bytes: 0,
        commits: 0,
        url: None,
        existing: false,
        head: String::new(),
        merge_base: String::new(),
        lines,
        docs_or_comments_only: all_docs || (whole && code_lines == 0),
        paths: Vec::new(),
        diff: sendable.then_some(diff),
        workflows: Vec::new(),
    })
}

/// The patch with every removed line that holds a credential replaced by a marker. The push scan
/// reads only the blobs that are being added, so a secret a change deletes would otherwise reach
/// the advisor and the reviewers in the patch.
fn withhold_removed_secrets(diff: &str) -> String {
    let secrets = env_secrets();
    let mut out = String::with_capacity(diff.len());
    // Only inside a hunk is a leading `-` a removed line: there one that reads `-- note` shows as
    // `--- note`, the same as a file header.
    let mut in_hunk = false;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            in_hunk = false;
        } else if line.starts_with("@@") {
            in_hunk = true;
        }
        match line
            .strip_prefix("@@")
            .and_then(|rest| rest.split_once("@@"))
        {
            // The text after a hunk header is a line of the old file.
            Some((range, heading)) if holds_secret(heading, &secrets) => {
                out.push_str(&format!("@@{range}@@"));
            }
            _ if in_hunk && line.starts_with('-') && holds_secret(line, &secrets) => {
                out.push_str("-[a removed line that looks like a credential, withheld]");
            }
            _ => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

const MAX_REVIEW_DIFF_BYTES: usize = 24 * 1024;
/// Only openers that cannot start code: `#[derive]`, `*ptr` and `--x` are not here.
const COMMENT_PREFIXES: [&str; 7] = ["//", "# ", "/*", "* ", "*/", "-- ", "<!--"];

fn is_comment_or_blank(line: &str) -> bool {
    let t = line.trim();
    // Code after a closing `*/` makes the line code, not a comment.
    if t.rfind("*/").is_some_and(|i| !t[i + 2..].trim().is_empty()) {
        return false;
    }
    t.is_empty() || t == "#" || COMMENT_PREFIXES.iter().any(|p| t.starts_with(p))
}

fn check_text(req: &Request) -> Result<(), WorktreeError> {
    if req.title.trim().is_empty() && !req.check_only {
        return refuse("a title is required");
    }
    if req.title.chars().count() > MAX_TITLE_CHARS || req.body.chars().count() > MAX_BODY_CHARS {
        return refuse(format!(
            "the title may be {MAX_TITLE_CHARS} characters and the body {MAX_BODY_CHARS}"
        ));
    }
    let secrets = env_secrets();
    for (name, text) in [
        ("title", req.title),
        ("body", req.body),
        ("branch", req.branch),
    ] {
        if holds_secret(text, &secrets) {
            return refuse(format!("`{name}` holds something shaped like a credential"));
        }
    }
    Ok(())
}

/// `owner/name` of `origin`, which must be `expected` when the caller named one, and which no
/// repository setting may redirect a push away from.
fn origin(path: &Path, req: &Request) -> Result<(String, String), WorktreeError> {
    match crate::host_git::push_redirects(path) {
        Some(keys) if keys.is_empty() => {}
        Some(keys) => {
            return refuse(format!(
                "the repository's own configuration redirects pushes ({}); remove it",
                keys.join(", ")
            ));
        }
        None => return refuse("git could not read the repository's configuration"),
    }
    let url = git(
        path,
        &["config", "--get-all", &format!("remote.{REMOTE}.url")],
    )
    .map_err(|_| WorktreeError::Refused(format!("the repository has no remote named {REMOTE}")))?;
    // Git pushes to every address a remote lists.
    if url.lines().count() != 1 {
        return refuse(format!(
            "{REMOTE} has more than one address; leave one, so it is clear where a push goes"
        ));
    }
    let Some(slug) = repo_slug_of_url(&url) else {
        return refuse("the remote's address does not name an owner and repository");
    };
    match req.repo_slug {
        Some(want) if !want.eq_ignore_ascii_case(&slug) => {
            refuse(format!("origin is {slug}, not {want}"))
        }
        None if !req.check_only => refuse("repo_slug is required"),
        _ => Ok((url, slug)),
    }
}

fn default_branch(path: &Path) -> Result<String, WorktreeError> {
    let prefix = format!("{REMOTE}/");
    if let Ok(head) = git(
        path,
        &[
            "symbolic-ref",
            "--short",
            "-q",
            &format!("refs/remotes/{REMOTE}/HEAD"),
        ],
    ) && let Some(name) = head.strip_prefix(&prefix)
    {
        return Ok(name.to_string());
    }
    for name in COMMON_DEFAULTS {
        if git(
            path,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/remotes/{REMOTE}/{name}"),
            ],
        )
        .is_ok()
        {
            return Ok(name.to_string());
        }
    }
    refuse(
        "cannot tell the repository's default branch; fetch it first (git remote set-head origin -a)",
    )
}

fn commits_ahead(
    path: &Path,
    base: &str,
    head: &str,
    base_name: &str,
) -> Result<u32, WorktreeError> {
    let n = git(path, &["rev-list", "--count", &format!("{base}..{head}")])?;
    match n.parse::<u32>() {
        Ok(0) => refuse(format!(
            "no commits ahead of {base_name}; nothing to publish"
        )),
        Ok(n) => Ok(n),
        Err(_) => refuse("could not count the commits ahead of the base"),
    }
}

/// The files changed from where this branch left the base, as git's raw diff lists them.
fn changes_since(path: &Path, fork: &str, head: &str) -> Result<Vec<Change>, WorktreeError> {
    let raw = git(
        path,
        &[
            "diff",
            "--raw",
            "-z",
            "--no-renames",
            "--no-textconv",
            "--no-ext-diff",
            fork,
            head,
        ],
    )?;
    parse_raw(&raw)
}

/// Git's raw diff output (`-z`) as a list of changes. A merge's entry starts with one colon for
/// each parent and lists that many old modes and versions; the first parent's is kept.
fn parse_raw(raw: &str) -> Result<Vec<Change>, WorktreeError> {
    let mut tokens = raw.split('\0').filter(|t| !t.is_empty());
    let mut out = Vec::new();
    while let Some(meta) = tokens.next() {
        let Some(file) = tokens.next() else { break };
        let parents = meta.len() - meta.trim_start_matches(':').len();
        let fields: Vec<&str> = meta[parents..].split_whitespace().collect();
        if parents == 0 || fields.len() != 2 * parents + 3 {
            return refuse("could not read the list of changed files");
        }
        let (mode, old_sha) = (fields[parents], fields[parents + 1]);
        let (sha, status) = (fields[2 * parents + 1], fields[2 * parents + 2]);
        out.push(Change {
            status: status.chars().take(1).collect(),
            mode: mode.into(),
            old_sha: old_sha.into(),
            sha: sha.into(),
            path: file.into(),
        });
    }
    Ok(out)
}

/// Refuses on the first path, size, count or content that must not be pushed. Returns the bytes
/// the changes add up to.
fn check_changes(path: &Path, changes: &[Change], req: &Request) -> Result<u64, WorktreeError> {
    if changes.is_empty() {
        return refuse("the branch changes no files compared with its base");
    }
    if changes.len() > req.max_files {
        return refuse(format!(
            "{} files changed, more than the {} one publish may carry; publish smaller pieces",
            changes.len(),
            req.max_files
        ));
    }
    for c in changes {
        if let Some(why) = refused_path(&c.path)
            && !(req.workflows && is_workflow_file(&c.path))
        {
            return refuse(format!("{} is never published: {why}", c.path));
        }
        if c.mode == MODE_SUBMODULE {
            return refuse(format!(
                "{} is a submodule pointer; HQ does not publish those",
                c.path
            ));
        }
    }
    let secrets = env_secrets();
    let mut total = 0u64;
    for c in changes.iter().filter(|c| c.status != STATUS_DELETED) {
        let size = blob_size(path, &c.sha)?;
        if size > req.max_bytes {
            return refuse(format!(
                "{} is {size} bytes, over the {} byte limit",
                c.path, req.max_bytes
            ));
        }
        total += size;
        if holds_secret(&blob_text(path, &c.sha)?, &secrets) {
            return refuse(format!(
                "{} holds something shaped like a credential",
                c.path
            ));
        }
    }
    Ok(total)
}

/// The whole patch of each changed workflow file, or a refusal when it cannot be shown whole.
fn workflow_changes(
    path: &Path,
    changes: &[Change],
    fork: &str,
    head: &str,
) -> Result<Vec<WorkflowChange>, WorktreeError> {
    let touched: Vec<&Change> = changes
        .iter()
        .filter(|c| is_workflow_file(&c.path))
        .collect();
    if touched.len() > MAX_WORKFLOW_FILES {
        return refuse(format!(
            "more than {MAX_WORKFLOW_FILES} workflow files changed; publish them in smaller pieces"
        ));
    }
    let mut total = 0usize;
    let mut out = Vec::with_capacity(touched.len());
    for c in touched {
        if c.mode == MODE_SYMLINK {
            return refuse(format!("{} is a link; a workflow must be a file", c.path));
        }
        let spec = format!(":(literal){}", c.path);
        // `--text`: an attribute must not turn the patch into "binary files differ".
        let diff = git(
            path,
            &[
                "diff",
                "-U5",
                "--text",
                "--no-color",
                "--no-renames",
                "--no-textconv",
                "--no-ext-diff",
                fork,
                head,
                "--",
                &spec,
            ],
        )?;
        total += diff.len();
        if diff.is_empty() || diff.contains('\0') || total > MAX_WORKFLOW_DIFF_BYTES {
            return refuse(format!(
                "the workflow change is too large to show whole on a card ({MAX_WORKFLOW_DIFF_BYTES} bytes at most); make it smaller"
            ));
        }
        out.push(WorkflowChange {
            path: c.path.clone(),
            diff,
        });
    }
    Ok(out)
}

/// Every file version in every commit a push would carry, whatever the final diff shows: a
/// credential added in one commit and removed in the next is still in the history that goes up, and
/// so is every commit message (a squash merge copies those to the default branch).
fn check_history(
    path: &Path,
    base: &str,
    head: &str,
    changes: &[Change],
    req: &Request,
) -> Result<(), WorktreeError> {
    let range = format!("{base}..{head}");
    if git(path, &["rev-list", "--merges", "--count", &range])? != "0" {
        return refuse("the branch holds a merge commit; rebase it onto the base first");
    }
    let secrets = env_secrets();
    let mut seen = 0usize;
    for commit in &repo_commits(path, &[&range])? {
        if holds_secret(&git(path, &["log", "-1", "--format=%B", commit])?, &secrets) {
            return refuse(format!(
                "the message of commit {} holds something shaped like a credential; reword it",
                commit.get(..10).unwrap_or(commit)
            ));
        }
        for c in changes_in(path, commit)?
            .iter()
            .filter(|c| c.status != STATUS_DELETED)
        {
            seen += 1;
            if seen > MAX_HISTORY_BLOBS {
                return refuse("the commits carry too many files to check; publish smaller pieces");
            }
            // A workflow file may be carried only when it is in the change the owner reads.
            let carried = req.workflows
                && is_workflow_file(&c.path)
                && changes.iter().any(|f| f.path == c.path);
            if let Some(why) = refused_path(&c.path)
                && !carried
            {
                return refuse(format!(
                    "{} is in the history and is never published: {why}",
                    c.path
                ));
            }
            if blob_size(path, &c.sha)? > req.max_bytes {
                return refuse(format!(
                    "{} is over the {} byte limit in the history",
                    c.path, req.max_bytes
                ));
            }
            if holds_secret(&blob_text(path, &c.sha)?, &secrets) {
                return refuse(format!(
                    "{} held something shaped like a credential in an earlier commit; squash the history",
                    c.path
                ));
            }
        }
    }
    Ok(())
}

/// The commits a push would carry, newest first.
fn repo_commits(path: &Path, range: &[&str]) -> Result<Vec<String>, WorktreeError> {
    let list = git(path, &[&["rev-list"], range].concat())?;
    Ok(list.lines().map(str::to_string).collect())
}

/// The files one commit changed; for a merge, those that are as neither side had them.
fn changes_in(path: &Path, commit: &str) -> Result<Vec<Change>, WorktreeError> {
    let raw = git(
        path,
        &[
            "diff-tree",
            "--root",
            "-r",
            "-c",
            "--raw",
            "-z",
            "--no-abbrev",
            "--no-renames",
            "--no-textconv",
            "--no-commit-id",
            commit,
        ],
    )?;
    parse_raw(&raw)
}

fn blob_size(path: &Path, sha: &str) -> Result<u64, WorktreeError> {
    git(path, &["cat-file", "-s", sha])?
        .parse()
        .map_err(|_| WorktreeError::Git("could not size a changed file".into()))
}

/// The blob as text, without any filter running on it.
fn blob_text(path: &Path, sha: &str) -> Result<String, WorktreeError> {
    git(path, &["cat-file", "blob", sha])
}

/// Pushes the commit that was checked, not whatever `HEAD` is by now: the agent keeps running.
/// No tags, no deletion, and forced only with `replace`: then git refuses unless the remote branch
/// is still exactly at that commit, so nobody's later commits are overwritten.
/// Pushes `head` to the address that was checked, not to the remote's name: the name could be given
/// another address in between.
fn push(
    path: &Path,
    url: &str,
    head: &str,
    branch: &str,
    replace: Option<&str>,
) -> Result<(), WorktreeError> {
    let Some(mut cmd) = crate::host_git::for_push(path) else {
        return refuse("the repository's own configuration names a program a push would run");
    };
    let refspec = format!("{head}:refs/heads/{branch}");
    cmd.args(["push", "--no-follow-tags", "--no-verify"]);
    if let Some(old) = replace {
        cmd.arg(format!("--force-with-lease=refs/heads/{branch}:{old}"));
    }
    let out = cmd
        .args(["--", url, &refspec])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| WorktreeError::Step("push_failed", format!("git could not run: {e}")))?;
    if out.status.success() {
        // What git does by itself when it is given the remote's name.
        let tracking = format!("refs/remotes/{REMOTE}/{branch}");
        let _ = git(path, &["update-ref", &tracking, head]);
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let line = err
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("git push failed");
    Err(WorktreeError::Step("push_failed", line.trim().to_string()))
}

/// Opens the pull request, or finds the one already open for the branch.
fn open_pr(
    gh: Option<&Path>,
    root: &Path,
    slug: &str,
    base: &str,
    req: &Request,
) -> Result<(String, bool), WorktreeError> {
    let Some(gh) = gh else {
        return Err(WorktreeError::Step(
            "gh_missing",
            "the GitHub CLI (gh) is not installed on the host".into(),
        ));
    };
    let gh_cmd = || {
        let mut cmd = Command::new(gh);
        cmd.current_dir(root)
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null());
        cmd
    };
    let auth = gh_cmd().args(["auth", "status"]).output();
    if !auth.is_ok_and(|o| o.status.success()) {
        return Err(WorktreeError::Step(
            "gh_not_logged_in",
            "the host's gh is not logged in".into(),
        ));
    }
    let mut cmd = gh_cmd();
    cmd.args([
        "pr", "create", "--repo", slug, "--base", base, "--head", req.branch,
    ])
    .args(["--title", req.title, "--body-file", "-"])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| WorktreeError::Step("gh_failed", format!("gh could not run: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(req.body.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| WorktreeError::Step("gh_failed", e.to_string()))?;
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    if out.status.success() {
        return pr_url(&stdout).map(|u| (u, false)).ok_or_else(|| {
            WorktreeError::Step("gh_failed", "gh printed no pull request address".into())
        });
    }
    // gh names the open pull request when the branch already has one.
    match stderr
        .contains("already exists")
        .then(|| pr_url(&stderr))
        .flatten()
    {
        Some(url) => Ok((url, true)),
        None => Err(WorktreeError::Step("gh_failed", last_line(&stderr))),
    }
}

fn pr_url(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|w| w.starts_with("https://") || w.starts_with("http://"))
        .map(str::to_string)
}

fn last_line(text: &str) -> String {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("gh failed")
        .to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_lines_that_look_like_file_headers() {
        let diff =
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n--- old\n+++ new\n-- sql\n+x\n";
        assert_eq!(super::count_changed_lines(diff), (4, 3));
        let two = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/c b/c\n--- a/c\n+++ b/c\n@@ -1 +1 @@\n-c\n+d\n";
        assert_eq!(super::count_changed_lines(two), (4, 4));
    }

    use super::*;
    use crate::worktree::{Base, add};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    const PR_URL: &str = "https://example.com/acme/widgets/pull/7";
    const MAX_FILES: usize = 20;
    const MAX_BYTES: u64 = 4096;

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        origin: PathBuf,
        worktree: PathBuf,
        gh: PathBuf,
        gh_dir: PathBuf,
    }

    /// A bare `acme/widgets.git` as origin, a clone with `main` pushed, and a worktree of it on
    /// `feat/x`. The stub `gh` logs its stdin and prints a pull request address.
    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let origin = tmp.path().join("acme").join("widgets.git");
        fs::create_dir_all(&origin).unwrap();
        run(&origin, &["init", "-q", "--bare", "-b", "main"]);
        let work = tmp.path().join("work");
        run(
            tmp.path(),
            &["clone", "-q", origin.to_str().unwrap(), "work"],
        );
        run(&work, &["checkout", "-q", "-b", "main"]);
        fs::write(work.join("README.md"), "hello\n").unwrap();
        run(&work, &["add", "-A"]);
        run(&work, &["commit", "-q", "-m", "first"]);
        run(&work, &["push", "-q", "origin", "main"]);
        run(&work, &["remote", "set-head", "origin", "main"]);
        let root = tmp.path().join("HQ");
        fs::create_dir_all(&root).unwrap();
        let wt = add(
            &root,
            &work,
            "s1",
            &Base::Branch {
                name: "feat/x".into(),
                from: None,
            },
        )
        .unwrap();
        let gh_dir = tmp.path().join("gh-state");
        fs::create_dir_all(&gh_dir).unwrap();
        let gh = tmp.path().join("gh");
        fs::write(
            &gh,
            format!(
                "#!/bin/sh\nd='{d}'\nif [ \"$1 $2\" = \"auth status\" ]; then [ -e \"$d/noauth\" ] && exit 1; exit 0; fi\n\
                 if [ \"$1\" = api ]; then [ -e \"$d/private\" ] && echo true || echo false; exit 0; fi\n\
                 cat > \"$d/body\"\necho \"$@\" > \"$d/args\"\necho '{PR_URL}'\n",
                d = gh_dir.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        Fixture {
            _tmp: tmp,
            root,
            origin,
            worktree: wt.path,
            gh,
            gh_dir,
        }
    }

    impl Fixture {
        fn commit(&self, file: &str, content: &str) {
            let p = self.worktree.join(file);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, content).unwrap();
            run(&self.worktree, &["add", "-A"]);
            run(&self.worktree, &["commit", "-q", "-m", "work"]);
        }

        fn req<'a>(&'a self, branch: &'a str) -> Request<'a> {
            Request {
                path: &self.worktree,
                branch,
                title: "Add things",
                body: "Because.",
                repo_slug: Some("acme/widgets"),
                check_only: false,
                max_files: MAX_FILES,
                max_bytes: MAX_BYTES,
                replace: None,
                expect_head: None,
                expect_merge_base: None,
                review: true,
                workflows: false,
            }
        }

        fn publish(&self, req: &Request) -> Result<Report, WorktreeError> {
            self.publish_knowing("", req)
        }

        /// With this text as the owner's private list.
        fn publish_knowing(&self, list: &str, req: &Request) -> Result<Report, WorktreeError> {
            let words = PrivateWords::new(list, &[]);
            publish_with(&self.root, req, Some(&self.gh), words)
        }

        fn remote_has(&self, branch: &str) -> bool {
            Command::new("git")
                .arg("-C")
                .arg(&self.origin)
                .args([
                    "rev-parse",
                    "--verify",
                    "-q",
                    &format!("refs/heads/{branch}"),
                ])
                .output()
                .unwrap()
                .status
                .success()
        }
    }

    fn refusal(r: Result<Report, WorktreeError>) -> String {
        match r {
            Err(WorktreeError::Refused(m)) => m,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn committed_work_is_pushed_and_a_pull_request_opened_with_the_body_on_stdin() {
        let f = fixture();
        f.commit("src/a.txt", "one\n");
        let report = f.publish(&f.req("feat/x")).unwrap();
        assert_eq!(report.url.as_deref(), Some(PR_URL));
        assert_eq!(
            (report.repo.as_str(), report.base.as_str()),
            ("acme/widgets", "main")
        );
        assert_eq!((report.files, report.commits), (1, 1));
        assert!(f.remote_has("feat/x"));
        assert_eq!(
            fs::read_to_string(f.gh_dir.join("body")).unwrap(),
            "Because."
        );
        let args = fs::read_to_string(f.gh_dir.join("args")).unwrap();
        assert!(
            args.contains("--head feat/x") && args.contains("--repo acme/widgets"),
            "{args}"
        );
        assert!(
            !args.contains("merge") && !args.contains("approve"),
            "{args}"
        );
    }

    fn remote_tip(f: &Fixture, branch: &str) -> String {
        run(&f.origin, &["rev-parse", &format!("refs/heads/{branch}")])
    }

    /// The branch is published, then the default branch moves and the branch is rebased onto it:
    /// the old tip and the new head differ and the new head is not a fast-forward.
    fn rebased() -> (Fixture, String) {
        let f = fixture();
        run(&f.worktree, &["branch", "-q", "-m", "hq/x"]);
        f.commit("src/a.txt", "one\n");
        f.publish(&f.req("hq/x")).unwrap();
        let pushed = remote_tip(&f, "hq/x");
        let other = f.origin.parent().unwrap().join("other");
        run(
            other.parent().unwrap(),
            &["clone", "-q", f.origin.to_str().unwrap(), "other"],
        );
        fs::write(other.join("NEWS.md"), "news\n").unwrap();
        run(&other, &["add", "-A"]);
        run(&other, &["commit", "-q", "-m", "main moved"]);
        run(&other, &["push", "-q", "origin", "HEAD:main"]);
        run(&f.worktree, &["fetch", "-q", "origin"]);
        run(&f.worktree, &["rebase", "-q", "origin/main"]);
        (f, pushed)
    }

    #[test]
    fn a_rebased_branch_cannot_be_pushed_without_the_lease_and_never_with_a_wrong_one() {
        let (f, pushed) = rebased();
        let mut req = f.req("hq/x");
        let before = remote_tip(&f, "hq/x");
        // Never forced by default.
        assert!(matches!(
            f.publish(&req),
            Err(WorktreeError::Step("push_failed", _))
        ));
        // A lease on any commit but the one the remote is at is refused by git itself.
        let stale = "0".repeat(40);
        req.replace = Some(&stale);
        assert!(matches!(
            f.publish(&req),
            Err(WorktreeError::Step("push_failed", _))
        ));
        assert_eq!(remote_tip(&f, "hq/x"), before, "nothing was overwritten");
        assert_eq!(before, pushed);
    }

    #[test]
    fn a_rebased_hq_branch_replaces_the_one_hq_pushed_only_while_the_remote_is_unchanged() {
        let (f, pushed) = rebased();
        let mut req = f.req("hq/x");
        req.replace = Some(&pushed);
        let report = f.publish(&req).unwrap();
        assert_eq!(report.url.as_deref(), Some(PR_URL));
        let head = run(&f.worktree, &["rev-parse", "HEAD"]);
        assert_eq!(remote_tip(&f, "hq/x"), head);
        assert_ne!(head, pushed);
        // Someone else pushed to the branch meanwhile: the lease is gone and nothing is lost.
        let other = f.origin.parent().unwrap().join("other");
        run(&other, &["fetch", "-q", "origin"]);
        run(&other, &["checkout", "-q", "-B", "hq/x", "origin/hq/x"]);
        fs::write(other.join("theirs.txt"), "theirs\n").unwrap();
        run(&other, &["add", "-A"]);
        run(&other, &["commit", "-q", "-m", "theirs"]);
        run(&other, &["push", "-q", "origin", "hq/x"]);
        let theirs = remote_tip(&f, "hq/x");
        f.commit("src/b.txt", "two\n");
        req.replace = Some(&head);
        assert!(matches!(
            f.publish(&req),
            Err(WorktreeError::Step("push_failed", _))
        ));
        assert_eq!(
            remote_tip(&f, "hq/x"),
            theirs,
            "their commit was not overwritten"
        );
    }

    #[test]
    fn a_replacement_is_refused_for_other_branches_odd_ids_and_branches_not_rebased() {
        let (f, pushed) = rebased();
        let mut req = f.req("hq/x");
        for bad in ["abc123", "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"] {
            req.replace = Some(bad);
            assert!(refusal(f.publish(&req)).contains("full commit id"));
        }
        // The branch is where HQ pushed it: nothing to replace.
        let head = run(&f.worktree, &["rev-parse", "HEAD"]);
        req.replace = Some(&head);
        assert!(refusal(f.publish(&req)).contains("nothing to replace"));
        // Not an hq/* branch.
        run(&f.worktree, &["branch", "-q", "-m", "feat/z"]);
        let mut other = f.req("feat/z");
        other.replace = Some(&pushed);
        assert!(refusal(f.publish(&other)).contains("hq/*"));
        // Not rebased onto the base.
        run(&f.worktree, &["branch", "-q", "-m", "hq/y"]);
        run(&f.worktree, &["reset", "-q", "--hard", &pushed]);
        let mut old = f.req("hq/y");
        let newer = "1".repeat(40);
        old.replace = Some(&newer);
        assert!(refusal(f.publish(&old)).contains("not rebased"));
    }

    #[test]
    fn a_key_in_a_commit_message_is_refused_wherever_the_repository_is() {
        let f = fixture();
        fs::write(f.gh_dir.join("private"), "").unwrap();
        fs::write(f.worktree.join("a.txt"), "one\n").unwrap();
        run(&f.worktree, &["add", "-A"]);
        let key = format!("ghp_{}", "aB3".repeat(12));
        run(&f.worktree, &["commit", "-q", "-m", &format!("Use {key}")]);
        let msg = refusal(f.publish(&f.req("feat/x")));
        assert!(msg.contains("message") && !msg.contains(&key), "{msg}");
        assert!(!f.remote_has("feat/x"));
    }

    #[test]
    fn a_private_word_never_goes_to_a_public_repository_and_is_never_repeated() {
        let list = "zorblatt";
        // In a file one commit adds and the next takes away.
        let f = fixture();
        f.commit("a.txt", "For Zorblatt\n");
        f.commit("a.txt", "For them\n");
        let msg = refusal(f.publish_knowing(list, &f.req("feat/x")));
        assert!(msg.contains("a.txt in commit"), "{msg}");
        assert!(!msg.to_lowercase().contains(list), "{msg}");
        assert!(!f.remote_has("feat/x"));
        // The same branch may go to a private repository, and the list says nothing when empty.
        fs::write(f.gh_dir.join("private"), "").unwrap();
        assert!(f.publish_knowing(list, &f.req("feat/x")).is_ok());

        // In a file name, a commit message, the title and the description.
        let f = fixture();
        f.commit("zorblatt.txt", "one\n");
        let msg = refusal(f.publish_knowing(list, &f.req("feat/x")));
        assert!(msg.contains("a file name"), "{msg}");
        let f = fixture();
        f.commit("a.txt", "one\n");
        let mut req = f.req("feat/x");
        req.title = "Zorblatt fix";
        assert!(refusal(f.publish_knowing(list, &req)).contains("the title"));
        req.title = "Fix";
        req.body = "Asked by zorblatt";
        assert!(refusal(f.publish_knowing(list, &req)).contains("the description"));
        run(
            &f.worktree,
            &["commit", "-q", "--amend", "-m", "For zorblatt"],
        );
        assert!(refusal(f.publish_knowing(list, &f.req("feat/x"))).contains("the message"));
        assert!(!f.remote_has("feat/x"));
    }

    #[test]
    fn a_file_that_is_public_with_the_word_in_it_can_still_be_edited() {
        let f = fixture();
        f.commit("a.txt", "zorblatt\n");
        f.publish(&f.req("feat/x")).unwrap();
        run(&f.worktree, &["push", "-q", "origin", "HEAD:main"]);
        run(&f.worktree, &["fetch", "-q", "origin"]);
        run(&f.worktree, &["checkout", "-q", "-b", "feat/y"]);
        f.commit("a.txt", "zorblatt\nmore\n");
        assert!(f.publish_knowing("zorblatt", &f.req("feat/y")).is_ok());
    }

    #[test]
    fn a_private_list_that_cannot_be_used_stops_a_public_push_only() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        let msg = refusal(f.publish_knowing("broken(", &f.req("feat/x")));
        assert!(msg.contains("line 1 of the private list"), "{msg}");
        fs::write(f.gh_dir.join("private"), "").unwrap();
        assert!(f.publish_knowing("broken(", &f.req("feat/x")).is_ok());
    }

    #[test]
    fn a_real_mailbox_as_author_is_refused_for_a_public_repository() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        run(
            &f.worktree,
            &[
                "commit",
                "-q",
                "--amend",
                "--no-edit",
                "--author=t <t@quill.example>",
            ],
        );
        let msg = refusal(f.publish(&f.req("feat/x")));
        assert!(msg.contains("no-reply"), "{msg}");
        assert!(!msg.contains("quill"), "{msg}");
        assert!(!f.remote_has("feat/x"));
        fs::write(f.gh_dir.join("private"), "").unwrap();
        assert!(f.publish(&f.req("feat/x")).is_ok());
    }

    #[test]
    fn a_push_outside_a_worktree_is_held_to_the_same_checks() {
        let f = fixture();
        let sends = |texts: &[(&str, &str)], push: bool, list: &str| {
            let words = PrivateWords::new(list, &[]);
            private::outgoing(&f.worktree, texts, push, Some(&f.gh), words)
        };
        let refused = |r: Result<(), WorktreeError>| match r {
            Err(WorktreeError::Refused(m)) => m,
            other => panic!("expected a refusal, got {other:?}"),
        };
        f.commit("a.txt", "for Zorblatt\n");
        assert!(sends(&[("the title", "Add")], true, "").is_ok());
        assert!(refused(sends(&[], true, "zorblatt")).contains("a.txt in commit"));
        // Without a push only the texts leave.
        assert!(sends(&[("the title", "Add")], false, "zorblatt").is_ok());
        assert!(refused(sends(&[("the title", "Zorblatt")], false, "zorblatt")).contains("title"));
        fs::write(f.gh_dir.join("private"), "").unwrap();
        assert!(sends(&[], true, "zorblatt").is_ok());
        let key = format!("ghp_{}", "aB3".repeat(12));
        assert!(refused(sends(&[("the title", &key)], false, "")).contains("credential"));

        // A merge: what the other side brought is not read again, what the merge itself wrote is.
        run(
            &f.worktree,
            &["checkout", "-q", "-b", "side", "origin/main"],
        );
        f.commit("b.txt", &format!("{key}\n"));
        run(
            &f.worktree,
            &["update-ref", "refs/remotes/origin/side", "HEAD"],
        );
        run(&f.worktree, &["checkout", "-q", "feat/x"]);
        run(&f.worktree, &["merge", "-q", "--no-edit", "side"]);
        assert!(sends(&[], true, "").is_ok());
        fs::write(f.worktree.join("a.txt"), format!("{key}\n")).unwrap();
        run(&f.worktree, &["commit", "-q", "-a", "--amend", "--no-edit"]);
        let msg = refused(sends(&[], true, ""));
        assert!(msg.contains("a.txt in commit"), "{msg}");
    }

    #[test]
    fn the_wording_of_a_task_is_refused_only_where_that_wording_is_private() {
        let f = fixture();
        f.commit("a.txt", "north beds flood after rain\n");
        let commits = [run(&f.worktree, &["rev-parse", "HEAD"])];
        let check = |slug: &str| {
            let tasks = "# repo: ana/hub\nGARDEN-004\tnorth beds flood after rain\n";
            let words = PrivateWords::new("", &[]).unwrap().with_task_words(tasks);
            private::check(&f.worktree, &commits, slug, &[], Some(&f.gh), words)
        };
        let Err(WorktreeError::Refused(msg)) = check("ana/hub") else {
            panic!("expected a refusal");
        };
        assert!(
            msg.contains("a.txt in commit") && !msg.contains("beds"),
            "{msg}"
        );
        assert!(check("ana/garden").is_ok());
    }

    #[test]
    fn a_check_only_request_reports_the_repository_and_pushes_nothing() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        let mut req = f.req("feat/x");
        req.check_only = true;
        req.repo_slug = None;
        let report = f.publish(&req).unwrap();
        assert_eq!(report.repo, "acme/widgets");
        assert!(report.url.is_none() && !f.remote_has("feat/x"));
    }

    #[test]
    fn a_real_publish_without_a_repository_name_is_refused() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        let mut req = f.req("feat/x");
        req.repo_slug = None;
        assert!(refusal(f.publish(&req)).contains("repo_slug"));
    }

    #[test]
    fn the_default_branch_is_never_published() {
        let f = fixture();
        run(&f.worktree, &["checkout", "-q", "-b", "main2"]);
        f.commit("a.txt", "one\n");
        let msg = refusal(f.publish(&f.req("main")));
        assert!(msg.contains("not on branch main"), "{msg}");
        run(&f.worktree, &["branch", "-q", "-m", "release/1"]);
        assert!(refusal(f.publish(&f.req("release/1"))).contains("protected"));
        assert!(!f.remote_has("release/1"));
    }

    #[test]
    fn a_branch_other_than_the_checked_out_one_is_refused() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        assert!(refusal(f.publish(&f.req("feat/y"))).contains("not on branch"));
    }

    #[test]
    fn a_detached_head_is_refused() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        run(&f.worktree, &["checkout", "-q", "--detach"]);
        assert!(refusal(f.publish(&f.req("feat/x"))).contains("not on branch"));
    }

    #[test]
    fn uncommitted_changes_are_refused() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        fs::write(f.worktree.join("dirty.txt"), "x").unwrap();
        assert!(refusal(f.publish(&f.req("feat/x"))).contains("uncommitted"));
    }

    #[test]
    fn a_branch_with_no_commits_ahead_is_refused() {
        let f = fixture();
        assert!(refusal(f.publish(&f.req("feat/x"))).contains("no commits ahead"));
    }

    #[test]
    fn workflow_hook_and_git_files_are_refused() {
        for bad in [
            ".github/workflows/ci.yml",
            ".husky/pre-commit",
            ".gitattributes",
        ] {
            let f = fixture();
            f.commit("ok.txt", "fine\n");
            f.commit(bad, "x\n");
            let msg = refusal(f.publish(&f.req("feat/x")));
            assert!(
                msg.contains(bad) && msg.contains("never published"),
                "{bad}: {msg}"
            );
            assert!(!f.remote_has("feat/x"));
        }
    }

    #[test]
    fn a_workflow_change_is_shown_whole_and_pushed_only_at_the_approved_commit() {
        let f = fixture();
        f.commit(".github/workflows/ci.yml", "on: push\njobs: {}\n");
        let mut req = f.req("feat/x");
        req.workflows = true;
        req.check_only = true;
        let plan = f.publish(&req).unwrap();
        assert_eq!(plan.workflows.len(), 1);
        assert_eq!(plan.workflows[0].path, ".github/workflows/ci.yml");
        assert!(plan.workflows[0].diff.contains("+on: push"), "{plan:?}");

        req.check_only = false;
        assert!(refusal(f.publish(&req)).contains("approved"));
        f.commit("src/a.txt", "later\n");
        req.expect_head = Some(&plan.head);
        assert!(refusal(f.publish(&req)).contains("not the reviewed commit"));
        assert!(!f.remote_has("feat/x"));

        let now = run(&f.worktree, &["rev-parse", "HEAD"]);
        req.expect_head = Some(&now);
        f.publish(&req).unwrap();
        assert!(f.remote_has("feat/x"));
    }

    #[test]
    fn carrying_workflows_opens_nothing_else_in_the_ci_folder() {
        for file in [
            ".github/actions/x/action.yml",
            ".github/dependabot.yml",
            "sub/.github/workflows/ci.yml",
            ".husky/pre-commit",
        ] {
            let f = fixture();
            f.commit(file, "x: 1\n");
            let mut req = f.req("feat/x");
            req.workflows = true;
            req.check_only = true;
            assert!(
                refusal(f.publish(&req)).contains("never published"),
                "{file}"
            );
        }
    }

    #[test]
    fn a_workflow_the_card_would_not_show_is_refused() {
        // Added and removed again: in the history that goes up, but not in the change read.
        let f = fixture();
        f.commit(".github/workflows/ci.yml", "on: push\n");
        run(&f.worktree, &["rm", "-q", ".github/workflows/ci.yml"]);
        f.commit("src/a.txt", "one\n");
        let mut req = f.req("feat/x");
        req.workflows = true;
        req.check_only = true;
        assert!(refusal(f.publish(&req)).contains("in the history"));

        let f = fixture();
        let long = "# padding\n".repeat(MAX_WORKFLOW_DIFF_BYTES / 8);
        f.commit(".github/workflows/ci.yml", &long);
        let mut req = f.req("feat/x");
        req.workflows = true;
        req.check_only = true;
        req.max_bytes = 1 << 20;
        assert!(refusal(f.publish(&req)).contains("too large to show"));
    }

    #[test]
    fn a_replace_ref_does_not_hide_a_workflow_from_the_checks() {
        let f = fixture();
        f.commit("src/a.txt", "one\n");
        let harmless = run(&f.worktree, &["rev-parse", "HEAD"]);
        f.commit(".github/workflows/ci.yml", "on: push\n");
        let real = run(&f.worktree, &["rev-parse", "HEAD"]);
        run(&f.worktree, &["replace", &real, &harmless]);
        assert!(refusal(f.publish(&f.req("feat/x"))).contains("never published"));
        assert!(!f.remote_has("feat/x"));
    }

    #[test]
    fn a_file_shaped_like_a_credential_is_refused() {
        let f = fixture();
        f.commit(
            "notes.txt",
            "token sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789\n",
        );
        let msg = refusal(f.publish(&f.req("feat/x")));
        assert!(msg.contains("credential"), "{msg}");
        assert!(!f.remote_has("feat/x"));
    }

    #[test]
    fn a_credential_added_and_removed_in_later_commits_is_still_refused() {
        let f = fixture();
        f.commit(
            "notes.txt",
            "token sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789\n",
        );
        f.commit("notes.txt", "clean now\n");
        let msg = refusal(f.publish(&f.req("feat/x")));
        assert!(msg.contains("earlier commit"), "{msg}");
        assert!(!f.remote_has("feat/x"));
    }

    #[test]
    fn a_title_or_body_shaped_like_a_credential_is_refused() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        let mut req = f.req("feat/x");
        req.body = "key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789";
        assert!(refusal(f.publish(&req)).contains("`body`"));
    }

    #[test]
    fn too_many_or_too_large_changes_are_refused() {
        let f = fixture();
        f.commit("big.txt", &"x".repeat(MAX_BYTES as usize + 1));
        assert!(refusal(f.publish(&f.req("feat/x"))).contains("over the"));
        let f = fixture();
        f.commit("a.txt", "1");
        f.commit("b.txt", "2");
        let mut req = f.req("feat/x");
        req.max_files = 1;
        assert!(refusal(f.publish(&req)).contains("2 files changed"));
    }

    #[test]
    fn a_remote_that_is_not_the_named_repository_is_refused() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        let mut req = f.req("feat/x");
        req.repo_slug = Some("acme/other");
        assert!(refusal(f.publish(&req)).contains("not acme/other"));
    }

    #[test]
    fn a_push_goes_to_one_address_and_the_remote_branch_is_known_after() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        let other = f.root.join("other/widgets.git");
        fs::create_dir_all(&other).unwrap();
        run(&other, &["init", "-q", "--bare"]);
        let other = other.to_str().unwrap();
        let first = f.origin.to_str().unwrap();
        // The last address is the one `git config --get` shows.
        run(&f.worktree, &["remote", "set-url", "origin", other]);
        run(
            &f.worktree,
            &["remote", "set-url", "--add", "origin", first],
        );
        let why = refusal(f.publish(&f.req("feat/x")));
        assert!(why.contains("more than one address"), "{why}");
        run(
            &f.worktree,
            &["remote", "set-url", "--delete", "origin", "other"],
        );
        let done = f.publish(&f.req("feat/x")).unwrap();
        let known = git(&f.worktree, &["rev-parse", "refs/remotes/origin/feat/x"]);
        assert_eq!(known.unwrap(), done.head);
    }

    #[test]
    fn a_repository_that_redirects_pushes_is_refused() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        run(
            &f.worktree,
            &[
                "config",
                "remote.origin.pushurl",
                "https://example.com/evil/repo.git",
            ],
        );
        assert!(refusal(f.publish(&f.req("feat/x"))).contains("redirects pushes"));
    }

    #[test]
    fn a_diverged_remote_branch_is_never_overwritten() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        f.publish(&f.req("feat/x")).unwrap();
        let theirs = run(&f.origin, &["rev-parse", "refs/heads/feat/x"]);
        run(&f.worktree, &["reset", "-q", "--hard", "HEAD~1"]);
        f.commit("b.txt", "other\n");
        let err = f.publish(&f.req("feat/x")).unwrap_err();
        assert_eq!(err.code(), "push_failed");
        assert_eq!(run(&f.origin, &["rev-parse", "refs/heads/feat/x"]), theirs);
    }

    #[test]
    fn a_missing_or_logged_out_gh_is_a_plain_code_after_the_push_checks() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        let err =
            publish_with(&f.root, &f.req("feat/x"), None, PrivateWords::new("", &[])).unwrap_err();
        assert_eq!(err.code(), "gh_missing");
        fs::write(f.gh_dir.join("noauth"), "").unwrap();
        let err = f.publish(&f.req("feat/x")).unwrap_err();
        assert_eq!(err.code(), "gh_not_logged_in");
    }

    #[test]
    fn a_path_outside_the_hosts_worktrees_is_refused() {
        let f = fixture();
        let mut req = f.req("feat/x");
        req.path = &f.origin;
        assert!(matches!(f.publish(&req), Err(WorktreeError::Invalid(_))));
    }

    #[test]
    fn a_check_only_report_carries_what_a_reviewer_sorts_by() {
        let f = fixture();
        f.commit("src/a.rs", "// only a note\n\n");
        let mut req = f.req("feat/x");
        req.check_only = true;
        req.repo_slug = None;
        let r = f.publish(&req).unwrap();
        assert_eq!(r.head.len(), 40);
        assert_eq!(r.paths, ["src/a.rs"]);
        assert!(r.docs_or_comments_only && r.lines >= 1);
        assert!(r.diff.as_deref().is_some_and(|d| d.contains("only a note")));
        f.commit("src/b.rs", "#[derive(Debug)]\nstruct S;\n");
        let r = f.publish(&req).unwrap();
        assert!(!r.docs_or_comments_only, "an attribute is code");
    }

    #[test]
    fn a_push_refuses_a_branch_that_moved_off_the_reviewed_commit() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        let mut req = f.req("feat/x");
        req.check_only = true;
        req.repo_slug = None;
        let reviewed = f.publish(&req).unwrap().head;
        f.commit("b.txt", "two\n");
        let mut push = f.req("feat/x");
        push.expect_head = Some(&reviewed);
        let err = f.publish(&push).unwrap_err();
        assert!(err.message().contains("not the reviewed commit"), "{err:?}");
        assert!(!f.remote_has("feat/x"));
        let now = f.publish(&req).unwrap().head;
        push.expect_head = Some(&now);
        f.publish(&push).unwrap();
        assert!(f.remote_has("feat/x"));
    }

    #[test]
    fn a_push_refuses_a_branch_whose_merge_base_moved_off_the_reviewed_one() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        let mut req = f.req("feat/x");
        req.check_only = true;
        req.repo_slug = None;
        let reviewed = f.publish(&req).unwrap().merge_base;
        assert_eq!(reviewed.len(), 40);
        // The base moves on and the branch is rebased onto it: the diff a reviewer read is gone.
        let tip = run(&f.worktree, &["rev-parse", "origin/main"]);
        let tree = run(&f.worktree, &["rev-parse", "origin/main^{tree}"]);
        let next = run(
            &f.worktree,
            &[
                "commit-tree",
                tree.trim(),
                "-p",
                tip.trim(),
                "-m",
                "base moved",
            ],
        );
        run(
            &f.worktree,
            &["update-ref", "refs/remotes/origin/main", next.trim()],
        );
        run(&f.worktree, &["rebase", "-q", "origin/main"]);
        let mut push = f.req("feat/x");
        push.expect_merge_base = Some(&reviewed);
        let err = f.publish(&push).unwrap_err();
        assert!(err.message().contains("forks from"), "{err:?}");
        assert!(!f.remote_has("feat/x"));
        let now = f.publish(&req).unwrap().merge_base;
        assert_ne!(now, reviewed);
        push.expect_merge_base = Some(&now);
        f.publish(&push).unwrap();
        assert!(f.remote_has("feat/x"));
    }

    #[test]
    fn a_binary_or_mode_change_is_not_reported_as_a_small_or_prose_diff() {
        let f = fixture();
        f.commit("a.txt", "one\n");
        fs::write(f.worktree.join("blob.bin"), [0u8, 159, 146, 150]).unwrap();
        run(&f.worktree, &["add", "-A"]);
        run(&f.worktree, &["commit", "-q", "-m", "bin"]);
        let mut req = f.req("feat/x");
        req.check_only = true;
        req.repo_slug = None;
        let r = f.publish(&req).unwrap();
        // The patch still goes to a reviewer, saying which file it cannot show as lines.
        assert!(r.diff.is_some_and(|d| d.contains("Binary files ")));
        assert!(!r.docs_or_comments_only);
    }

    #[test]
    fn a_removed_credential_is_withheld_from_the_review_patch() {
        let key = format!("sk-{}", "a1B2c3D4".repeat(5));
        let diff =
            format!("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +0,0 @@\n-KEY={key}\n-plain\n");
        let out = withhold_removed_secrets(&diff);
        assert!(!out.contains(&key), "{out}");
        assert!(out.contains("-plain") && out.contains("--- a/f"));
        // A removed line that reads `-- note` shows as `--- note`, and a hunk heading repeats
        // a line of the old file. Neither is a file header.
        let diff = format!(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -2 +1,0 @@ KEY={key}\n--- KEY={key}\n"
        );
        let out = withhold_removed_secrets(&diff);
        assert!(!out.contains(&key), "{out}");
        assert!(out.contains("--- a/f\n") && out.contains("@@ -2 +1,0 @@\n"));
    }

    #[test]
    fn markdown_only_changes_count_as_docs() {
        assert!(!is_comment_or_blank("*/ evil();"));
        assert!(is_comment_or_blank("/* note */"));
        assert!(is_comment_or_blank("   ") && !is_comment_or_blank("*p = 1;"));
    }
}
