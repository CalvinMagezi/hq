//! Which `host_run` commands walk-away mode runs with no card beyond the workspace kinds of
//! `class.rs` (`hq_core::walk_away`, `docs/security/WALK_AWAY.md`).
//!
//! Walk-away carries on without asking inside the owner's own work: builds, tests, installs from a
//! project's lockfile, a script of the project, codegen, git work on a feature branch and a push of
//! one, forced after a rebase. What it never covers is decided here by shape, not by intent:
//!
//! - a push to a default or release branch, or any push with a refspec, a delete, another remote;
//! - anything that publishes, deploys, releases or signs in (`publish`, `deploy`, `release`,
//!   `login`, `token`...), or reaches a person or a host (`ssh`, `curl`, `wget`, `rsync`, `nc`);
//! - `sudo`, a shell string (`sh -c`), an interpreter given code (`python -c`), a package runner
//!   that fetches and runs code (`npx`, `dlx`), and the system package managers;
//! - any path that leaves the project folder (an absolute path, `~`, `..`), alone or after `=`;
//! - a delete, a move or a copy, `git reset --hard` and `git clean`, unless a restore point is
//!   taken first (`restore.rs`): they are [`Kind::Reversible`], run only with one, and otherwise
//!   do not run at all (the host refuses a path git ignores, a nested repository, the repository's
//!   own `.git`, or more than it keeps);
//! - git on a default or release branch (commit, rebase, merge...), because that is the floor.
//!
//! Only the owner's walk-away charter reads this (`hq_tools::charter::classify_in`), and not once
//! the chat has read outside text.

use serde_json::Value;

use super::probe::{inside_path, plain, plain_cwd};

/// What a walk-away covers of a command, beyond a workspace kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// A build, test, install, script or git step inside the project folder.
    Command,
    /// A push of a feature branch to `origin`; `force` after a rebase.
    Push { branch: String, force: bool },
    /// A delete, move or copy of paths inside the folder, `git reset --hard` or `git clean`: runs
    /// only when the host has taken a restore point first. `paths` are the words it touches,
    /// which the host checks.
    Reversible { paths: Vec<String> },
}

/// Words that publish, deploy, sign in or reach out, wherever they stand in the command.
const NEVER: &[&str] = &[
    "sudo",
    "su",
    "doas",
    "ssh",
    "scp",
    "sftp",
    "rsync",
    "nc",
    "ncat",
    "curl",
    "wget",
    "publish",
    "deploy",
    "release",
    "login",
    "logout",
    "adduser",
    "token",
    "yank",
    "unpublish",
    "deprecate",
    "owner",
    "eval",
    "exec",
    "dlx",
    "npx",
    "bunx",
    "pnpx",
];

const MAX_WORDS: usize = 24;

fn words(args: &Value) -> Option<Vec<&str>> {
    let v: Vec<&str> = args
        .get("argv")?
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<_>>()?;
    (!v.is_empty()
        && v.len() <= MAX_WORDS
        && v.iter()
            .all(|w| w.len() <= 300 && !w.chars().any(char::is_control)))
    .then_some(v)
}

/// A word that names no place outside the project folder (see `class::stays_inside`).
fn inside(w: &str) -> bool {
    let value = if w.starts_with('-') {
        w.split_once('=').map_or("", |(_, v)| v)
    } else {
        w
    };
    !value.starts_with(['/', '~']) && value.split('/').all(|c| c != "..")
}

/// Tool arguments: plain words that stay inside the folder and do not run another program.
fn tame(rest: &[&str]) -> bool {
    rest.iter().all(|w| {
        plain(w)
            && inside(w)
            && !(w.starts_with("--config")
                || w.starts_with("--exec")
                || w.starts_with("-exec")
                || w.starts_with("--prefix")
                || w.starts_with("--registry")
                || *w == "-C")
    })
}

fn branch_word(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= 100
        && !w.starts_with(['-', '/', '.', '+'])
        && !w.contains("..")
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c))
}

