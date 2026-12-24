use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::ValidationResult;
use serde_json::{Value, json};

/// Git in `dir` (the process's own directory when `None`), with every program a repository can
/// name pinned off: these tools run outside any sandbox, in repositories an agent may have
/// written, so a hook, fsmonitor, filter or signing program set there would run with HQ's reach.
fn git_in(dir: Option<&std::path::Path>) -> Result<tokio::process::Command> {
    let dir = match dir {
        Some(d) => d.to_path_buf(),
        None => std::env::current_dir()?,
    };
    hardened(&dir, false).ok_or_else(|| {
        anyhow::anyhow!(
            "refusing to run git in {}: its configuration could not be read",
            dir.display()
        )
    })
}

/// [`git_in`] for a push, refused when the repository's own config names a program a push runs.
fn git_push_in(dir: Option<&std::path::Path>) -> Result<tokio::process::Command> {
    let dir = match dir {
        Some(d) => d.to_path_buf(),
        None => std::env::current_dir()?,
    };
    hardened(&dir, true).ok_or_else(|| {
        anyhow::anyhow!(
            "refusing to push from {}: its .git/config names a program a push would run \
             (an ssh command, proxy, askpass or credential helper). Push it yourself.",
            dir.display()
        )
    })
}

/// The GitHub CLI in a repository, refused as a push is ([`git_push_in`]).
fn gh_in(dir: Option<&std::path::Path>) -> Result<tokio::process::Command> {
    let dir = match dir {
        Some(d) => d.to_path_buf(),
        None => std::env::current_dir()?,
    };
    #[cfg(unix)]
    return hq_host::gh_in(&dir)
        .map(tokio::process::Command::from)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "refusing to run gh in {}: its .git/config names a program that git would run. \
                 Open the pull request yourself.",
                dir.display()
            )
        });
    #[cfg(not(unix))]
    {
        let mut cmd = tokio::process::Command::new("gh");
        cmd.current_dir(dir);
        Ok(cmd)
    }
}

/// The hardened command where the host's builder exists (unix: the editions that run coding
/// agents). Lite on Windows has no coding-agent host, so no sandbox boundary to keep, and runs
/// plain `git` in `dir`.
#[cfg(unix)]
fn hardened(dir: &std::path::Path, push: bool) -> Option<tokio::process::Command> {
    let cmd = if push {
        hq_host::hardened_git_for_push(dir)
    } else {
        hq_host::hardened_git(dir)
    };
    cmd.map(tokio::process::Command::from)
}

#[cfg(not(unix))]
fn hardened(dir: &std::path::Path, _push: bool) -> Option<tokio::process::Command> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C").arg(dir);
    Some(cmd)
}

/// Refuses a push or a pull request that would publish a credential, or, into a public repository,
/// a word from the owner's private list or their real mailbox. The hooks that would say so are off
/// here (an agent could have written them), and GitHub keeps whatever it was once given.
#[cfg(unix)]
async fn check_outgoing(
    dir: Option<&std::path::Path>,
    title: &str,
    body: &str,
    push: bool,
) -> Result<()> {
    let dir = match dir {
        Some(d) => d.to_path_buf(),
        None => std::env::current_dir()?,
    };
    let (title, body) = (title.to_string(), body.to_string());
    let checked = tokio::task::spawn_blocking(move || {
        let texts = [("the title", title.as_str()), ("the description", &body)];
        hq_host::check_outgoing(&dir, &texts, push)
    })
    .await?;
    checked.map_err(|e| anyhow::anyhow!("nothing was pushed: {}", e.message()))
}

#[cfg(not(unix))]
async fn check_outgoing(
    _dir: Option<&std::path::Path>,
    _title: &str,
    _body: &str,
    _push: bool,
) -> Result<()> {
    Ok(())
}

