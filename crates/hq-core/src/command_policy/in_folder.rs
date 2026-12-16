//! Commands a policy allows only inside the session's folder.
//!
//! A file edit inside the folder is allowed (`edits: folder`), so a command that does no more than
//! an edit there (`mkdir`, `touch`, `cp`, `mv` on paths inside it) asks no more of the owner. The
//! patterns of `allow` name leading words only and cannot look at a path, so these commands are
//! listed apart (`in_folder`) and judged here, with the session's folder in hand. Anything this
//! cannot read with certainty is left to the owner: a path that leaves the folder or cannot be
//! placed (`$HOME`, `~`, a substitution), a flag it does not know, a redirect, or a `cd` earlier
//! in the line that would change where a relative path points.

use super::{Command, Edits, Line, Policy, REVIEWER, within};
use std::path::{Component, Path};

/// Where a command runs: the session's folder, the directory it is in when that is known, and the
/// parent repository's git common-dir when running in a linked worktree.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub folder: &'a str,
    pub base: Option<&'a str>,
    pub git_common_dir: Option<&'a str>,
}

/// Read-only git inspection subcommands a `reviewer` session may run against its parent
/// repository's git common-dir.
pub(super) const REVIEWER_GIT_INSPECT: &[&str] =
    &["show", "diff", "log", "rev-parse", "merge-base"];

/// Result of checking `-C` / `--git-dir` / `--work-tree` targets and flags on a `git` command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GitTargetCheck {
    /// No outside git target or dangerous flag: judge the command normally.
    InFolder,
    /// Read-only git inspection against the parent repo git common-dir under `reviewer`.
    AllowedCommonDir(&'static str),
    /// Targets a path outside the session folder or uses a flag that can read/write outside it.
    Outside,
}

/// Flags on `git` subcommands that can read arbitrary files outside the worktree, write files, or
/// execute external diff/textconv programs.
pub(super) fn has_dangerous_git_flag(cmd: &Command) -> bool {
    cmd.rest.iter().any(|a| {
        a == "--no-index"
            || a == "--ext-diff"
            || a == "--textconv"
            || a == "--output"
            || a.starts_with("--output=")
            || a == "-O"
            || a.starts_with("-O")
    })
}

/// Whether `arg` (after stripping any leading git magic pathspec prefix like `:(top)`) points
/// outside `place.folder`.
fn pathspec_outside(arg: &str, place: Place<'_>) -> bool {
    let raw = if let Some(rest) = arg.strip_prefix(':') {
        if let Some(after_paren) = rest.strip_prefix('(').and_then(|s| s.split_once(')')) {
            after_paren.1
        } else {
            rest.trim_start_matches(['/', '!', '^'])
        }
    } else {
        arg
    };
    if raw.is_empty() {
        return false;
    }
    if raw.starts_with('~') || raw.contains(['$', '`', '\n']) {
        return true;
    }
    !within(raw, place.folder, place.base)
}

/// True when any positional argument or `--` pathspec on a `git` command points outside
/// `place.folder`. Revision ranges like `main..HEAD` and `HEAD~1` are not paths and pass.
fn has_outside_git_path(cmd: &Command, place: Place<'_>) -> bool {
    let mut after_double_dash = false;
    for arg in cmd.words.iter().skip(2).chain(cmd.rest.iter()) {
        if !after_double_dash {
            if arg == "--" {
                after_double_dash = true;
                continue;
            }
            if arg.starts_with('-') {
                continue;
            }
            if arg.starts_with('~') || arg.contains(['$', '`', '\n']) {
                return true;
            }
            let is_path_candidate = arg.starts_with('/')
                || Path::new(arg)
                    .components()
                    .any(|c| matches!(c, Component::ParentDir));
            if is_path_candidate && !within(arg, place.folder, place.base) {
                return true;
            }
        } else if pathspec_outside(arg, place) {
            return true;
        }
    }
    false
}

/// Whether `target` points at `common_dir` (or inside it). Parent working-tree roots are
/// intentionally rejected so `-C <parent repo root>` cannot inspect the owner's main worktree.
fn targets_git_common_dir(target: &str, common_dir: &str, base: Option<&str>) -> bool {
    !target.is_empty() && !common_dir.is_empty() && within(target, common_dir, base)
}