/// The program's own name, whether it was written `gradlew`, `./gradlew` or `scripts/x.sh`.
fn head(w: &str) -> &str {
    w.rsplit('/').next().unwrap_or(w)
}

/// What kind of walk-away command this is, or `None` when it is not one (it asks, as before).
pub fn kind(args: &Value) -> Option<Kind> {
    let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or_default();
    if !plain_cwd(cwd) || super::jobs::background(args) {
        return None;
    }
    let argv = words(args)?;
    // A forbidden word anywhere, also inside a path or a flag: `scripts/release.sh`, `--token=x`.
    let forbidden = |w: &&str| {
        // `--release` is the build profile flag, not a release.
        *w != "--release"
            && w.to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|t| NEVER.contains(&t))
    };
    if argv.iter().any(forbidden) {
        return None;
    }
    let (first, rest) = argv.split_first()?;
    // A program of the PATH by its plain name, or one of the project's own (`./gradlew`).
    if first.starts_with(['/', '~']) || first.contains("..") {
        return None;
    }
    if *first == "git" {
        return git(rest);
    }
    if matches!(*first, "rm" | "mv" | "cp") {
        return files(first, rest);
    }
    let ok = match head(first) {
        "cargo" => matches!(
            rest.first().copied(),
            Some(
                "build"
                    | "check"
                    | "test"
                    | "clippy"
                    | "doc"
                    | "fmt"
                    | "tree"
                    | "run"
                    | "bench"
                    | "fetch"
                    | "add"
                    | "remove"
                    | "update"
                    | "clean"
                    | "nextest"
                    | "metadata"
                    | "fix"
                    | "generate-lockfile"
            )
        ),
        "npm" | "pnpm" | "yarn" | "bun" => matches!(
            rest.first().copied(),
            Some("install" | "i" | "ci" | "add" | "remove" | "update" | "test" | "run" | "build")
        ),
        "go" => matches!(
            rest.first().copied(),
            Some("build" | "test" | "vet" | "run" | "fmt" | "generate" | "mod")
        ),
        "pip" | "pip3" => matches!(rest.first().copied(), Some("install" | "list" | "freeze")),
        "uv" => matches!(
            rest.first().copied(),
            Some("sync" | "add" | "remove" | "lock" | "run")
        ),
        "make" | "just" | "gradle" | "gradlew" | "mvn" | "mvnw" | "xcodebuild" | "swift"
        | "pytest" | "ruff" | "black" | "mypy" => true,
        "python" | "python3" => match rest.split_first() {
            Some((&"-m", tail)) => {
                matches!(
                    tail.first().copied(),
                    Some("pytest" | "pip" | "venv" | "unittest" | "build" | "ruff" | "black")
                )
            }
            Some((script, _)) => inside_path(script) && script.ends_with(".py"),
            None => false,
        },
        "node" | "deno" => rest
            .first()
            .is_some_and(|s| inside_path(s) && !s.starts_with('-')),
        // A script of the project: `bash scripts/x.sh`, `./scripts/x.sh`.
        "bash" | "sh" | "zsh" => rest
            .first()
            .is_some_and(|s| inside_path(s) && s.ends_with(".sh")),
        _ => first.starts_with("./") && inside_path(first.trim_start_matches("./")),
    };
    (ok && tame(rest)).then_some(Kind::Command)
}

fn git(rest: &[&str]) -> Option<Kind> {
    let (sub, tail) = rest.split_first()?;
    match *sub {
        "push" => push(tail),
        // A rebase of the checked-out branch onto a plain branch, or carrying one on or off.
        "rebase" => match tail {
            ["--continue" | "--abort" | "--skip"] => Some(Kind::Command),
            [onto] | ["--onto", _, onto] if branch_word(onto) => Some(Kind::Command),
            _ => None,
        },
        "checkout" => match tail {
            [name] | ["-b", name] if branch_word(name) => Some(Kind::Command),
            _ => None,
        },
        "commit" => match tail {
            ["--amend", "--no-edit"] | ["--amend", "--no-edit", "-a"] => Some(Kind::Command),
            _ => None,
        },
        "reset" => reset(tail),
        "clean" => clean(tail),
        "stash" | "worktree" => matches!(
            tail.first().copied(),
            None | Some("push" | "pop" | "apply" | "list" | "add")
        )
        .then_some(Kind::Command)
        .filter(|_| {
            tail.iter()
                .skip(1)
                .all(|w| *w == "-b" || branch_word(w) || inside_path(w))
        }),
        _ => None,
    }
}

