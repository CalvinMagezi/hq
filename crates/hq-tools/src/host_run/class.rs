//! What kind of command a `host_run` call is: the card says it, and one kind can be allowed for
//! a chat.
//!
//! Three kinds. A **read** is a probe (`probe.rs`): no card. A **workspace** command is one of a
//! short fixed list of shapes that work inside the project folder only (`git add`, `git commit`,
//! building or testing the project): the card offers "allow this kind here for this chat", and an
//! allow makes the same kind in the same folder on the same computer run with no card until it
//! lapses (fetch and pull take a named remote and branch, never a URL). Everything else is **sensitive**: it always asks, and the card says why. The list is
//! shapes, not intent: a word nobody listed, a flag that runs another program or changes
//! configuration, or a path that leaves the folder is not workspace.

use serde_json::Value;

use super::probe::{self, inside_path, plain, plain_cwd, revision};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// A read-only look (`probe`): runs with no card in a clean chat.
    Read,
    /// Works inside the project folder: may be allowed for a chat.
    Workspace,
    /// Anything else: asks every time.
    Sensitive,
}

/// One workspace kind: what the owner is shown and what an allow is keyed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind {
    /// The first words of the command, such as `git commit` or `cargo test`.
    pub label: String,
    /// Runs the project's own code (build scripts, tests, package scripts), which the card says.
    pub runs_project_code: bool,
}

const MAX_MESSAGE_CHARS: usize = 200;

fn words(args: &Value) -> Option<Vec<&str>> {
    args.get("argv")?
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect()
}

pub fn class_of(args: &Value) -> Class {
    if probe::classify(args).is_some() {
        Class::Read
    } else if workspace_kind(args).is_some() {
        Class::Workspace
    } else {
        Class::Sensitive
    }
}

/// The workspace kind of this call, or `None` when it is not one (a read, or sensitive).
pub fn workspace_kind(args: &Value) -> Option<Kind> {
    let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or_default();
    if !plain_cwd(cwd) || probe::classify(args).is_some() {
        return None;
    }
    let argv = words(args)?;
    if argv.iter().any(|w| w.chars().any(char::is_control)) {
        return None;
    }
    let (label, runs_project_code) = match *argv.first()? {
        "git" => (git(&argv[1..])?, false),
        "cargo" => (cargo(&argv[1..])?, true),
        "npm" | "pnpm" | "yarn" | "bun" => (js(&argv)?, true),
        "go" => (go(&argv[1..])?, true),
        "make" => (make(&argv[1..])?, true),
        "pytest" => (pytest(&argv[1..])?, true),
        _ => return None,
    };
    Some(Kind {
        label,
        runs_project_code,
    })
}

fn branch_name(w: &str) -> bool {
    revision(w) && !w.contains(['~', '^'])
}

/// A remote or branch named the way a person types it: no URL, no path, no option.
fn ref_word(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= 60
        && !w.starts_with('-')
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
}

fn commit_message(w: &str) -> bool {
    !w.is_empty() && w.chars().count() <= MAX_MESSAGE_CHARS && !w.starts_with('-')
}

fn git(rest: &[&str]) -> Option<String> {
    let (sub, rest) = rest.split_first()?;
    let ok = match *sub {
        "add" => {
            !rest.is_empty()
                && rest.len() <= 8
                && rest
                    .iter()
                    .all(|w| matches!(*w, "-A" | "--all" | "-u" | ".") || inside_path(w))
        }
        "commit" => match rest {
            ["-m" | "-am", msg] | ["-a", "-m", msg] | ["--signoff", "-m", msg] => {
                commit_message(msg)
            }
            _ => false,
        },
        "switch" => match rest {
            [name] => branch_name(name),
            ["-c", name] => branch_name(name),
            _ => false,
        },
        "fetch" => {
            rest.len() <= 2
                && rest
                    .iter()
                    .all(|w| matches!(*w, "--prune" | "--all" | "--tags") || ref_word(w))
        }
        "pull" => {
            rest.first() == Some(&"--ff-only")
                && rest.len() <= 3
                && rest[1..].iter().all(|w| ref_word(w))
        }
        "stash" => matches!(rest, [] | ["push"] | ["pop"] | ["apply"]),
        "branch" => matches!(rest, [name] if branch_name(name)),
        "checkout" => matches!(rest, ["-b", name] if branch_name(name)),
        _ => false,
    };
    ok.then(|| {
        if *sub == "checkout" {
            "git checkout -b".to_string()
        } else {
            format!("git {sub}")
        }
    })
}