/// The repository folder a call names with its `folder` argument, or `None` for the process's own
/// directory. A charter or an approval reads the same text (`hq_tools::charter::classify`), so the
/// folder that was approved is the folder git runs in: it must be an absolute path to a folder that
/// exists, and it is resolved the same way the gate resolves it.
pub fn folder_arg(args: &Value) -> Result<Option<std::path::PathBuf>> {
    let Some(raw) = args.get("folder").and_then(Value::as_str) else {
        return Ok(None);
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let path = std::path::Path::new(raw);
    if !path.is_absolute() {
        anyhow::bail!("folder is the repository's full path, starting with /");
    }
    let canonical = std::fs::canonicalize(path)
        .map_err(|_| anyhow::anyhow!("folder {raw} is not a folder that exists"))?;
    if !canonical.is_dir() {
        anyhow::bail!("folder {raw} is not a folder");
    }
    Ok(Some(canonical))
}

/// A text argument the tool cannot do without.
fn named<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing {key}"))
}

/// The `folder` property the two tools that change things take (`git_commit`, `git_pr`). The read
/// tools stay in HQ's own directory: they run with no card, so they must not reach another repo.
fn folder_property() -> Value {
    json!({
        "type": "string",
        "description": "Full path of the repository to work in (optional; default: where HQ runs). Needed when the project is not HQ's own folder, for example a checkout a charter covers."
    })
}

use crate::registry::HqTool;

use super::{MAX_OUTPUT_BYTES, truncate_output};

pub struct GitCommitTool;

#[async_trait]
impl HqTool for GitCommitTool {
    fn name(&self) -> &str {
        "git_commit"
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Stage and review the diff before committing. Write why the change was made, not what changed — the diff already says what. Never commit unless you were asked to.",
        )
    }

    fn description(&self) -> &str {
        "Create a git commit. Optionally stage specific files first. \
         If no files specified, commits whatever is currently staged."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["message"],
            "properties": {
                "message": {
                    "type": "string",
                    "description": "Commit message"
                },
                "files": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Files to stage before committing (optional)"
                },
                "all": {
                    "type": "boolean",
                    "description": "Stage all modified/deleted files (git add -A) before committing"
                },
                "folder": folder_property()
            }
        })
    }

    fn category(&self) -> &str {
        "git"
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::of(named(args, "message").and_then(|_| folder_arg(args)))
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let message = named(&args, "message")?;
        let files = args
            .get("files")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>());
        let stage_all = args.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
        let dir = folder_arg(&args)?;
        let dir = dir.as_deref();

        if stage_all {
            let out = git_in(dir)?.args(["add", "-A"]).output().await?;
            if !out.status.success() {
                return Ok(
                    json!({"error": format!("git add -A failed: {}", String::from_utf8_lossy(&out.stderr))}),
                );
            }
        } else if let Some(files) = &files {
            for file in files {
                let out = git_in(dir)?.args(["add", "--", file]).output().await?;
                if !out.status.success() {
                    return Ok(
                        json!({"error": format!("git add {} failed: {}", file, String::from_utf8_lossy(&out.stderr))}),
                    );
                }
            }
        }

        let out = git_in(dir)?
            .args(["commit", "-m", message])
            .output()
            .await?;

        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();

        if out.status.success() {
            Ok(json!({"success": true, "output": stdout}))
        } else {
            Ok(json!({"error": stderr, "output": stdout}))
        }
    }
}

pub struct GitDiffTool;

#[async_trait]
impl HqTool for GitDiffTool {
    fn name(&self) -> &str {
        "git_diff"
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Read this before any commit. Default shows unstaged changes — pass staged when you are about to commit.",
        )
    }

    fn description(&self) -> &str {
        "Show git diff. By default shows unstaged changes. Use staged=true for staged changes, \
         or provide a ref like 'HEAD~1' or 'main' to diff against."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "staged": {
                    "type": "boolean",
                    "description": "Show staged changes (--cached)"
                },
                "ref": {
                    "type": "string",
                    "description": "Diff against a ref (e.g., 'HEAD~1', 'main', commit SHA)"
                },
                "files": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Limit diff to specific files"
                },
                "stat": {
                    "type": "boolean",
                    "description": "Show diffstat summary instead of full diff"
                }
            }
        })
    }

    fn category(&self) -> &str {
        "git"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        diff_in(None, &args).await
    }
}

