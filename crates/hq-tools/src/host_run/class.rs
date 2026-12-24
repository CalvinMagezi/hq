//! What kind of command a `host_run` call is, and whether it needs a card.
//!
//! Three kinds. A **read** is a probe (`probe.rs`): it looks and changes nothing, so it never asks
//! when someone is there to ask. A **workspace** command is one of a fixed list of shapes that
//! work inside the project folder only (`git add`, `git commit`, `git fetch`, building or testing the
//! project). It runs with no card inside the owner's work folders
//! (`work_folder.rs`); anywhere else the card offers "allow this kind here for this chat", and an
//! allow makes the same kind in the same folder on the same computer run with no card until it
//! lapses (fetch and pull take a named remote and branch, never a URL). Everything else is
//! **sensitive**: it always asks, and the card says why. The list is shapes, not intent: a word
//! nobody listed, a flag that runs another program or changes configuration, or a path that
//! leaves the folder is not workspace.
//!
//! A narrow set of cloud commands (`cloud.rs`) is none of the three: not workspace, so it never runs
//! unasked, but the card may offer to allow its exact label for one chat.
//!
//! Taint does not change any of this. What a tainted chat could be steered into is bounded by the
//! shapes themselves: a local read has no way out (no network, no write), a workspace command only
//! names a remote that is already configured and a folder inside the project, and everything that
//! can carry something out is sensitive: a URL, a shell, an install, a delete, a pull request, and
//! any push but one. A push of a branch under `hq/` is the one workspace shape that goes out (a
//! commit message can hold text the chat read), so governance stops treating it as unasked once the
//! chat has run a cloud read or a cloud allow (the push tripwire, `tainted_calls.rs`); a push to
//! any other branch, a force or a delete is sensitive and always asks.

use serde_json::Value;

use super::probe::{self, inside_path, plain, plain_cwd, revision};
use crate::agent_host::ExecWall;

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
    /// A cloud command (`cloud.rs`) the owner may allow by its exact label: not a workspace
    /// command, so it never runs unasked in a work folder, and running it trips the push tripwire.
    pub cloud: bool,
}

const MAX_MESSAGE_CHARS: usize = 200;

fn words(args: &Value) -> Option<Vec<&str>> {
    args.get("argv")?
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect()
}

/// Who is around and where the command runs, the two things besides the command itself that
/// decide whether it needs a card.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// A person is here to ask. A turn with nobody to ask never runs a command on its own.
    pub attended: bool,
    /// The folder is one of the owner's work folders (`work_folder::is_work_folder`).
    pub work_folder: bool,
}

/// Whether this command runs with no card in `setting`: a read anywhere (never as a background
/// pane, which is always the owner's call), a workspace command in a work folder.
pub fn runs_unasked(args: &Value, setting: Setting) -> bool {
    if !setting.attended {
        return false;
    }
    match class_of(args) {
        Class::Read => !super::jobs::background(args),
        // One that says it needs a login or the network is the owner's to allow.
        Class::Workspace => setting.work_folder && !super::everyday::full_access(args),
        Class::Sensitive => false,
    }
}

/// Programs that are no use without the owner's own login.
const NEEDS_LOGIN: &[&str] = &["gh", "gws", "az", "kubectl", "vercel"];
/// Git commands that reach a remote, which may need one.
const GIT_REACHES_REMOTE: &[&str] = &["fetch", "pull", "clone"];