/// Flags that make a build tool run another program or read other configuration.
fn runs_something_else(w: &str) -> bool {
    w.starts_with("--config")
        || w.starts_with("-Z")
        || w.starts_with("--exec")
        || w.starts_with("-exec")
        || w.starts_with("-toolexec")
        || w.starts_with("--prefix")
        || w == "-C"
}

fn plain_args(rest: &[&str]) -> bool {
    rest.len() <= 16 && rest.iter().all(|w| plain(w) && !runs_something_else(w))
}

fn cargo(rest: &[&str]) -> Option<String> {
    let (sub, tail) = rest.split_first()?;
    match *sub {
        "build" | "check" | "test" | "clippy" | "doc" => {
            plain_args(tail).then(|| format!("cargo {sub}"))
        }
        "nextest" if tail.first() == Some(&"run") => {
            plain_args(&tail[1..]).then(|| "cargo nextest run".to_string())
        }
        _ => None,
    }
}

const SCRIPTS: &[&str] = &["build", "test", "lint", "typecheck", "check"];

fn js(argv: &[&str]) -> Option<String> {
    let tool = argv[0];
    match &argv[1..] {
        ["test"] => Some(format!("{tool} test")),
        ["run", script] if SCRIPTS.contains(script) => Some(format!("{tool} run {script}")),
        _ => None,
    }
}

fn go(rest: &[&str]) -> Option<String> {
    let (sub, tail) = rest.split_first()?;
    (matches!(*sub, "test" | "build" | "vet") && plain_args(tail)).then(|| format!("go {sub}"))
}

fn make(rest: &[&str]) -> Option<String> {
    match rest {
        [target] if SCRIPTS.contains(target) => Some(format!("make {target}")),
        _ => None,
    }
}

fn pytest(rest: &[&str]) -> Option<String> {
    (rest.len() <= 8 && rest.iter().all(|w| plain(w) && !runs_something_else(w)))
        .then(|| "pytest".to_string())
}

/// Why a command that is neither a read nor workspace always asks, in a few words for the card.
pub fn sensitive_reason(argv: &[String]) -> &'static str {
    let w: Vec<&str> = argv.iter().map(String::as_str).collect();
    let prog = w
        .first()
        .map(|p| p.rsplit('/').next().unwrap_or(p))
        .unwrap_or_default();
    let has = |x: &str| w.contains(&x);
    match prog {
        "sudo" | "doas" | "su" => "it runs with administrator rights",
        "sh" | "bash" | "zsh" | "dash" | "fish" => "it runs a script line, which you read in full",
        "rm" | "rmdir" | "mv" | "shred" | "dd" => "it can delete or overwrite files",
        "git" if has("push") => "it sends your work to a remote",
        "git"
            if ["reset", "clean", "rebase", "restore", "checkout"]
                .iter()
                .any(|x| has(x)) =>
        {
            "it can discard changes or rewrite history"
        }
        "gh" => "it acts on GitHub as you",
        "curl" | "wget" | "ssh" | "scp" | "rsync" | "nc" => "it talks to another machine",
        "brew" | "pip" | "pip3" | "apt" | "apt-get" | "npm" | "pnpm" | "yarn" | "bun" | "cargo"
        | "go" | "gem" | "uv" => "it installs or runs software",
        _ => "HQ has no rule for this kind of command",
    }
}

#[cfg(test)]
mod tests;