/// The short flags and long flags each of `rm`, `mv` and `cp` may carry here: nothing that asks a
/// question, follows a link, picks the target folder first or reaches outside the paths named.
fn file_flags(program: &str) -> (&'static str, &'static [&'static str]) {
    match program {
        "rm" => ("rRfvd", &["--recursive", "--force", "--verbose", "--dir"]),
        "mv" => ("fnv", &["--force", "--no-clobber", "--verbose"]),
        _ => (
            "rRpafnv",
            &[
                "--recursive",
                "--force",
                "--no-clobber",
                "--verbose",
                "--preserve",
            ],
        ),
    }
}

/// `rm`, `mv` or `cp` with plain flags and plain relative paths, no glob characters.
fn files(program: &str, rest: &[&str]) -> Option<Kind> {
    let (shorts, longs) = file_flags(program);
    let mut paths: Vec<String> = Vec::new();
    for w in rest {
        if w.starts_with("--") {
            if *w == "--" || !longs.contains(w) {
                return None;
            }
        } else if let Some(bundle) = w.strip_prefix('-').filter(|b| !b.is_empty()) {
            if !bundle.chars().all(|c| shorts.contains(c)) {
                return None;
            }
        } else if inside_path(w) && !w.contains(['*', '?', '[']) {
            paths.push((*w).to_string());
        } else {
            return None;
        }
    }
    let needed = if program == "rm" { 1 } else { 2 };
    (paths.len() >= needed && paths.len() <= hq_core::restore_point::MAX_PATHS)
        .then_some(Kind::Reversible { paths })
}

/// `git reset --hard [HEAD | HEAD~N | HEAD^ | ORIG_HEAD | <branch>]`.
fn reset(tail: &[&str]) -> Option<Kind> {
    let target_ok = |t: &str| {
        t == "ORIG_HEAD"
            || t == "HEAD^"
            || t.strip_prefix("HEAD~").is_some_and(|n| {
                !n.is_empty() && n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit())
            })
            || branch_word(t)
    };
    match tail {
        ["--hard"] => Some(Kind::Reversible { paths: Vec::new() }),
        ["--hard", target] if target_ok(target) => Some(Kind::Reversible { paths: Vec::new() }),
        _ => None,
    }
}

