//! What a repository says about itself, read on the computer it is on: where `origin` pushes to and
//! what is checked out. A command that writes the checked-out branch, a push and a pull request are
//! judged by these (`crate::charter::classify_in`). The hub may be another computer than the one
//! the command names, so its own disk says nothing about that folder.

use hq_core::publish_check::repo_slug_of_url;
use hq_tool_api::util::arg_str;
use serde_json::Value;

use super::outbound::{GitOut, run_git};
use crate::agent_host::blocking;

/// What is checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    Branch(String),
    /// No branch, or one being rebased, which `git rebase --continue` moves when it ends.
    Detached {
        rebasing: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFacts {
    /// `<owner>/<repo>` of the one address `origin` pushes to. `None` without a single plain one.
    pub repo: Option<String>,
    pub head: Head,
}

impl RepoFacts {
    /// The branch a commit, a merge or the end of a rebase would move. `None` when it moves none.
    pub fn moves(&self) -> Option<&str> {
        match &self.head {
            Head::Branch(b) => Some(b),
            Head::Detached { rebasing } => rebasing.as_deref(),
        }
    }
}

/// The facts for the folder `args` works in, or `None` when the computer could not say.
pub async fn read(args: &Value) -> Option<RepoFacts> {
    let folder = super::walk_away::folder(args);
    #[cfg(any(test, feature = "test-support"))]
    if let Some(told) = testing::told(&arg_str(args, "host"), &folder) {
        return told;
    }
    let named = arg_str(args, "host").trim().to_string();
    blocking(move || {
        let host = crate::agent_host::host(Some(&named)).ok()?;
        facts(&mut |a| run_git(&host, &folder, a))
    })
    .await
    .ok()
    .flatten()
}

/// The facts from git's own answers; `git` runs one read-only call in the folder.
fn facts(git: &mut dyn FnMut(&[&str]) -> Option<GitOut>) -> Option<RepoFacts> {
    let head = git(&["symbolic-ref", "--quiet", "HEAD"])?;
    let head = match head.code {
        Some(0) => Head::Branch(head.text.trim().strip_prefix("refs/heads/")?.to_string()),
        Some(1) => {
            let status = git(&["status", "--untracked-files=no", "--ignore-submodules"])?;
            if status.code != Some(0) {
                return None;
            }
            Head::Detached {
                rebasing: rebased_branch(&status.text)?,
            }
        }
        _ => return None,
    };
    let urls = git(&["remote", "get-url", "--push", "--all", "origin"])?;
    let mut lines = urls.text.lines().map(str::trim).filter(|l| !l.is_empty());
    let repo = match (urls.code, lines.next(), lines.next()) {
        (Some(0), Some(url), None) => repo_slug_of_url(url),
        _ => None,
    };
    Some(RepoFacts { repo, head })
}

/// The branch `git status` says is being rebased: `Some(None)` when none is, `None` when one is
/// and its name could not be read (another language, a detached head rebased).
fn rebased_branch(status: &str) -> Option<Option<String>> {
    const NAMED: &str = "rebasing branch '";
    if let Some((_, rest)) = status.split_once(NAMED) {
        return Some(Some(rest.split_once('\'')?.0.to_string()));
    }
    // "HEAD detached at", "Not currently on any branch": plain English and no rebase in it.
    let first = status.lines().next().unwrap_or_default();
    let plain = first.starts_with("HEAD detached") || first.starts_with("Not currently on any");
    (plain && !status.contains("rebas")).then_some(None)
}

/// Answers for tests, which have no computer to ask.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::{Head, RepoFacts};
    use std::sync::Mutex;

    static TOLD: Mutex<Vec<(String, String, Option<RepoFacts>)>> = Mutex::new(Vec::new());

    /// Makes [`super::read`] answer `facts` for `folder` on `host` in this process.
    pub fn set(host: &str, folder: &str, facts: Option<RepoFacts>) {
        let mut all = TOLD.lock().unwrap();
        all.retain(|(h, f, _)| (h.as_str(), f.as_str()) != (host, folder));
        all.push((host.into(), folder.into(), facts));
    }

    /// What was set, or else what a checkout on this disk says, so a test can make a folder.
    pub(super) fn told(host: &str, folder: &str) -> Option<Option<RepoFacts>> {
        let all = TOLD.lock().unwrap();
        if let Some((_, _, facts)) = all.iter().find(|(h, f, _)| h == host && f == folder) {
            return Some(facts.clone());
        }
        crate::charter::git_facts(std::path::Path::new(folder)).map(|f| {
            Some(RepoFacts {
                repo: Some(f.repo),
                head: Head::Branch(f.branch),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(answers: &[(&str, i32, &str)]) -> Option<RepoFacts> {
        facts(&mut |args| {
            let (_, code, text) = answers.iter().find(|(a, _, _)| args[0] == *a)?;
            Some(GitOut {
                code: Some(*code),
                text: text.to_string(),
                cut: false,
            })
        })
    }

    #[test]
    fn a_branch_and_the_one_place_origin_pushes_to_are_read() {
        let f = asked(&[
            ("symbolic-ref", 0, "refs/heads/feat/x\n"),
            ("remote", 0, "git@github.com:acme/app.git\n"),
        ])
        .unwrap();
        assert_eq!(f.repo.as_deref(), Some("acme/app"));
        assert_eq!(f.moves(), Some("feat/x"));
        // Two push addresses, or none, name no repository.
        for (code, text) in [
            (
                0,
                "https://github.com/acme/app\nhttps://example.com/x/y.git\n",
            ),
            (2, ""),
        ] {
            let f = asked(&[
                ("symbolic-ref", 0, "refs/heads/x\n"),
                ("remote", code, text),
            ])
            .unwrap();
            assert_eq!(f.repo, None);
        }
    }

    #[test]
    fn a_rebase_names_the_branch_it_will_move_and_a_plain_detached_head_moves_none() {
        let on = |status: &str| {
            asked(&[
                ("symbolic-ref", 1, ""),
                ("status", 0, status),
                ("remote", 0, "https://github.com/acme/app.git"),
            ])
        };
        let rebasing = on(
            "interactive rebase in progress; onto 1234567\nYou are currently rebasing branch 'main' on '1234567'.\n",
        );
        assert_eq!(rebasing.unwrap().moves(), Some("main"));
        assert_eq!(on("HEAD detached at 1234567\n").unwrap().moves(), None);
        // A rebase it cannot name, or words it does not know: no answer, so the owner decides.
        assert_eq!(
            on("rebase in progress; onto 1234567\nYou are currently rebasing.\n"),
            None
        );
        assert_eq!(on("HEAD losgelöst bei 1234567\n"), None);
    }

    #[test]
    fn a_folder_that_is_no_repository_has_no_facts() {
        assert_eq!(asked(&[("symbolic-ref", 128, "")]), None);
        assert_eq!(asked(&[]), None);
    }
}
