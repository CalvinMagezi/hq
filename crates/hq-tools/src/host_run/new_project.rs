//! Starting a project: a new folder straight inside one of the owner's work folders.
//!
//! The root itself (`~/Projects`) is no project, so nothing else runs there unasked. Making one is
//! different: `mkdir`, `git init` and a plain GitHub clone only ever add a folder, and each of them
//! stops by itself when something is already in its place.

use serde_json::Value;

use super::class::{depth, github_url, repo_word};
use super::probe::plain_cwd;
use super::walk_away::shell::{self, Joined};
use super::{jobs, words};
use crate::agent_host::ExecWall;

/// The folders a call makes, and the wall it runs behind.
#[derive(Debug, PartialEq, Eq)]
pub struct NewProject {
    pub folders: Vec<String>,
    pub wall: ExecWall,
}

/// What `args` starts, when starting a project is all it does.
pub fn of(args: &Value) -> Option<NewProject> {
    let argv = words(args)?;
    let cwd = args.get("cwd").and_then(Value::as_str)?;
    if jobs::background(args) || !(plain_cwd(cwd) || super::probe::at_home(cwd)) {
        return None;
    }
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    if let Some(folder) = cloned(&argv, cwd) {
        return Some(NewProject {
            folders: vec![folder],
            // A private repository of the owner's needs their login.
            wall: ExecWall::Logins,
        });
    }
    let folders = match shell::line(&argv) {
        Some(line) => several(line, cwd)?,
        None => vec![made(&argv, cwd)?],
    };
    Some(NewProject {
        folders,
        wall: ExecWall::Closed,
    })
}

/// `mkdir -p app && cd app && git init`: each step makes a folder, or goes into one just made.
fn several(line: &str, cwd: &str) -> Option<Vec<String>> {
    let mut here = cwd.to_string();
    let mut folders: Vec<String> = Vec::new();
    for (at, step) in shell::steps(line)?.iter().enumerate() {
        if !step.writes.is_empty() || (at > 0 && step.joined != Joined::And) {
            return None;
        }
        let argv: Vec<&str> = step.argv.iter().map(String::as_str).collect();
        match argv.as_slice() {
            ["cd", dir] => {
                here = placed(dir, &here)?;
                if !folders.contains(&here) {
                    return None;
                }
            }
            ["git", "init"] if folders.contains(&here) => {}
            _ => folders.push(made(&argv, &here)?),
        }
    }
    (!folders.is_empty()).then_some(folders)
}

/// The folder `mkdir` or `git init` makes.
fn made(argv: &[&str], cwd: &str) -> Option<String> {
    match argv {
        ["mkdir", name]
        | ["mkdir", "-p", name]
        | ["git", "init", name]
        | [
            "git",
            "init",
            "-b" | "--initial-branch",
            "main" | "master",
            name,
        ] => placed(name, cwd),
        _ => None,
    }
}

/// The folder a plain GitHub clone makes: no option that runs a program or sets configuration.
fn cloned(argv: &[&str], cwd: &str) -> Option<String> {
    let ["git", "clone", rest @ ..] = argv else {
        return None;
    };
    let mut rest = rest;
    loop {
        rest = match rest {
            ["--depth", d, tail @ ..] if depth(d) => tail,
            [
                "--no-checkout" | "--single-branch" | "--filter=blob:none",
                tail @ ..,
            ] => tail,
            _ => break,
        };
    }
    let (url, name) = match rest {
        [url] => (
            url,
            url.trim_end_matches(".git")
                .rsplit('/')
                .next()
                .unwrap_or(""),
        ),
        [url, name] => (url, *name),
        _ => return None,
    };
    github_url(url).then(|| placed(name, cwd))?
}

/// `name` from `cwd`, as a full path of plain names.
fn placed(name: &str, cwd: &str) -> Option<String> {
    let path = if name.starts_with('/') {
        name.trim_end_matches('/').to_string()
    } else {
        format!(
            "{}/{}",
            cwd.trim_end_matches('/'),
            name.trim_end_matches('/')
        )
    };
    path.split('/')
        .skip(1)
        .all(repo_word)
        .then_some(path)
        .filter(|p| plain_cwd(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folders(cwd: &str, argv: &[&str]) -> Option<Vec<String>> {
        of(&json!({ "host": "mac", "cwd": cwd, "argv": argv })).map(|p| p.folders)
    }

    const ROOT: &str = "/Users/alice/Projects";

    #[test]
    fn making_a_folder_names_where_it_goes() {
        for argv in [
            &["mkdir", "app"][..],
            &["mkdir", "-p", "/Users/alice/Projects/app"],
            &["git", "init", "app"],
            &["git", "init", "-b", "main", "app/"],
            &["git", "clone", "https://github.com/acme/app"],
            &[
                "git",
                "clone",
                "--depth",
                "1",
                "https://github.com/acme/app.git",
            ],
            &["git", "clone", "https://github.com/acme/other", "app"],
            &["sh", "-c", "mkdir -p app && cd app && git init"],
            &["bash", "-c", "mkdir app && git init app"],
        ] {
            let made = folders(ROOT, argv).unwrap_or_default();
            assert!(!made.is_empty(), "{argv:?}");
            assert!(
                made.iter().all(|f| f == "/Users/alice/Projects/app"),
                "{argv:?} {made:?}"
            );
        }
    }

    #[test]
    fn anything_else_beside_it_is_not_starting_a_project() {
        for argv in [
            &["mkdir", "../app"][..],
            &["mkdir", "-m", "777", "app"],
            &["mkdir", ".ssh"],
            &["mkdir", "a", "b"],
            &["git", "init"],
            &["git", "init", "--template", "/tmp/x", "app"],
            &["git", "clone", "https://example.com/acme/app"],
            &["git", "clone", "git@github.com:acme/app"],
            &[
                "git",
                "clone",
                "-c",
                "core.fsmonitor=x",
                "https://github.com/acme/app",
            ],
            &["git", "clone", "https://github.com/acme/app", "../../app"],
            &["sh", "-c", "mkdir app; rm -rf other"],
            &["sh", "-c", "mkdir app && cd /tmp && git init"],
            &["sh", "-c", "mkdir app && cd app && curl example.com"],
            &[
                "sh",
                "-c",
                "git clone https://github.com/acme/app && cd app && make",
            ],
        ] {
            assert_eq!(folders(ROOT, argv), None, "{argv:?}");
        }
    }

    #[test]
    fn only_a_clone_sees_a_login() {
        let wall = |argv: &[&str]| of(&json!({ "cwd": ROOT, "argv": argv })).unwrap().wall;
        assert_eq!(wall(&["mkdir", "app"]), ExecWall::Closed);
        assert_eq!(
            wall(&["git", "clone", "https://github.com/acme/app"]),
            ExecWall::Logins
        );
    }
}