/// The wall this command runs behind, or `None` for one the owner approves on a card. Whatever runs
/// with no card gets one: the folder may be one a helper works in, so a test, a hook or a setting
/// in the repository can be code nobody read. An `hq/` push has its own check and its own clean
/// repository (`outbound.rs`), so it has none. `work_folder` is whether this folder runs
/// workspace commands unasked.
pub fn wall_of(args: &Value, work_folder: bool) -> Option<ExecWall> {
    let argv = words(args)?;
    let (program, sub) = (*argv.first()?, argv.get(1).copied().unwrap_or_default());
    if work_folder
        && super::everyday::everyday(args, true) == Some(super::everyday::Everyday::Work)
        && class_of(args) == Class::Sensitive
    {
        return Some(ExecWall::Closed);
    }
    if super::everyday::private_save(args) || super::own_repo::marked_pull_request(args) {
        return Some(ExecWall::Logins);
    }
    match class_of(args) {
        // Under a charter or walk-away nobody saw a card for it, and the gate says so with this mark.
        Class::Sensitive if args.get(super::restore::RESTORE_ARG).is_none() => return None,
        Class::Workspace
            if !work_folder
                || super::everyday::full_access(args)
                || (program == "git" && sub == "push") =>
        {
            return None;
        }
        Class::Read | Class::Workspace | Class::Sensitive => {}
    }
    let login =
        NEEDS_LOGIN.contains(&program) || (program == "git" && GIT_REACHES_REMOTE.contains(&sub));
    // `gh --version` shows the program's own words and needs nothing.
    let words_only = probe::classify(args) == Some(probe::Kind::Static);
    Some(if login && !words_only {
        ExecWall::Logins
    } else {
        ExecWall::Closed
    })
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
        "mkdir" | "touch" => (make_paths(&argv)?, false),
        _ => return None,
    };
    Some(Kind {
        label,
        runs_project_code,
        cloud: false,
    })
}