/// Why `file` may not be handed to `git diff`, if it may not. Given two paths and one of them
/// outside the work tree (or no work tree at all), `git diff` silently becomes
/// `git diff --no-index` and prints any two files the HQ user can read, `~/.hq/config.yaml`
/// included. So a path must be relative, stay inside the directory it is read from, and carry
/// no pathspec magic (`:(top)`, `:/`) that would resolve it somewhere else.
fn diff_path_refusal(file: &str) -> Option<String> {
    use std::path::{Component, Path};
    if file.is_empty() {
        return Some("an empty path".into());
    }
    if file.starts_with(':') {
        return Some(format!("'{file}': pathspec magic is not accepted"));
    }
    if file.contains('\\') || file.contains('\0') {
        return Some(format!("'{file}': use a plain relative path"));
    }
    let escapes = Path::new(file).components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    });
    escapes
        .then(|| format!("'{file}': only paths inside the repository, relative and without '..'"))
}

/// `git diff` in `cwd` (the process's own directory when `None`). Refuses to run outside a work
/// tree, where git would compare any two files instead.
async fn diff_in(cwd: Option<&std::path::Path>, args: &Value) -> Result<Value> {
    let git = || git_in(cwd);
    let mut files = Vec::new();
    if let Some(list) = args.get("files").and_then(|v| v.as_array()) {
        for f in list.iter().filter_map(Value::as_str) {
            if let Some(why) = diff_path_refusal(f) {
                return Ok(json!({ "error": format!("git_diff refused {why}") }));
            }
            files.push(f.to_string());
        }
    }
    let inside = git()?
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .await?;
    if !inside.status.success() || String::from_utf8_lossy(&inside.stdout).trim() != "true" {
        return Ok(json!({ "error": "git_diff runs only inside a git work tree" }));
    }

    let mut cmd = git()?;
    // No external diff program and no textconv filter: both run a command named by config.
    cmd.arg("diff")
        .arg("--color=never")
        .arg("--no-ext-diff")
        .arg("--no-textconv");

    if args
        .get("staged")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        cmd.arg("--cached");
    }
    if args.get("stat").and_then(|v| v.as_bool()).unwrap_or(false) {
        cmd.arg("--stat");
    }
    if let Some(r) = args.get("ref").and_then(|v| v.as_str()) {
        // A leading dash would be parsed as an option (`--output=<path>` writes a file).
        if r.starts_with('-') {
            return Ok(json!({"error": "ref must not start with '-'"}));
        }
        cmd.arg(r);
    }
    // Always end the options: whatever follows is a path, and `ref` is only ever a revision.
    cmd.arg("--");
    cmd.args(&files);

    let out = cmd.output().await?;
    let diff = String::from_utf8_lossy(&out.stdout).to_string();

    Ok(json!({
        "diff": truncate_output(&diff, MAX_OUTPUT_BYTES),
        "lines": diff.lines().count()
    }))
}

/// Collects a unified diff of every uncommitted change in `cwd`: staged and
/// unstaged edits to tracked files (`git diff HEAD`) plus untracked files
/// rendered as synthetic "new file" diffs, since `git diff HEAD` alone omits
/// them entirely. Used by `/codereview` to hand the adversarial critic the
/// same view of the working tree `git status` would show a human.
pub async fn uncommitted_diff(cwd: &std::path::Path) -> Result<String> {
    let mut out = String::new();

    let tracked = git_in(Some(cwd))?
        .args([
            "diff",
            "HEAD",
            "--color=never",
            "--no-ext-diff",
            "--no-textconv",
        ])
        .output()
        .await?;
    // A repo with no commits yet has no HEAD to diff against; that is not an
    // error, it just means every tracked change is picked up as untracked
    // below instead (git itself reports new files as untracked pre-commit).
    if tracked.status.success() {
        out.push_str(&String::from_utf8_lossy(&tracked.stdout));
    }

    let untracked = git_in(Some(cwd))?
        .args(["ls-files", "--others", "--exclude-standard"])
        .output()
        .await?;
    if untracked.status.success() {
        for file in String::from_utf8_lossy(&untracked.stdout).lines() {
            let file = file.trim();
            if file.is_empty() {
                continue;
            }
            // `git diff --no-index` exits 1 when the two sides differ, which
            // is the expected outcome for every untracked file, so the status
            // is not checked here — only stdout matters.
            let diff = git_in(Some(cwd))?
                .args([
                    "diff",
                    "--no-index",
                    "--color=never",
                    "--no-ext-diff",
                    "--no-textconv",
                    "/dev/null",
                    file,
                ])
                .output()
                .await?;
            out.push_str(&String::from_utf8_lossy(&diff.stdout));
        }
    }

    Ok(out)
}