/// Checks whether a `git` command's `-C` / `--git-dir` / `--work-tree` targets, flags, and path
/// arguments stay inside the session folder, or qualify as read-only inspection against the parent
/// repo git common-dir under the `reviewer` policy.
pub(super) fn check_git_targets(
    policy: &Policy,
    cmd: &Command,
    place: Place<'_>,
) -> GitTargetCheck {
    if has_dangerous_git_flag(cmd) || has_outside_git_path(cmd, place) {
        return GitTargetCheck::Outside;
    }
    if cmd.git_targets.is_empty()
        || cmd
            .git_targets
            .iter()
            .all(|t| within(t, place.folder, place.base))
    {
        return GitTargetCheck::InFolder;
    }
    let Some(common_dir) = place.git_common_dir.filter(|d| !d.is_empty()) else {
        return GitTargetCheck::Outside;
    };
    if policy.name != REVIEWER
        || cmd.git_config_override
        || cmd.git_has_work_tree
        || cmd.has_output_redirect
        || cmd.elevated
        || cmd.wrapped
    {
        return GitTargetCheck::Outside;
    }
    let Some(subcmd) = cmd
        .words
        .first()
        .filter(|w| w.as_str() == "git")
        .and_then(|_| cmd.words.get(1).map(String::as_str))
        .and_then(|sub| REVIEWER_GIT_INSPECT.iter().copied().find(|&ok| ok == sub))
    else {
        return GitTargetCheck::Outside;
    };
    let all_allowed = cmd.git_targets.iter().all(|t| {
        within(t, place.folder, place.base) || targets_git_common_dir(t, common_dir, place.base)
    });
    if all_allowed {
        GitTargetCheck::AllowedCommonDir(subcmd)
    } else {
        GitTargetCheck::Outside
    }
}

/// The commands whose paths are all of their arguments that are not flags.
const KNOWN: &[&str] = &["mkdir", "touch", "cp", "mv"];

/// Flags that change nothing about which paths are touched. Never `-t` or `-T` (a target
/// directory), `-s` or `-l` (links), `-m` (a value that is not a path) or a long flag.
const SAFE_FLAGS: &str = "pvnfiraRuc";

/// Whether `entry` is a command this module knows how to read the paths of.
pub(super) fn validate(entry: &str) -> Result<(), String> {
    if KNOWN.contains(&entry) {
        Ok(())
    } else {
        Err(format!(
            "'{entry}' cannot be limited to the session's folder; the commands that can are {}",
            KNOWN.join(", ")
        ))
    }
}

/// Whether `cmd`, one command of `line` (`text`), is on the policy's `in_folder` list and names
/// only paths inside the folder of `place`.
pub(super) fn allows(
    policy: &Policy,
    cmd: &Command,
    line: &Line,
    text: &str,
    place: Option<Place<'_>>,
) -> bool {
    let Some(place) = place else { return false };
    if !policy.in_folder.iter().any(|c| *c == cmd.words[0])
        || !KNOWN.contains(&cmd.words[0].as_str())
    {
        return false;
    }
    if policy.edits == Edits::Deny || cmd.elevated || cmd.wrapped || line.hidden {
        return false;
    }
    // Output may go anywhere, and a cd moves where a relative path points.
    if text.contains(['>', '<'])
        || line
            .commands
            .iter()
            .any(|c| matches!(c.words[0].as_str(), "cd" | "pushd" | "popd"))
    {
        return false;
    }
    let mut paths = 0;
    for arg in cmd.words[1..].iter().chain(&cmd.rest) {
        if let Some(flags) = arg.strip_prefix('-').filter(|f| !f.is_empty()) {
            if flags.starts_with('-') || !flags.chars().all(|c| SAFE_FLAGS.contains(c)) {
                return false;
            }
            continue;
        }
        if arg.is_empty() || arg.contains(['$', '`', '~', '\n']) {
            return false;
        }
        if !within(arg, place.folder, place.base) {
            return false;
        }
        paths += 1;
    }
    paths > 0
}

#[cfg(test)]
mod tests {
    use super::super::{BUILDER, Decision, resolve};
    use super::*;
    use std::collections::BTreeMap;

    const FOLDER: &str = "/work/app";

    fn builder() -> Policy {
        resolve(BUILDER, &BTreeMap::new()).unwrap().unwrap()
    }