/// What the owner may allow for a chat: a workspace kind as always, or a cloud command by its
/// label (`cloud::grant_label`). Never a read, never a background job, never anything else.
pub fn grantable_kind(args: &Value) -> Option<Kind> {
    if let Some(kind) = workspace_kind(args) {
        return Some(kind);
    }
    let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or_default();
    if !plain_cwd(cwd) || probe::classify(args).is_some() || super::jobs::background(args) {
        return None;
    }
    let label = super::cloud::grant_label(&words(args)?)?;
    Some(Kind {
        label,
        runs_project_code: false,
        cloud: true,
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

/// A branch under `hq/`, named plainly: no refspec (`:`), no force (`+`), no option.
fn hq_branch(w: &str) -> bool {
    const MAX_CHARS: usize = 80;
    w.strip_prefix("hq/").is_some_and(|name| {
        !name.is_empty()
            && w.len() <= MAX_CHARS
            && !name.contains("..")
            && !name.starts_with(['-', '/', '.'])
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-/.".contains(c))
    })
}

/// `https://github.com/<owner>/<repo>[.git]` and nothing else: no other host, scheme, login or path.
pub(super) fn github_url(w: &str) -> bool {
    let Some(path) = w.strip_prefix("https://github.com/") else {
        return false;
    };
    let path = path.strip_suffix(".git").unwrap_or(path);
    matches!(path.split('/').collect::<Vec<_>>()[..], [owner, repo] if ref_word(owner) && repo_word(repo))
}

/// A repository or folder name: one plain segment, not hidden, not an option.
pub(super) fn repo_word(w: &str) -> bool {
    const MAX_CHARS: usize = 100;
    !w.is_empty()
        && w.len() <= MAX_CHARS
        && !w.starts_with(['-', '.'])
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
}

/// A shallow clone depth, written as git takes it.
pub(super) fn depth(w: &str) -> bool {
    const MAX_DEPTH: u32 = 1000;
    w.parse::<u32>().is_ok_and(|d| (1..=MAX_DEPTH).contains(&d))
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
            let named: Vec<&str> = rest
                .iter()
                .copied()
                .filter(|w| !matches!(*w, "--prune" | "--all" | "--tags"))
                .collect();
            rest.len() <= 3
                && match named.as_slice() {
                    [] => true,
                    [remote] => ref_word(remote),
                    // A branch may hold a slash. Never a refspec (`:`) or a force (`+`).
                    [remote, branch] => {
                        ref_word(remote) && branch_name(branch) && !branch.contains('+')
                    }
                    _ => false,
                }
        }
        // What the remote has, by the name the folder already gives it.
        "ls-remote" => {
            let named = match rest {
                ["--heads" | "--tags", tail @ ..] => tail,
                _ => rest,
            };
            match named {
                ["origin"] => true,
                ["origin", name] => branch_name(name),
                _ => false,
            }
        }
        "pull" => {
            rest.first() == Some(&"--ff-only")
                && rest.len() <= 3
                && rest[1..].iter().all(|w| ref_word(w))
        }
        "merge" => {
            let (flags, refs): (Vec<&&str>, Vec<&&str>) =
                rest.iter().partition(|w| w.starts_with('-'));
            flags
                .iter()
                .all(|w| matches!(**w, "--ff-only" | "--no-edit" | "--no-ff"))
                && refs.len() == 1
                && branch_name(refs[0])
        }
        // The owner's rule: HQ's own `hq/` branches go out without a card; any other push, a
        // force, a delete or a refspec still asks.
        "push" => match rest {
            [remote, branch] | ["-u" | "--set-upstream", remote, branch] => {
                // Only `origin`: any other remote name is a destination nobody checked.
                *remote == hq_core::publish_check::BOUND_REMOTE_NAME && hq_branch(branch)
            }
            _ => false,
        },
        // A plain GitHub clone into this folder: no option that runs a program, sets config or
        // writes elsewhere (`--upload-pack`, `-c`, `--template`, `--separate-git-dir`, submodules).
        "clone" => {
            let (rest, shallow_ok) = match rest {
                ["--depth", d, tail @ ..] => (tail, depth(d)),
                _ => (rest, true),
            };
            shallow_ok
                && match rest {
                    [url] => github_url(url),
                    [url, name] => github_url(url) && repo_word(name),
                    _ => false,
                }
        }
        "cherry-pick" => matches!(rest, [rev] if branch_name(rev)),
        "restore" => match rest {
            ["--staged", paths @ ..] => {
                !paths.is_empty() && paths.len() <= 8 && paths.iter().all(|w| inside_path(w))
            }
            _ => false,
        },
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

/// A word that names no place outside the project folder: not an absolute path, not `~`, no `..`.
/// A build tool takes the folder to build in, or where to write, as a flag value
/// (`--manifest-path=/elsewhere/Cargo.toml`, `go build -o /Users/me/.zshrc`, `pytest
/// --basetemp=/Users/me/Documents`, which empties that folder, `yarn test --cwd /Downloads/repo`),
/// so a word that leaves the folder, alone or after an `=`, is not workspace and asks.
fn stays_inside(w: &str) -> bool {
    let value = if w.starts_with('-') {
        w.split_once('=').map_or("", |(_, v)| v)
    } else {
        w
    };
    !value.starts_with(['/', '~']) && value.split('/').all(|c| c != "..")
}

fn plain_args(rest: &[&str]) -> bool {
    rest.len() <= 16
        && rest
            .iter()
            .all(|w| plain(w) && !runs_something_else(w) && stays_inside(w))
}

fn cargo(rest: &[&str]) -> Option<String> {
    let (sub, tail) = rest.split_first()?;
    match *sub {
        "build" | "check" | "test" | "clippy" | "doc" | "fmt" | "tree" => {
            plain_args(tail).then(|| format!("cargo {sub}"))
        }
        "nextest" if tail.first() == Some(&"run") => {
            plain_args(&tail[1..]).then(|| "cargo nextest run".to_string())
        }
        _ => None,
    }
}

const SCRIPTS: &[&str] = &[
    "build",
    "test",
    "lint",
    "typecheck",
    "check",
    "fmt",
    "format",
];

fn js(argv: &[&str]) -> Option<String> {
    let tool = argv[0];
    match &argv[1..] {
        ["test", tail @ ..] if plain_args(tail) => Some(format!("{tool} test")),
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

/// `mkdir [-p] path ...` and `touch path ...`: a new folder or an empty file inside the project.
fn make_paths(argv: &[&str]) -> Option<String> {
    let rest = &argv[1..];
    let rest = match rest {
        ["-p", tail @ ..] if argv[0] == "mkdir" => tail,
        tail => tail,
    };
    (!rest.is_empty() && rest.len() <= 4 && rest.iter().all(|w| inside_path(w)))
        .then(|| argv[0].to_string())
}

fn pytest(rest: &[&str]) -> Option<String> {
    (rest.len() <= 8
        && rest
            .iter()
            .all(|w| plain(w) && !runs_something_else(w) && stays_inside(w)))
    .then(|| "pytest".to_string())
}

/// Why a command that is neither a read nor workspace always asks, in a few words for the card.
/// The first matching reason wins; the last one says HQ does not know the command, never that
/// it is dangerous.
pub fn sensitive_reason(argv: &[String]) -> &'static str {
    let w: Vec<&str> = argv.iter().map(String::as_str).collect();
    let prog = w
        .first()
        .map(|p| p.rsplit('/').next().unwrap_or(p))
        .unwrap_or_default();
    let has = |x: &str| w.contains(&x);
    let force = w.iter().any(|x| {
        matches!(
            *x,
            "-f" | "--force" | "--force-with-lease" | "--mirror" | "--delete"
        ) || x.starts_with('+')
    });
    let secret_path = w[1..]
        .iter()
        .any(|x| x.split('/').any(probe::sensitive_name));
    match prog {
        "sudo" | "doas" | "su" => "it runs with administrator rights",
        "sh" | "bash" | "zsh" | "dash" | "fish" => "it runs a script line, which you read in full",
        "rm" | "rmdir" | "mv" | "shred" | "dd" | "unlink" | "trash" => {
            "it can delete or overwrite files"
        }
        "find" if has("-delete") || has("-exec") => "it can delete files or run other programs",
        "rg" if w.iter().any(|x| x.starts_with("--pre")) => "it runs another program on every file",
        "git" if has("push") && force => "it can overwrite what is on the remote",
        "git" if has("push") => "it sends your work to a remote",
        "git"
            if ["reset", "clean", "rebase", "restore", "checkout", "stash"]
                .iter()
                .any(|x| has(x)) =>
        {
            "it can discard changes or rewrite history"
        }
        "gh" if has("token") || (has("auth") && !has("status")) => "it handles your GitHub login",
        "gh" if has("merge") => {
            "it merges a pull request (pr_merge shows what GitHub reports first)"
        }
        "gh" => "it acts on GitHub as you",
        "curl" | "wget" | "ssh" | "scp" | "rsync" | "nc" | "ftp" | "sftp" | "telnet" => {
            "it talks to another machine"
        }
        "env" | "printenv" | "security" | "pass" | "gpg" | "op" | "keychain" | "ssh-add" => {
            "it can show logins and keys"
        }
        "cat" | "head" | "tail" | "less" | "more" | "cp" | "ls" | "grep" | "rg" | "stat"
            if secret_path =>
        {
            "it reads a place that holds logins or keys"
        }
        "chmod" | "chown" | "kill" | "pkill" | "killall" | "launchctl" | "systemctl"
        | "defaults" | "crontab" | "osascript" | "open" | "docker" | "podman" | "kubectl" => {
            "it changes how the computer or its programs run"
        }
        "brew" | "pip" | "pip3" | "apt" | "apt-get" | "npm" | "pnpm" | "yarn" | "bun" | "cargo"
        | "go" | "gem" | "uv" | "npx" | "bunx" | "pipx" => "it installs software or runs a program",
        _ => "HQ does not recognise this command as one it can run on its own",
    }
}

#[cfg(test)]
mod tests;