pub struct GitStatusTool;

#[async_trait]
impl HqTool for GitStatusTool {
    fn name(&self) -> &str {
        "git_status"
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Cheapest way to see what you have touched. Check it before committing and before switching branches; other agents may share this working tree.",
        )
    }

    fn description(&self) -> &str {
        "Show git working tree status: branch, staged/unstaged changes, untracked files."
    }

    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }

    fn category(&self) -> &str {
        "git"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, _args: Value) -> Result<Value> {
        let branch = git_in(None)?
            .args(["branch", "--show-current"])
            .output()
            .await?;
        let status = git_in(None)?.args(["status", "--short"]).output().await?;
        let log = git_in(None)?
            .args(["log", "--oneline", "-5"])
            .output()
            .await?;

        Ok(json!({
            "branch": String::from_utf8_lossy(&branch.stdout).trim().to_string(),
            "status": String::from_utf8_lossy(&status.stdout).to_string(),
            "recent_commits": String::from_utf8_lossy(&log.stdout).to_string()
        }))
    }
}

pub struct GitLogTool;

#[async_trait]
impl HqTool for GitLogTool {
    fn name(&self) -> &str {
        "git_log"
    }

    fn description(&self) -> &str {
        "Show git commit history. Returns recent commits with hash, author, date, and message."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "count": {
                    "type": "integer",
                    "description": "Number of commits to show (default: 10)"
                },
                "oneline": {
                    "type": "boolean",
                    "description": "One-line format (default: true)"
                },
                "file": {
                    "type": "string",
                    "description": "Show commits affecting a specific file"
                },
                "author": {
                    "type": "string",
                    "description": "Filter by author name/email"
                }
            }
        })
    }

    fn category(&self) -> &str {
        "git"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let count = args.get("count").and_then(|v| v.as_u64()).unwrap_or(10);
        let oneline = args
            .get("oneline")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        let mut cmd = git_in(None)?;
        cmd.arg("log").arg(format!("-{}", count));

        if oneline {
            cmd.arg("--oneline");
        } else {
            cmd.arg("--format=%H%n%an <%ae>%n%ai%n%s%n");
        }

        if let Some(author) = args.get("author").and_then(|v| v.as_str()) {
            cmd.arg(format!("--author={}", author));
        }
        if let Some(file) = args.get("file").and_then(|v| v.as_str()) {
            cmd.arg("--").arg(file);
        }

        let out = cmd.output().await?;
        let log = String::from_utf8_lossy(&out.stdout).to_string();

        Ok(json!({
            "log": log,
            "count": log.lines().filter(|l| !l.is_empty()).count()
        }))
    }
}

pub struct GitPrTool;

