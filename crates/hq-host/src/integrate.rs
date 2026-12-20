//! Folding one helper's branch into a team's integration branch (`worktree.integrate`).
//!
//! A team that works toward one pull request keeps an integration branch `hq/team-<id>` checked
//! out in a worktree of its own. When a member's branch is finished, this adds the member's work
//! to that branch as one commit on top of it. One commit with one parent, never a merge commit,
//! so the branch stays the straight line `publish` accepts. The merge is computed with
//! `git merge-tree`, which touches no working tree, and is then taken into the integration
//! worktree with a fast-forward, so the files, the index and the branch move together.
//!
//! Refused rather than guessed: an integration worktree with changes nobody committed, a branch
//! that is not one of HQ's own (`hq/*`), a merge that conflicts (the conflicting files are
//! reported and nothing moves). Merge drivers named by the repository never run (`host_git`).

use crate::worktree::{WORKTREES_DIR, WorktreeError, check_ours, current_branch, git};
use serde::Serialize;
use std::path::Path;
use std::process::Stdio;

/// Longest list of conflicting files reported, and longest commit message body kept.
const MAX_CONFLICTS: usize = 20;
const MAX_SUBJECTS: usize = 20;
const MAX_SUBJECT_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Outcome {
    /// The member's work is on the integration branch now, in `commit`.
    Merged {
        commit: String,
        /// Files the member's work changed on the integration branch.
        files: usize,
        /// Commits the member had that the integration branch did not.
        commits: u32,
    },
    /// Everything on the member's branch was already on the integration branch.
    Already,
    /// The two changed the same lines. Nothing moved; the member rebases onto the integration
    /// branch, settles these files and finishes again.
    Conflict { files: Vec<String> },
}

fn refuse<T>(why: impl Into<String>) -> Result<T, WorktreeError> {
    Err(WorktreeError::Refused(why.into()))
}

/// One of HQ's own branches: only these are folded in, so a team cannot be pointed at `main`
/// or at a branch somebody else owns.
fn check_hq_branch(name: &str) -> Result<(), WorktreeError> {
    if name.starts_with("hq/") && !name.contains("..") && !name.ends_with('/') {
        return Ok(());
    }
    refuse(format!("{name} is not one of HQ's branches (hq/...)"))
}

/// `git <args>` in `dir` with the merge drivers off, returning stdout and the exit code.
fn merge_git(
    dir: &Path,
    args: &[&str],
    identity: Option<&Identity>,
) -> Result<(String, i32), WorktreeError> {
    let mut cmd = crate::host_git::for_merge(dir).ok_or_else(|| {
        WorktreeError::Git("git could not read the repository's configuration".into())
    })?;
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(who) = identity {
        cmd.env("GIT_AUTHOR_NAME", &who.name)
            .env("GIT_AUTHOR_EMAIL", &who.email)
            .env("GIT_AUTHOR_DATE", &who.date)
            .env("GIT_COMMITTER_NAME", &who.name)
            .env("GIT_COMMITTER_EMAIL", &who.email);
    }
    let out = cmd
        .output()
        .map_err(|e| WorktreeError::Git(format!("git could not run: {e}")))?;
    let code = out.status.code().unwrap_or(-1);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if code != 0 && code != 1 {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
            .unwrap_or("git failed");
        return Err(WorktreeError::Git(line.to_string()));
    }
    Ok((text, code))
}

/// Who the squashed commit is by: the member's last commit, so the work keeps its author and no
/// name is made up here.
struct Identity {
    name: String,
    email: String,
    date: String,
}

fn identity_of(dir: &Path, commit: &str) -> Result<Identity, WorktreeError> {
    let line = git(dir, &["log", "-1", "--format=%an%x1f%ae%x1f%aI", commit])?;
    let mut parts = line.split('\u{1f}');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(name), Some(email), Some(date)) if !name.is_empty() && !email.is_empty() => {
            Ok(Identity {
                name: name.to_string(),
                email: email.to_string(),
                date: date.to_string(),
            })
        }
        _ => refuse("the member's last commit has no author to carry over"),
    }
}