    fn at(p: &Policy, cmd: &str) -> &'static str {
        let place = Place {
            folder: FOLDER,
            base: Some(FOLDER),
            git_common_dir: None,
        };
        p.decide_in(cmd, Some(place)).as_str()
    }

    #[test]
    fn file_commands_inside_the_folder_ask_nothing_more_than_an_edit_there() {
        let b = builder();
        for ok in [
            "mkdir -p target/out",
            "mkdir /work/app/docs/new",
            "touch notes.txt",
            "cp -r src/a src/b",
            "mv old.txt new.txt",
            "mkdir out && cargo build",
            "cp Cargo.toml /work/app/Cargo.toml.bak",
        ] {
            assert_eq!(at(&b, ok), "allow", "{ok}");
        }
    }

    #[test]
    fn a_path_that_leaves_the_folder_or_cannot_be_placed_goes_to_the_owner() {
        let b = builder();
        for asks in [
            "mkdir /etc/x",
            "touch ../elsewhere",
            "cp secrets.txt /tmp/leak",
            "cp /home/me/.ssh/id_ed25519 key",
            "mv a.txt ~/a.txt",
            "mkdir $HOME/x",
            "mkdir \"$(pwd)/x\"",
            "touch `pwd`/x",
            "mkdir",
            "cp -t /tmp a.txt",
            "cp --target-directory=/tmp a.txt",
            "mkdir -m 755 x",
            "cp -s a.txt b.txt",
            "touch a > /etc/hosts",
            "cd /tmp && touch a",
            "cd .. && mkdir x",
            "sudo mkdir x",
            "nice mkdir x",
        ] {
            assert_eq!(at(&b, asks), "escalate", "{asks}");
        }
    }

    #[test]
    fn without_a_folder_the_command_goes_to_the_owner() {
        let b = builder();
        assert_eq!(b.decide("mkdir out").as_str(), "escalate");
    }

    #[test]
    fn a_deny_still_wins_and_a_policy_without_edits_allows_none_of_it() {
        let mut p = builder();
        p.deny.push("mkdir".into());
        assert_eq!(at(&p, "mkdir out"), "deny");
        let mut p = builder();
        p.edits = Edits::Deny;
        assert_eq!(at(&p, "mkdir out"), "escalate");
        let verifier = resolve("verifier", &BTreeMap::new()).unwrap().unwrap();
        assert_eq!(at(&verifier, "mkdir out"), "deny");
    }

    #[test]
    fn the_rule_names_what_allowed_it_and_the_list_is_checked() {
        let b = builder();
        let place = Place {
            folder: FOLDER,
            base: None,
            git_common_dir: None,
        };
        match b.decide_in("touch a", Some(place)) {
            Decision::Allow { rule } => assert!(rule.contains("touch"), "{rule}"),
            other => panic!("{other:?}"),
        }
        let bad = BTreeMap::from([(
            "mine".to_string(),
            super::super::PolicyConfig {
                in_folder: vec!["rm".into()],
                ..Default::default()
            },
        )]);
        assert!(resolve("mine", &bad).unwrap_err().contains("'rm'"));
    }

    #[test]
    fn a_narrower_policy_cannot_start_a_worker_that_may_do_more() {
        let b = builder();
        let mut narrow = builder();
        narrow.in_folder.clear();
        assert!(narrow.no_wider_than(&b));
        assert!(
            !b.no_wider_than(&narrow),
            "the worker could mkdir, the lead could not"
        );
    }

    #[test]
    fn reviewer_allows_readonly_git_inspection_against_parent_common_dir() {
        let reviewer = resolve(REVIEWER, &BTreeMap::new()).unwrap().unwrap();
        let builder = builder();
        let place = Place {
            folder: "/work/wt/hs-rev-1",
            base: Some("/work/wt/hs-rev-1"),
            git_common_dir: Some("/work/repo/.git"),
        };

        for ok in [
            "git show HEAD",
            "git diff main..HEAD -- src/lib.rs",
            "git log -n 5 --oneline",
            "git rev-parse --git-common-dir",
            "git merge-base main HEAD",
            "git -C /work/wt/hs-rev-1 diff --stat",
            "git --git-dir=/work/repo/.git show HEAD",
            "git --git-dir /work/repo/.git diff main..HEAD",
            "git --git-dir=/work/repo/.git diff main..HEAD -- src/lib.rs",
            "git --git-dir=/work/repo/.git log -n 5 --oneline",
            "git --git-dir=/work/repo/.git rev-parse HEAD",
            "git --git-dir=/work/repo/.git merge-base main HEAD",
            "git -C /work/repo/.git show abc123",
            "git --git-dir=/work/repo/.git diff --stat && cargo test -p hq-core",
        ] {
            assert_eq!(
                reviewer.decide_in(ok, Some(place)).as_str(),
                "allow",
                "{ok}"
            );
        }

        // Outside writes, config overrides, redirects, dangerous diff flags, parent worktree `-C`,
        // outside path targets, other repos, and builder policy must escalate (and denies win).
        for escalates in [
            "git --git-dir=/work/repo/.git commit -m nope",
            "git -C /work/repo add .",
            "git --git-dir=/work/repo/.git branch evil",
            "git --git-dir=/work/repo/.git diff --no-index /etc/passwd /etc/hosts",
            "git diff --no-index /etc/passwd /etc/hosts",
            "git --git-dir=/work/repo/.git diff -O/etc/passwd main..HEAD",
            "git --git-dir=/work/repo/.git diff -O /etc/passwd main..HEAD",
            "git diff -O/etc/passwd",
            "git --git-dir=/work/repo/.git diff --output=/tmp/leak",
            "git --git-dir=/work/repo/.git diff --output /tmp/leak main..HEAD",
            "git diff --output=/tmp/leak",
            "git --git-dir=/work/repo/.git diff --ext-diff main..HEAD",
            "git diff --ext-diff",
            "git --git-dir=/work/repo/.git show --textconv HEAD:README.md",
            "git diff --textconv",
            "git --git-dir=/work/repo/.git show HEAD > /tmp/leak",
            "git -c core.pager=evil --git-dir=/work/repo/.git log",
            "git --work-tree=/work/repo --git-dir=/work/repo/.git diff",
            "git --git-dir=/other/repo/.git show HEAD",
            "git -C /work/repo diff --stat",
            "git -C /work/repo log -n 5",
            "git -C /work/repo/src log",
            "git --git-dir=/work/repo/.git diff main..HEAD -- /etc/passwd",
            "git diff -- /etc/passwd",
            "git log -- ../other/secret.txt",
            "git diff /etc/passwd /etc/hosts",
            "git --git-dir=/work/repo/.git diff main..HEAD -- :(top)../../etc/passwd",
            "mkdir /work/repo/.git/nope",
        ] {
            assert_eq!(
                reviewer.decide_in(escalates, Some(place)).as_str(),
                "escalate",
                "{escalates}"
            );
        }
        assert_eq!(
            reviewer
                .decide_in("git --git-dir=/work/repo/.git push --force", Some(place))
                .as_str(),
            "deny"
        );
        assert_eq!(
            builder
                .decide_in("git --git-dir=/work/repo/.git show HEAD", Some(place))
                .as_str(),
            "escalate",
            "builder does not get parent common-dir inspection"
        );
        // Outside path reads and edits still escalate under reviewer.
        assert_eq!(
            reviewer
                .decide_path("/work/repo/.git/config", place.folder, place.base)
                .as_str(),
            "escalate"
        );
        assert_eq!(
            reviewer
                .decide_path("/etc/passwd", place.folder, place.base)
                .as_str(),
            "escalate"
        );
    }

    #[test]
    fn safely_chained_allowlisted_cargo_and_git_commands_are_judged_by_segment() {
        let b = builder();
        for ok in [
            "git status && cargo fmt --all --check && cargo clippy -p hq-core -- -D warnings && cargo test -p hq-core",
            "cargo +nightly fmt --check && cargo --locked test -p hq-core 2>&1 | tail -20",
            "git diff --stat && git log -n 3 --oneline && cargo check --offline",
        ] {
            assert_eq!(at(&b, ok), "allow", "{ok}");
        }
        assert_eq!(at(&b, "cargo test -p hq-core && git push"), "deny");
        assert_eq!(
            at(&b, "cargo test -p hq-core && curl https://example.com"),
            "escalate"
        );
        assert_eq!(
            at(&b, "cargo --config build.rustc-wrapper=evil test"),
            "escalate"
        );
    }
}