/// `git clean` of untracked files and folders the checkout itself holds: `-f` once, with `-d` or
/// `-n`. Never `-x`, `-X` (ignored files), `-e`, a second `-f` (nested repositories) or a path.
fn clean(tail: &[&str]) -> Option<Kind> {
    let mut f = 0;
    for w in tail {
        match *w {
            "--force" => f += 1,
            "--dry-run" => {}
            w if w.starts_with("--") => return None,
            w if w.starts_with('-') && w.len() > 1 => {
                for c in w[1..].chars() {
                    match c {
                        'f' => f += 1,
                        'd' | 'n' | 'q' => {}
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
    }
    (f <= 1 && !tail.is_empty()).then_some(Kind::Reversible { paths: Vec::new() })
}

/// `git push [-u] [--force | --force-with-lease] origin <branch>`: a plain branch name, never a
/// refspec, a delete, a tag or another remote. A default or release branch is left for the floor.
fn push(tail: &[&str]) -> Option<Kind> {
    let mut force = false;
    let mut plain_words: Vec<&str> = Vec::new();
    for w in tail {
        match *w {
            "-f" | "--force" | "--force-with-lease" => force = true,
            "-u" | "--set-upstream" => {}
            w if w.starts_with("--force-with-lease=") => force = true,
            w if w.starts_with('-') => return None,
            w => plain_words.push(w),
        }
    }
    match plain_words[..] {
        [remote, branch]
            if remote == hq_core::publish_check::BOUND_REMOTE_NAME
                && branch_word(branch)
                && !hq_core::publish_check::is_protected_branch(branch, None) =>
        {
            Some(Kind::Push {
                branch: branch.to_string(),
                force,
            })
        }
        _ => None,
    }
}

/// The git subcommands that change the checked-out branch (the gate refuses them on a default or
/// release branch, which only the owner's merge reaches).
pub fn writes_current_branch(args: &Value) -> bool {
    let Some(argv) = words(args) else {
        return false;
    };
    matches!(argv.as_slice(), ["git", sub, ..] if matches!(*sub, "commit" | "merge" | "rebase" | "cherry-pick" | "pull" | "stash" | "add" | "reset"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(argv: &[&str]) -> Option<Kind> {
        kind(&json!({"cwd": "/Users/alice/Documents/GitHub/app", "argv": argv}))
    }

    #[test]
    fn builds_installs_scripts_and_codegen_in_the_project_are_covered() {
        for argv in [
            vec!["cargo", "run", "--release"],
            vec!["cargo", "add", "serde"],
            vec!["pnpm", "install"],
            vec!["npm", "ci"],
            vec!["npm", "run", "codegen"],
            vec!["bun", "add", "zod"],
            vec!["python3", "scripts/gen.py", "--out", "build"],
            vec!["python", "-m", "pytest", "-q"],
            vec!["pip", "install", "-r", "requirements.txt"],
            vec!["./gradlew", "assembleDebug"],
            vec!["make", "bindings"],
            vec!["bash", "scripts/setup.sh"],
            vec!["./scripts/build.sh", "--fast"],
            vec!["git", "rebase", "main"],
            vec!["git", "checkout", "hq/feature-1"],
        ] {
            assert_eq!(run(&argv), Some(Kind::Command), "{argv:?}");
        }
    }

    #[test]
    fn a_feature_branch_push_is_covered_forced_or_not_and_the_floor_is_not() {
        assert_eq!(
            run(&[
                "git",
                "push",
                "--force-with-lease",
                "origin",
                "hq/native-advisor-s5"
            ]),
            Some(Kind::Push {
                branch: "hq/native-advisor-s5".into(),
                force: true
            })
        );
        assert_eq!(
            run(&["git", "push", "-u", "origin", "feature/x"]),
            Some(Kind::Push {
                branch: "feature/x".into(),
                force: false
            })
        );
        for argv in [
            vec!["git", "push", "origin", "main"],
            vec!["git", "push", "--force", "origin", "main"],
            vec!["git", "push", "origin", "master"],
            vec!["git", "push", "origin", "release/1.2"],
            vec!["git", "push", "origin", "HEAD:main"],
            vec!["git", "push", "origin", "+hq/x"],
            vec!["git", "push", "origin", "--delete", "hq/x"],
            vec!["git", "push", "origin", ":hq/x"],
            vec!["git", "push", "upstream", "hq/x"],
            vec!["git", "push", "https://example.com/r.git", "hq/x"],
            vec!["git", "push", "--tags"],
            vec!["git", "push"],
        ] {
            assert_eq!(run(&argv), None, "{argv:?}");
        }
    }

    #[test]
    fn what_publishes_signs_in_reaches_out_or_leaves_the_folder_still_asks() {
        for argv in [
            vec!["cargo", "publish"],
            vec!["npm", "publish"],
            vec!["npm", "login"],
            vec!["gh", "release", "create", "v1"],
            vec!["gh", "pr", "merge", "12"],
            vec!["sudo", "make", "install"],
            vec!["sh", "-c", "make && curl example.com"],
            vec!["bash", "-c", "ls"],
            vec!["python", "-c", "import os"],
            vec!["python3", "/tmp/evil.py"],
            vec!["python3", "../x.py"],
            vec!["bash", "scripts/../../x.sh"],
            vec!["node", "-e", "1"],
            vec!["npx", "create-thing"],
            vec!["pnpm", "dlx", "thing"],
            vec!["curl", "http://example.com"],
            vec!["ssh", "host"],
            vec!["brew", "install", "jq"],
            vec!["rm", "-rf", "/tmp/x"],
            vec!["rm", "-rf", "../x"],
            vec!["rm", "-rf", "~/x"],
            vec!["rm", "-i", "a"],
            vec!["rm", "--interactive", "a"],
            vec!["rm", "-rf"],
            vec!["rm", "--", "-rf"],
            vec!["rm", "-rf", "src/*"],
            vec!["mv", "a"],
            vec!["mv", "-t", "dir", "a"],
            vec!["cp", "-L", "a", "b"],
            vec!["cp", "a", "/etc/passwd"],
            vec!["/bin/rm", "a"],
            vec!["cargo", "build", "--manifest-path=/elsewhere/Cargo.toml"],
            vec!["make", "deploy"],
            vec!["./scripts/release.sh"],
            vec!["git", "reset", "--soft", "HEAD~1"],
            vec!["git", "reset", "--hard", "--", "x"],
            vec!["git", "reset", "--hard", "HEAD~x"],
            vec!["git", "reset", "--hard", "-q"],
            vec!["git", "clean", "-fdx"],
            vec!["git", "clean", "-fdX"],
            vec!["git", "clean", "-ffd"],
            vec!["git", "clean", "-f", "-f"],
            vec!["git", "clean", "-fd", "src"],
            vec!["git", "clean"],
            vec!["git", "clean", "-e", "x", "-f"],
            vec!["git", "rebase", "-i", "main"],
        ] {
            assert_eq!(run(&argv), None, "{argv:?}");
        }
    }

    #[test]
    fn a_delete_a_move_a_copy_a_reset_and_a_clean_are_reversible_and_name_their_paths() {
        let rev = |argv: &[&str]| match run(argv) {
            Some(Kind::Reversible { paths }) => Some(paths),
            _ => None,
        };
        assert_eq!(
            rev(&["rm", "-rf", "build", "out/x"]),
            Some(vec!["build".into(), "out/x".into()])
        );
        assert_eq!(rev(&["rm", "a.txt"]), Some(vec!["a.txt".into()]));
        assert_eq!(
            rev(&["mv", "-f", "a", "b"]),
            Some(vec!["a".into(), "b".into()])
        );
        assert_eq!(
            rev(&["cp", "-r", "src", "backup"]),
            Some(vec!["src".into(), "backup".into()])
        );
        assert_eq!(rev(&["git", "reset", "--hard"]), Some(vec![]));
        assert_eq!(rev(&["git", "reset", "--hard", "HEAD~2"]), Some(vec![]));
        assert_eq!(
            rev(&["git", "reset", "--hard", "origin/feature-x"]),
            Some(vec![])
        );
        assert_eq!(rev(&["git", "clean", "-fd"]), Some(vec![]));
        assert_eq!(rev(&["git", "clean", "-n"]), Some(vec![]));
    }

    #[test]
    fn a_reset_writes_the_current_branch_so_the_floor_has_it_on_a_default_branch() {
        for sub in ["reset", "commit", "rebase"] {
            assert!(
                writes_current_branch(&json!({"argv": ["git", sub, "--hard"]})),
                "{sub}"
            );
        }
        assert!(!writes_current_branch(
            &json!({"argv": ["git", "clean", "-fd"]})
        ));
    }

    #[test]
    fn a_background_job_and_a_folder_outside_the_projects_ask() {
        assert_eq!(kind(&json!({"cwd": "/etc", "argv": ["make", "all"]})), None);
        assert_eq!(
            kind(&json!({"cwd": "/Users/alice/Library/x", "argv": ["make", "all"]})),
            None
        );
        assert_eq!(
            kind(
                &json!({"cwd": "/Users/alice/Documents/GitHub/app", "argv": ["make", "all"], "background": true})
            ),
            None
        );
    }
}
