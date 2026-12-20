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
//! - a delete, a move or a copy: no restore point covers them yet, so they ask and queue;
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
    matches!(argv.as_slice(), ["git", sub, ..] if matches!(*sub, "commit" | "merge" | "rebase" | "cherry-pick" | "pull" | "stash" | "add"))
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
            vec!["rm", "-rf", "build"],
            vec!["mv", "a", "b"],
            vec!["cargo", "build", "--manifest-path=/elsewhere/Cargo.toml"],
            vec!["make", "deploy"],
            vec!["./scripts/release.sh"],
            vec!["git", "reset", "--hard"],
            vec!["git", "clean", "-fdx"],
            vec!["git", "rebase", "-i", "main"],
        ] {
            assert_eq!(run(&argv), None, "{argv:?}");
        }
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