#[async_trait]
impl HqTool for GitPrTool {
    fn name(&self) -> &str {
        "git_pr"
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Shells out to the gh CLI. Confirm gh is authenticated first: the Machine Profile in your prompt reports it, or call system_info with check gh_auth. Pushes the current branch if needed; never open a PR from the default branch.",
        )
    }

    fn description(&self) -> &str {
        "Create a GitHub pull request using the gh CLI. Pushes current branch first if needed."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["title"],
            "properties": {
                "title": {
                    "type": "string",
                    "description": "PR title"
                },
                "body": {
                    "type": "string",
                    "description": "PR description/body"
                },
                "base": {
                    "type": "string",
                    "description": "Base branch (default: repo default branch)"
                },
                "draft": {
                    "type": "boolean",
                    "description": "Create as draft PR"
                },
                "push": {
                    "type": "boolean",
                    "description": "Push current branch before creating PR (default: true)"
                },
                "folder": folder_property()
            }
        })
    }

    fn category(&self) -> &str {
        "git"
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::of(named(args, "title").and_then(|_| folder_arg(args)))
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let title = named(&args, "title")?;
        let body = args.get("body").and_then(|v| v.as_str()).unwrap_or("");
        let draft = args.get("draft").and_then(|v| v.as_bool()).unwrap_or(false);
        let push = args.get("push").and_then(|v| v.as_bool()).unwrap_or(true);
        let dir = folder_arg(&args)?;

        check_outgoing(dir.as_deref(), title, body, push).await?;
        if push {
            let out = git_push_in(dir.as_deref())?
                .args(["push", "-u", "origin", "HEAD"])
                .output()
                .await?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                // Only error if it's not "everything up-to-date"
                if !stderr.contains("Everything up-to-date") && !stderr.contains("up to date") {
                    return Ok(json!({"error": format!("git push failed: {}", stderr)}));
                }
            }
        }

        let mut cmd = gh_in(dir.as_deref())?;
        cmd.args(["pr", "create", "--title", title, "--body", body]);

        if draft {
            cmd.arg("--draft");
        }
        if let Some(base) = args.get("base").and_then(|v| v.as_str()) {
            cmd.args(["--base", base]);
        }

        let out = cmd.output().await?;
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();

        if out.status.success() {
            Ok(json!({"success": true, "url": stdout.trim()}))
        } else {
            Ok(json!({"error": stderr, "output": stdout}))
        }
    }
}

#[cfg(test)]
mod option_injection_tests {
    use super::*;

    #[tokio::test]
    async fn git_diff_refuses_refs_that_look_like_options() {
        let out = GitDiffTool
            .execute(json!({"ref": "--output=/tmp/hq-should-not-exist"}))
            .await
            .unwrap();
        assert!(out["error"].is_string(), "{out}");
        assert!(!std::path::Path::new("/tmp/hq-should-not-exist").exists());
    }

