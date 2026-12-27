//! What a helper's branch may not carry into a public repository: the owner's private words, and
//! an author address that is a real mailbox. A private repository keeps its own names and
//! addresses, so there these checks say nothing.
//!
//! The push runs with the repository's hooks off (an agent could have written them), so what the
//! hooks would have caught has to be caught here, before anything leaves: GitHub keeps every commit
//! it was ever given, a deleted branch's too.

use super::{
    Change, MAX_HISTORY_BLOBS, REMOTE, STATUS_DELETED, blob_text, changes_in, refuse, repo_commits,
};
use crate::worktree::{WorktreeError, git};
use hq_core::private_words::{PrivateWords, is_public_address, reads_as_text};
use hq_core::publish_check::{env_secrets, holds_secret, repo_slug_of_url};
use std::path::Path;
use std::process::{Command, Stdio};

/// Set in the owner's own git configuration (never read from the repository, which the agent can
/// write) when they do publish their mailbox: `git config --global hq.allowPublicEmail true`.
const ALLOW_ADDRESS: &str = "hq.allowPublicEmail";

/// The owner's private words, or why they cannot be used.
type Words = Result<PrivateWords, String>;

/// The checks for a pull request made outside [`super::publish`] (`git_pr`), which carries no
/// other: its texts and, when it pushes first, every commit `origin` is not known to have. Each is
/// read for a credential, and then held to [`check`].
pub fn check_outgoing(
    path: &Path,
    texts: &[(&str, &str)],
    push: bool,
) -> Result<(), WorktreeError> {
    let gh = hq_sandbox::trusted_program("gh");
    outgoing(path, texts, push, gh.as_deref(), PrivateWords::load())
}

pub(super) fn outgoing(
    path: &Path,
    texts: &[(&str, &str)],
    push: bool,
    gh: Option<&Path>,
    words: Words,
) -> Result<(), WorktreeError> {
    let secrets = env_secrets();
    if let Some((what, _)) = texts.iter().find(|(_, t)| holds_secret(t, &secrets)) {
        return refuse(format!("{what} holds something shaped like a credential"));
    }
    let commits = if push {
        repo_commits(path, &["HEAD", "--not", &format!("--remotes={REMOTE}")])?
    } else {
        Vec::new()
    };
    let mut seen = 0usize;
    for commit in &commits {
        let short = commit.get(..10).unwrap_or(commit);
        if holds_secret(&git(path, &["log", "-1", "--format=%B", commit])?, &secrets) {
            return refuse(format!(
                "the message of commit {short} holds something shaped like a credential"
            ));
        }
        for c in changes_in(path, commit)? {
            seen += 1;
            if seen > MAX_HISTORY_BLOBS {
                return refuse("the commits carry too many files to check; push smaller pieces");
            }
            // A file that already held one (a test's made-up key) can still be edited.
            if c.status != STATUS_DELETED
                && c.mode != super::MODE_SUBMODULE
                && holds_secret(&blob_text(path, &c.sha)?, &secrets)
                && !holds_secret(&old_text(path, &c)?, &secrets)
            {
                return refuse(format!(
                    "{} in commit {short} holds something shaped like a credential",
                    c.path
                ));
            }
        }
    }
    let url = git(path, &["remote", "get-url", REMOTE]).ok();
    let slug = url
        .and_then(|u| repo_slug_of_url(&u))
        .unwrap_or_else(|| "this repository".into());
    check(path, &commits, &slug, texts, gh, words)
}

/// The checks above for `commits` and the texts that go with them. `gh` tells whether `slug` is public, asked only
/// when there is something to refuse with; a repository it cannot tell about counts as public.
pub(super) fn check(
    path: &Path,
    commits: &[String],
    slug: &str,
    texts: &[(&str, &str)],
    gh: Option<&Path>,
    words: Words,
) -> Result<(), WorktreeError> {
    let words = words.map(|w| w.for_repo(slug));
    let mut mailbox = None;
    for commit in commits {
        let who = git(path, &["log", "-1", "--format=%ae%n%ce", commit])?;
        if !(who.lines().count() == 2 && who.lines().all(is_public_address)) {
            mailbox = Some(commit);
            break;
        }
    }
    let mailbox = mailbox.filter(|_| !address_allowed());
    if mailbox.is_none() && words.as_ref().is_ok_and(PrivateWords::is_empty) {
        return Ok(());
    }
    if is_private(gh, slug) == Some(true) {
        return Ok(());
    }
    if let Some(commit) = mailbox {
        return refuse(format!(
            "{slug} is public and commit {} names an author or committer address that is not a GitHub \
             no-reply one. Set `git config user.email` to the owner's no-reply address, then \
             `git rebase {REMOTE}/HEAD --exec 'git commit --amend --no-edit --reset-author'`",
            commit.get(..10).unwrap_or(commit)
        ));
    }
    let words = words.map_err(|e| {
        WorktreeError::Refused(format!("{slug} is public and {e}; the owner has to fix it"))
    })?;
    let no = |what: String| {
        refuse(format!(
            "{slug} is public and {what} holds a word from the owner's private list (a person, a \
             company, this machine) or the wording of one of their tasks. Take it out of every commit"
        ))
    };
    if let Some((what, _)) = texts.iter().find(|(_, t)| words.found_in(t)) {
        return no(what.to_string());
    }
    for commit in commits {
        let short = commit.get(..10).unwrap_or(commit);
        if words.found_in(&git(path, &["log", "-1", "--format=%B", commit])?) {
            return no(format!("the message of commit {short}"));
        }
        for c in changes_in(path, commit)?
            .iter()
            .filter(|c| c.status != STATUS_DELETED && c.mode != super::MODE_SUBMODULE)
        {
            if words.found_in(&c.path) {
                return no(format!("a file name in commit {short}"));
            }
            if reads_as_text(&c.path) && words.added(&old_text(path, c)?, &blob_text(path, &c.sha)?)
            {
                return no(format!("{} in commit {short}", c.path));
            }
        }
    }
    Ok(())
}

fn old_text(path: &Path, c: &Change) -> Result<String, WorktreeError> {
    if c.old_sha.chars().all(|d| d == '0') {
        return Ok(String::new());
    }
    blob_text(path, &c.old_sha)
}

fn address_allowed() -> bool {
    Command::new(crate::host_git::program())
        .args(["config", "--global", "--type=bool", ALLOW_ADDRESS])
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| o.stdout.trim_ascii() == b"true")
}

/// What GitHub says, or `None` when it cannot be asked.
fn is_private(gh: Option<&Path>, slug: &str) -> Option<bool> {
    let out = Command::new(gh?)
        .args(["api", &format!("repos/{slug}"), "--jq", ".private"])
        .current_dir(std::env::temp_dir())
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    match out.stdout.trim_ascii() {
        b"true" if out.status.success() => Some(true),
        b"false" if out.status.success() => Some(false),
        _ => None,
    }
}