/// The files `merge-tree` could not merge, from its conflicted-file lines
/// (`<mode> <object> <stage>\t<path>`) that come before the first blank line.
fn conflicted(stdout: &str) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for line in stdout.lines().skip(1) {
        if line.is_empty() {
            break;
        }
        let Some((_, path)) = line.split_once('\t') else {
            continue;
        };
        let clean: String = path.chars().filter(|c| !c.is_control()).collect();
        if !files.contains(&clean) {
            files.push(clean);
        }
        if files.len() >= MAX_CONFLICTS {
            break;
        }
    }
    files
}

/// Adds the work on `from` to the branch checked out in `path`, an integration worktree HQ made.
pub fn integrate(root: &Path, path: &Path, from: &str) -> Result<Outcome, WorktreeError> {
    let holder = root.join(WORKTREES_DIR).canonicalize()?;
    let path = path.canonicalize()?;
    check_ours(&holder, &path)?;
    check_hq_branch(from)?;
    let Some(into_branch) = current_branch(&path) else {
        return refuse("the integration worktree is not on a branch");
    };
    check_hq_branch(&into_branch)?;
    if into_branch == from {
        return refuse("a branch cannot be folded into itself");
    }
    if !git(&path, &["status", "--porcelain"])?.is_empty() {
        return refuse(
            "the integration worktree has changes nobody committed; nothing is folded in until it is clean",
        );
    }
    let into = git(&path, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let tip = git(
        &path,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{from}^{{commit}}"),
        ],
    )
    .or_else(|_| refuse(format!("there is no branch {from}")))?;
    if merge_git(&path, &["merge-base", "--is-ancestor", &tip, &into], None)?.1 == 0 {
        return Ok(Outcome::Already);
    }
    let base = git(&path, &["merge-base", &into, &tip])
        .or_else(|_| refuse(format!("{from} and {into_branch} share no history")))?;
    let range = format!("{into}..{tip}");
    let commits: u32 = git(&path, &["rev-list", "--count", &range])?
        .parse()
        .unwrap_or(0);

    let merge_base = format!("--merge-base={base}");
    let (stdout, code) = merge_git(
        &path,
        &[
            "merge-tree",
            "--write-tree",
            "--no-messages",
            &merge_base,
            &into,
            &tip,
        ],
        None,
    )?;
    if code == 1 {
        return Ok(Outcome::Conflict {
            files: conflicted(&stdout),
        });
    }
    let tree = stdout.lines().next().unwrap_or_default().trim().to_string();
    if tree.len() < 40 {
        return Err(WorktreeError::Git("merge-tree gave no tree".into()));
    }
    // Squashed work is never an ancestor of the branch it went into, so "already there" is read
    // from the result: a merge that changes nothing has the tree the branch already has.
    if git(
        &path,
        &["rev-parse", "--verify", &format!("{into}^{{tree}}")],
    )? == tree
    {
        return Ok(Outcome::Already);
    }

    let subjects = git(&path, &["log", "--format=%s", "--reverse", &range])?;
    let shown: Vec<String> = subjects
        .lines()
        .take(MAX_SUBJECTS)
        .map(|s| {
            let s: String = s.chars().filter(|c| !c.is_control()).collect();
            format!(
                "- {}",
                s.chars().take(MAX_SUBJECT_CHARS).collect::<String>()
            )
        })
        .collect();
    let message = format!("Add the work of {from}\n\n{}\n", shown.join("\n"));
    let who = identity_of(&path, &tip)?;
    let (made, _) = merge_git(
        &path,
        &["commit-tree", &tree, "-p", &into, "-m", &message],
        Some(&who),
    )?;
    let commit = made.trim().to_string();
    if commit.len() < 40 {
        return Err(WorktreeError::Git("commit-tree gave no commit".into()));
    }
    // Branch, index and files move together; a changed file in the way stops it, so nothing is lost.
    git(&path, &["merge", "--ff-only", "--quiet", &commit])?;
    let files = git(&path, &["diff", "--name-only", &into, &commit])?
        .lines()
        .count();
    Ok(Outcome::Merged {
        commit,
        files,
        commits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::{Base, add};
    use std::path::PathBuf;
    use std::process::Command;

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Dev One")
            .env("GIT_AUTHOR_EMAIL", "dev@example.com")
            .env("GIT_COMMITTER_NAME", "Dev One")
            .env("GIT_COMMITTER_EMAIL", "dev@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn write_commit(dir: &Path, file: &str, text: &str, message: &str) {
        let target = dir.join(file);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, text).unwrap();
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-q", "-m", message]);
    }

    struct Team {
        _tmp: tempfile::TempDir,
        repo: PathBuf,
        root: PathBuf,
        integration: PathBuf,
    }

    impl Team {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let repo = tmp.path().join("app");
            std::fs::create_dir_all(&repo).unwrap();
            run(&repo, &["init", "-q", "-b", "main"]);
            write_commit(&repo, "README.md", "one\n", "first");
            write_commit(&repo, "src/lib.rs", "fn a() {}\n", "lib");
            let root = tmp.path().join("HQ");
            std::fs::create_dir_all(&root).unwrap();
            let integration = add(
                &root,
                &repo,
                "team-t1",
                &Base::Branch {
                    name: "hq/team-t1".into(),
                    from: None,
                },
            )
            .unwrap()
            .path;
            Team {
                _tmp: tmp,
                repo,
                root,
                integration,
            }
        }

        /// A member's worktree on `hq/<name>`, started from the integration branch.
        fn member(&self, name: &str) -> PathBuf {
            add(
                &self.root,
                &self.repo,
                &format!("hs-{name}"),
                &Base::Branch {
                    name: format!("hq/{name}"),
                    from: Some("hq/team-t1".into()),
                },
            )
            .unwrap()
            .path
        }

        fn fold(&self, from: &str) -> Result<Outcome, WorktreeError> {
            integrate(&self.root, &self.integration, from)
        }
    }

    #[test]
    fn two_members_work_lands_as_two_single_parent_commits_in_the_integration_worktree() {
        let t = Team::new();
        let (a, b) = (t.member("a"), t.member("b"));
        write_commit(&a, "src/auth.rs", "fn auth() {}\n", "add auth");
        write_commit(&a, "src/auth.rs", "fn auth() { 1 }\n", "fix auth");
        write_commit(&b, "docs/api.md", "api\n", "document the api");

        let first = t.fold("hq/a").unwrap();
        let Outcome::Merged {
            commit,
            files,
            commits,
        } = &first
        else {
            panic!("{first:?}");
        };
        assert_eq!((*files, *commits), (1, 2));
        assert_eq!(run(&t.integration, &["rev-parse", "HEAD"]), *commit);
        assert!(
            t.integration.join("src/auth.rs").exists(),
            "files moved too"
        );
        assert_eq!(
            run(&t.integration, &["log", "-1", "--format=%an"]),
            "Dev One",
            "the member's author is kept"
        );
        let body = run(&t.integration, &["log", "-1", "--format=%B"]);
        assert!(
            body.contains("Add the work of hq/a")
                && body.contains("- add auth")
                && body.contains("- fix auth"),
            "{body}"
        );

        // The second member started before the first was folded in; its work still lands.
        assert!(matches!(
            t.fold("hq/b").unwrap(),
            Outcome::Merged { files: 1, .. }
        ));
        assert!(t.integration.join("docs/api.md").exists());
        assert!(t.integration.join("src/auth.rs").exists());
        assert_eq!(
            run(
                &t.integration,
                &["rev-list", "--merges", "--count", "main..HEAD"]
            ),
            "0",
            "no merge commit, so it can be published"
        );
        assert_eq!(run(&t.integration, &["status", "--porcelain"]), "");
    }

    #[test]
    fn folding_the_same_branch_again_changes_nothing() {
        let t = Team::new();
        let a = t.member("a");
        write_commit(&a, "x.txt", "x\n", "x");
        t.fold("hq/a").unwrap();
        let head = run(&t.integration, &["rev-parse", "HEAD"]);
        assert_eq!(t.fold("hq/a").unwrap(), Outcome::Already);
        assert_eq!(run(&t.integration, &["rev-parse", "HEAD"]), head);
    }

    #[test]
    fn a_member_that_keeps_working_after_a_fold_adds_only_its_new_work() {
        let t = Team::new();
        let a = t.member("a");
        write_commit(&a, "one.txt", "1\n", "one");
        t.fold("hq/a").unwrap();
        write_commit(&a, "two.txt", "2\n", "two");
        let Outcome::Merged { files, .. } = t.fold("hq/a").unwrap() else {
            panic!("the second commit should land");
        };
        assert_eq!(files, 1, "only what the integration branch lacked");
        assert!(t.integration.join("one.txt").exists() && t.integration.join("two.txt").exists());
    }

    #[test]
    fn a_conflict_names_the_files_and_moves_nothing() {
        let t = Team::new();
        let (a, b) = (t.member("a"), t.member("b"));
        write_commit(&a, "src/lib.rs", "fn a() { 1 }\n", "a edits lib");
        write_commit(&b, "src/lib.rs", "fn a() { 2 }\n", "b edits lib");
        t.fold("hq/a").unwrap();
        let head = run(&t.integration, &["rev-parse", "HEAD"]);
        let Outcome::Conflict { files } = t.fold("hq/b").unwrap() else {
            panic!("expected a conflict");
        };
        assert_eq!(files, ["src/lib.rs"]);
        assert_eq!(run(&t.integration, &["rev-parse", "HEAD"]), head);
        assert_eq!(run(&t.integration, &["status", "--porcelain"]), "");
    }

    #[test]
    fn a_dirty_integration_worktree_and_foreign_branches_are_refused() {
        let t = Team::new();
        let a = t.member("a");
        write_commit(&a, "x.txt", "x\n", "x");
        std::fs::write(t.integration.join("stray.txt"), "s").unwrap();
        let err = t.fold("hq/a").unwrap_err();
        assert!(
            err.message().contains("changes nobody committed"),
            "{}",
            err.message()
        );
        std::fs::remove_file(t.integration.join("stray.txt")).unwrap();
        for bad in [
            "main",
            "feature/x",
            "hq/team-t1",
            "hq/../main",
            "hq/nothing",
        ] {
            assert!(t.fold(bad).is_err(), "{bad}");
        }
        // Only a worktree HQ made can be the target.
        let err = integrate(&t.root, &t.repo, "hq/a").unwrap_err();
        assert_eq!(err.code(), "invalid");
    }

    #[test]
    fn a_merge_driver_the_repository_names_never_runs() {
        let t = Team::new();
        let marker = t._tmp.path().join("ran");
        run(
            &t.repo,
            &[
                "config",
                "merge.evil.driver",
                &format!("touch {}", marker.display()),
            ],
        );
        std::fs::write(t.repo.join(".gitattributes"), "*.rs merge=evil\n").unwrap();
        run(&t.repo, &["add", "-A"]);
        run(&t.repo, &["commit", "-q", "-m", "attributes"]);
        run(&t.integration, &["merge", "--ff-only", "-q", "main"]);
        let (a, b) = (t.member("a"), t.member("b"));
        write_commit(&a, "src/lib.rs", "fn a() { 1 }\n", "a");
        write_commit(&b, "src/lib.rs", "fn a() { 2 }\n", "b");
        t.fold("hq/a").unwrap();
        let outcome = t.fold("hq/b").unwrap();
        assert!(matches!(outcome, Outcome::Conflict { .. }), "{outcome:?}");
        assert!(!marker.exists(), "the repository's own merge command ran");
    }
}