    fn git(dir: &std::path::Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap())
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn git_pr_pushes_nothing_that_holds_a_credential() {
        let tmp = tempfile::tempdir().unwrap();
        let (origin, work) = (tmp.path().join("origin.git"), tmp.path().join("work"));
        for dir in [&origin, &work] {
            std::fs::create_dir_all(dir).unwrap();
        }
        git(&origin, &["init", "-q", "--bare", "-b", "main"]);
        git(&work, &["init", "-q", "-b", "feat"]);
        git(
            &work,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        let key = format!("ghp_{}", "aB3".repeat(12));
        std::fs::write(work.join("a.txt"), format!("{key}\n")).unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "one"]);
        // Taken out again: the first commit would still carry it.
        std::fs::write(work.join("a.txt"), "none\n").unwrap();
        git(&work, &["commit", "-q", "-a", "-m", "two"]);
        let err = GitPrTool
            .execute(json!({"title": "Add", "folder": work.to_str().unwrap()}))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("nothing was pushed"), "{err}");
        assert!(err.contains("a.txt") && !err.contains(&key), "{err}");
        assert_eq!(
            std::fs::read_dir(origin.join("refs/heads"))
                .unwrap()
                .count(),
            0
        );
    }

    /// Two paths with one outside the work tree turn `git diff` into `--no-index`, which prints
    /// any file the HQ user can read: through a connector, that was HQ's own config.
    #[tokio::test]
    async fn git_diff_does_not_print_files_outside_the_repository() {
        let root = tempfile::tempdir().unwrap();
        let secret = root.path().join("secret.txt");
        std::fs::write(&secret, "the-secret-value\n").unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "."]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();

        let secret = secret.to_str().unwrap();
        for files in [
            json!(["/dev/null", secret]),
            json!(["a.txt", "/dev/null"]),
            json!(["/dev/null", "../secret.txt"]),
            json!(["a.txt", ":(top)../secret.txt"]),
        ] {
            let out = diff_in(Some(&repo), &json!({ "files": files }))
                .await
                .unwrap();
            assert!(out["error"].is_string(), "{files}: {out}");
            assert!(!out.to_string().contains("the-secret-value"), "{files}");
        }
        // A ref is only ever a revision, never one of two paths.
        let out = diff_in(
            Some(&repo),
            &json!({ "ref": "/dev/null", "files": ["a.txt"] }),
        )
        .await
        .unwrap();
        assert!(!out.to_string().contains("one"), "{out}");

        // Outside any repository, two relative paths would be compared as plain files.
        let loose = root.path().join("loose");
        std::fs::create_dir(&loose).unwrap();
        std::fs::write(loose.join("x"), "the-secret-value\n").unwrap();
        std::fs::write(loose.join("y"), "other\n").unwrap();
        let out = diff_in(Some(&loose), &json!({ "files": ["x", "y"] }))
            .await
            .unwrap();
        assert!(out["error"].is_string(), "{out}");
        assert!(!out.to_string().contains("the-secret-value"));
    }

    #[tokio::test]
    async fn git_diff_still_shows_changes_inside_the_repository() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "."]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        let out = diff_in(Some(&repo), &json!({ "files": ["./a.txt"] }))
            .await
            .unwrap();
        assert!(out["diff"].as_str().unwrap().contains("+two"), "{out}");
        let staged = diff_in(Some(&repo), &json!({ "staged": true }))
            .await
            .unwrap();
        assert!(
            staged["diff"].as_str().unwrap().contains("+one"),
            "{staged}"
        );
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[test]
    fn the_folder_argument_is_a_real_absolute_folder_or_nothing() {
        assert_eq!(folder_arg(&json!({})).unwrap(), None);
        assert_eq!(folder_arg(&json!({"folder": "  "})).unwrap(), None);
        assert!(folder_arg(&json!({"folder": "relative/dir"})).is_err());
        assert!(folder_arg(&json!({"folder": "/definitely/not/here"})).is_err());
        let dir = tempfile::tempdir().unwrap();
        let got = folder_arg(&json!({"folder": dir.path().to_string_lossy()}))
            .unwrap()
            .unwrap();
        assert_eq!(got, std::fs::canonicalize(dir.path()).unwrap());
        // A file is not a folder.
        let file = dir.path().join("f");
        std::fs::write(&file, "x").unwrap();
        assert!(folder_arg(&json!({"folder": file.to_string_lossy()})).is_err());
    }

    /// The commit lands in the folder named, not in the directory HQ itself runs in.
    #[tokio::test]
    async fn git_commit_commits_in_the_named_folder() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .current_dir(&repo)
                .args(args)
                .env("GIT_CEILING_DIRECTORIES", root.path())
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "."]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        let out = GitCommitTool
            .execute(json!({
                "message": "first",
                "all": true,
                "folder": repo.to_string_lossy(),
            }))
            .await
            .unwrap();
        // Identity comes from the environment of the test process; a machine with none set still
        // proves the folder was used when the error comes from that repository.
        let said = out.to_string();
        assert!(
            out["success"] == true || said.contains("identity") || said.contains("user."),
            "{said}"
        );
        let staged = std::process::Command::new("git")
            .current_dir(&repo)
            .args(["status", "--short"])
            .env("GIT_CEILING_DIRECTORIES", root.path())
            .output()
            .unwrap();
        // `add -A` ran in the named folder: the file is staged or committed there.
        let status = String::from_utf8_lossy(&staged.stdout).to_string();
        assert!(!status.contains("??"), "{status}");
    }
}
