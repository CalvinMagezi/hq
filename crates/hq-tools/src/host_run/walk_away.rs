//! Which `host_run` commands are ordinary work in a project, beyond the workspace kinds of
//! `class.rs`: what walk-away mode runs with no card (`hq_core::walk_away`,
//! `docs/security/WALK_AWAY.md`).
//!
//! Builds, tests, installs from a project's lockfile, a script of the project, codegen, git work on
//! a feature branch and a push of one, forced after a rebase, its pull request, and a shell line
//! made only of those and of looks (`shell.rs`). What is never covered is decided here by shape,
//! not by intent:
//!
//! - a push to a default or release branch, or any push with a refspec, a delete, another remote;
//! - anything that publishes, deploys, releases or signs in, or reaches a person or a host
//!   (`tools.rs`);
//! - `sudo`, a shell line with anything in it to expand or a file outside the project to write, an interpreter given
//!   code (`python -c`), a package runner given a tool this list does not name, and the system
//!   package managers;
//! - any path that leaves the project folder (an absolute path elsewhere, `~`, `..`), alone or
//!   after `=`;
//! - a delete, a move or a copy, `git reset --hard`, `git restore` and `git clean`, unless a restore
//!   point is taken first (`restore.rs`): they are [`Kind::Reversible`], run only with one, and
//!   otherwise do not run at all (the host refuses a path git ignores, a nested repository, the
//!   repository's own `.git`, or more than it keeps);
//! - git that writes a default or release branch (commit, rebase, merge...), because that is the
//!   floor. Which branch is checked out is read on the computer the command runs on
//!   ([`super::repo_facts`]).
//!
//! `hq_tools::charter::classify_in` reads this for the owner's walk-away charter.

use hq_core::publish_check::{BOUND_REMOTE_NAME, is_protected_branch};
use serde_json::{Value, json};

use super::class::{self, Class};
use super::probe::{self, inside_path, plain_cwd};

pub(super) mod shell;
mod tools;

use shell::Joined;

/// What a walk-away covers of a command, beyond a workspace kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// A build, test, install, script or git step inside the project folder.
    Command,
    /// A push of a feature branch to `origin`; `force` after a rebase.
    Push { branch: String, force: bool },
    /// `gh pr create` from the branch that is checked out, with its words in the command.
    PullRequest,
    /// A delete, move or copy of paths inside the folder, `git reset --hard`, `git restore` or
    /// `git clean`: runs only when the host has taken a restore point first. `paths` are the words
    /// it touches, which the host checks.
    Reversible { paths: Vec<String> },
}

/// One command as this module reads it.
struct Read {
    kind: Kind,
    /// The folder the work happens in: the call's own, or the one a shell line first enters.
    folder: String,
    /// Whether it writes the branch that is checked out there.
    writes: bool,
}

const MAX_WORDS: usize = 40;
const MAX_MESSAGE_CHARS: usize = 4000;

fn words(args: &Value) -> Option<Vec<&str>> {
    let v: Vec<&str> = args
        .get("argv")?
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<_>>()?;
    (!v.is_empty() && v.len() <= MAX_WORDS).then_some(v)
}

fn branch_word(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= 100
        && !w.starts_with(['-', '/', '.', '+'])
        && !w.contains("..")
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c))
}

/// `git checkout README.md` puts a file back and loses what was changed in it, so a name with a
/// file's ending is not read as a branch. `release/1.2` and `v1.2.3` are still branches.
fn names_a_file(w: &str) -> bool {
    w.rsplit('/').next().is_some_and(|name| {
        name.rsplit_once('.').is_some_and(|(_, ending)| {
            ending.starts_with(|c: char| c.is_ascii_alphabetic()) && ending.len() <= 5
        })
    })
}

/// What kind of walk-away command this is, or `None` when it is not one.
pub fn kind(args: &Value) -> Option<Kind> {
    read(args).map(|r| r.kind)
}

/// The folder the command works in: where a shell line that starts with `cd <folder> &&` goes, else
/// the call's own. The charter's folders, the checked-out branch and a restore point are about
/// this one.
pub fn folder(args: &Value) -> String {
    read(args).map_or_else(|| cwd_of(&probe::in_folder(args)), |r| r.folder)
}

/// Whether the command writes the branch that is checked out (commit, merge, rebase...), which the
/// gate refuses on a default or release branch: only the owner's merge reaches those.
pub fn writes_current_branch(args: &Value) -> bool {
    if let Some(r) = read(args) {
        return r.writes;
    }
    let args = probe::in_folder(args);
    words(&args).is_some_and(|argv| writes_branch(&argv))
}

/// Whether what the command may do depends on the repository it runs in: its checked-out branch,
/// or where `origin` points.
pub fn needs_repo_facts(args: &Value) -> bool {
    read(args).is_some_and(|r| r.writes || matches!(r.kind, Kind::Push { .. } | Kind::PullRequest))
        || writes_current_branch(args)
}

fn cwd_of(args: &Value) -> String {
    args.get("cwd")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn read(args: &Value) -> Option<Read> {
    let args = &probe::in_folder(args);
    let cwd = cwd_of(args);
    if !plain_cwd(&cwd) {
        return None;
    }
    let argv = words(args)?;
    let found = match shell::line(&argv) {
        Some(line) => script(line, &cwd)?,
        None => Read {
            kind: one(&argv, &cwd)?,
            writes: writes_branch(&argv),
            folder: cwd,
        },
    };
    // A background job runs in the helper sandbox, with no logins and nothing to wait for its end.
    (!super::jobs::background(args) || found.kind == Kind::Command).then_some(found)
}

/// One command, no shell.
fn one(argv: &[&str], cwd: &str) -> Option<Kind> {
    if argv.iter().any(|w| gives_orders(cwd, w)) {
        return None;
    }
    match argv.split_first()? {
        (&"git", rest) => git(rest, cwd),
        (&"gh", rest) => pull_request(rest).then_some(Kind::PullRequest),
        (program @ (&"rm" | &"mv" | &"cp"), rest) => files(program, rest, cwd),
        _ => tools::ordinary(argv, cwd).then_some(Kind::Command),
    }
}

/// Whether `word`, as a path from `cwd`, is or is in what another program takes orders from later
/// (git, a coding agent). A command that writes one is not ordinary work: it runs sealed, where the
/// host sees to it that nothing of the kind is left behind.
fn gives_orders(cwd: &str, word: &str) -> bool {
    let path = std::path::Path::new(cwd).join(word);
    path.ancestors().any(hq_core::restore_point::runs_later)
        || path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(".claude"))
}

/// A shell line whose every step is ordinary work or a look, in one project folder.
fn script(line: &str, cwd: &str) -> Option<Read> {
    let steps = shell::steps(line)?;
    let (mut base, mut here) = (cwd.to_string(), cwd.to_string());
    // The branch a step before this one switched to; until then it is the one checked out.
    let mut switched: Option<String> = None;
    let (mut started, mut writes, mut entered) = (false, false, false);
    // Whether a folder entered or a branch switched to may not have been: `cd a && b; c` runs `c`
    // where the line began when there is no `a`.
    let mut unsure = false;
    // What the steps delete, move or write over, from `base`; `None` while nothing needs a point.
    let mut touched: Option<Vec<String>> = None;
    for (i, step) in steps.iter().enumerate() {
        let regardless = matches!(step.joined, Joined::Or | Joined::Then);
        unsure |= regardless && (entered || switched.is_some());
        let argv = shell::without_settings(&step.argv)?;
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        if !step.writes.is_empty() {
            if unsure
                || step
                    .writes
                    .iter()
                    .any(|w| !inside_path(w) || gives_orders(&here, w))
            {
                return None;
            }
            started = true;
            // A log is written again by every run, so nobody asks for the last one back.
            let kept = step.writes.iter().filter(|w| !w.ends_with(".log"));
            let kept: Vec<String> = kept.cloned().collect();
            if !kept.is_empty() {
                touch(&mut touched, kept, &here, &base)?;
            }
        }
        if step.joined == Joined::Pipe {
            if !shell::reshapes(&argv) {
                return None;
            }
            continue;
        }
        match argv.as_slice() {
            ["cd", dir] => {
                if unsure || step.joined == Joined::Or {
                    return None;
                }
                if steps.get(i + 1).is_none_or(|n| n.joined != Joined::And) {
                    return None;
                }
                here = entered_folder(dir, &here)?;
                if !started {
                    base.clone_from(&here);
                }
                entered = true;
            }
            ["set", "-e" | "-eu" | "-ex" | "-eux"]
            | ["set", "-eo" | "-euo" | "-o", "pipefail"]
            | ["true" | ":"]
            | ["exit", "0"] => {}
            ["echo" | "printf", ..] => {}
            _ => {
                let call = probe::in_folder(&json!({ "cwd": here, "argv": argv }));
                let at = cwd_of(&call);
                let argv = words(&call)?;
                started = true;
                if unsure && (entered || writes_branch(&argv)) {
                    return None;
                }
                if at != base && tools::below(&at, &base).is_none() {
                    return None;
                }
                if let Kind::Reversible { paths } = step_runs(&call, &argv, &at)? {
                    if unsure {
                        return None;
                    }
                    touch(&mut touched, paths, &at, &base)?;
                }
                if let Some(to) = switches_to(&argv) {
                    // `make || git switch x`: only sometimes switched.
                    unsure |= step.joined == Joined::Or;
                    switched = Some(to.to_string());
                }
                if writes_branch(&argv) {
                    match &switched {
                        Some(to) if is_protected_branch(to, None) => return None,
                        Some(_) => {}
                        // Another folder can be another repository, on another branch.
                        None if at != base => return None,
                        None => writes = true,
                    }
                }
            }
        }
    }
    started.then_some(Read {
        kind: match touched {
            Some(paths) => Kind::Reversible { paths },
            None => Kind::Command,
        },
        folder: base,
        writes,
    })
}

/// Adds `paths`, named from the folder `at`, to what a line touches, named from `base`.
fn touch(
    touched: &mut Option<Vec<String>>,
    paths: Vec<String>,
    at: &str,
    base: &str,
) -> Option<()> {
    let below = if at == base {
        String::new()
    } else {
        format!("{}/", tools::below(at, base)?)
    };
    let all = touched.get_or_insert_default();
    all.extend(paths.into_iter().map(|p| format!("{below}{p}")));
    (all.len() <= hq_core::restore_point::MAX_PATHS).then_some(())
}

/// Where `cd <dir>` goes from `here`: a full path to a project-shaped folder, or one inside `here`.
fn entered_folder(dir: &str, here: &str) -> Option<String> {
    let dir = if dir.len() > 1 {
        dir.trim_end_matches('/')
    } else {
        dir
    };
    if dir == "." {
        return Some(here.to_string());
    }
    if dir.starts_with('/') {
        return plain_cwd(dir).then(|| dir.to_string());
    }
    inside_path(dir).then(|| format!("{}/{dir}", here.trim_end_matches('/')))
}

/// Whether one step of a shell line may run: a look, a workspace command or ordinary work. Not a
/// push, a pull request or a clone, which are judged and run as calls of their own, and not a search
/// of whole folders, which HQ only runs with its own list of files to skip. A delete, move, copy or
/// reset is one the whole line then needs a restore point for.
fn step_runs(call: &Value, argv: &[&str], cwd: &str) -> Option<Kind> {
    let runs = match class::class_of(call) {
        Class::Read => {
            let walks = |w: &&str| {
                *w == "--recursive"
                    || (w.starts_with('-') && !w.starts_with("--") && w.contains(['r', 'R']))
            };
            match argv {
                ["rg", ..] => false,
                ["grep", rest @ ..] => !rest.iter().any(walks),
                ["gh" | "gws" | "az" | "kubectl" | "vercel", ..] => false,
                _ => true,
            }
        }
        Class::Workspace => !matches!(argv, ["git", "push" | "clone", ..]),
        Class::Sensitive => {
            return one(argv, cwd).filter(|k| matches!(k, Kind::Command | Kind::Reversible { .. }));
        }
    };
    runs.then_some(Kind::Command)
}

/// The branch a command leaves checked out, when it changes it.
fn switches_to<'a>(argv: &[&'a str]) -> Option<&'a str> {
    match argv {
        ["git", "switch" | "checkout", "-b" | "-c", name, ..] => Some(name),
        ["git", "switch" | "checkout", name] => Some(name),
        _ => None,
    }
}

/// The git subcommands that move the checked-out branch or put a commit on it.
fn writes_branch(argv: &[&str]) -> bool {
    let ["git", sub, rest @ ..] = argv else {
        return false;
    };
    let undoes = rest.contains(&"--abort") || rest.contains(&"--quit");
    match *sub {
        "commit" | "merge" | "rebase" | "cherry-pick" | "revert" | "am" => !undoes,
        // Only ever forward, to what the remote already has.
        "pull" => !rest.contains(&"--ff-only"),
        // With paths it only changes what is staged.
        "reset" => !matches!(rest, [] | ["HEAD"] | ["--", ..] | ["HEAD", "--", ..]),
        _ => false,
    }
}

fn message(w: &str) -> bool {
    !w.trim().is_empty()
        && w.chars().count() <= MAX_MESSAGE_CHARS
        && w.chars().all(|c| !c.is_control() || c == '\n' || c == '\t')
}

fn git(rest: &[&str], cwd: &str) -> Option<Kind> {
    let (sub, tail) = rest.split_first()?;
    let command = |ok: bool| ok.then_some(Kind::Command);
    let paths_inside = |paths: &[&str]| {
        !paths.is_empty()
            && paths
                .iter()
                .all(|w| *w == "." || inside_path(tools::below(w, cwd).unwrap_or(w)))
    };
    match *sub {
        "push" => push(tail),
        "commit" => command(commit(tail)),
        "add" => command(
            !tail.is_empty()
                && tail
                    .iter()
                    .all(|w| matches!(*w, "-A" | "--all" | "-u" | "--") || paths_inside(&[w])),
        ),
        // The checked-out branch onto a plain branch, or carrying one on or off.
        "rebase" => command(match tail {
            ["--continue" | "--abort" | "--skip" | "--quit"] => true,
            ["--onto", to, from] | ["--onto", to, from, _] => branch_word(to) && branch_word(from),
            ["--autostash", onto] | [onto] => branch_word(onto),
            _ => false,
        }),
        "merge" | "cherry-pick" | "revert" => command(match tail {
            ["--continue" | "--abort" | "--skip" | "--quit"] => true,
            _ => {
                let (flags, refs): (Vec<&str>, Vec<&str>) =
                    tail.iter().copied().partition(|w| w.starts_with('-'));
                flags.iter().all(|w| {
                    matches!(
                        *w,
                        "--no-edit" | "--no-ff" | "--ff-only" | "--squash" | "--no-commit" | "-x"
                    )
                }) && (1..=10).contains(&refs.len())
                    && refs.iter().all(|w| probe::revision(w))
            }
        }),
        "checkout" | "switch" => match tail {
            ["-"] => command(true),
            ["-b" | "-c", name] => command(branch_word(name)),
            ["-b" | "-c", name, start] => command(branch_word(name) && branch_word(start)),
            [name] if branch_word(name) && !names_a_file(name) => command(true),
            // Files put back as they were committed: what was not committed goes.
            ["--", paths @ ..] if *sub == "checkout" => put_back(paths, cwd),
            _ => None,
        },
        "restore" => match tail {
            ["--staged", paths @ ..] => command(paths_inside(paths)),
            _ => put_back(tail, cwd),
        },
        "branch" => command(match tail {
            [name] | [name, _] if name.starts_with('-') => match tail {
                // `-D` too: git says which commit it was, and keeps that for weeks.
                ["-d" | "-D" | "--delete", name] | ["-m", name] => {
                    branch_word(name) && !is_protected_branch(name, None)
                }
                _ => false,
            },
            [name] => branch_word(name),
            [name, start] => branch_word(name) && branch_word(start),
            _ => false,
        }),
        // Here only: a push of one is a push. A deleted one is named with its commit.
        "tag" => command(match tail {
            ["-d" | "--delete", name] => branch_word(name),
            ["-a", name, "-m", text] | ["-a", "-m", text, name] | ["-m", text, name] => {
                branch_word(name) && message(text)
            }
            ["-a", name, "-m", text, at] => {
                branch_word(name) && message(text) && probe::revision(at)
            }
            [name] => branch_word(name),
            [name, at] => branch_word(name) && probe::revision(at),
            _ => false,
        }),
        "fetch" | "pull" => command(
            tail.iter().all(|w| {
                matches!(
                    *w,
                    "--prune"
                        | "-p"
                        | "--all"
                        | "--tags"
                        | "--quiet"
                        | "-q"
                        | "--rebase"
                        | "--ff-only"
                        | "--no-rebase"
                        | "--autostash"
                        | "--unshallow"
                ) || branch_word(w)
            }) && tail.iter().filter(|w| !w.starts_with('-')).count() <= 4,
        ),
        "reset" => reset(tail, cwd),
        "clean" => clean(tail),
        "rm" => command(match tail {
            ["-r", "--cached", paths @ ..] | ["--cached" | "-r", paths @ ..] | paths => {
                paths_inside(paths) && !paths.contains(&".")
            }
        }),
        "mv" => command(tail.len() >= 2 && paths_inside(tail)),
        "apply" | "am" => command(match tail {
            ["--check" | "--3way" | "--index" | "--stat", paths @ ..] | paths => {
                matches!(paths, ["--abort" | "--continue" | "--skip"]) || paths_inside(paths)
            }
        }),
        "stash" => command(match tail {
            [] | ["pop" | "apply" | "list" | "show"] => true,
            ["push", rest @ ..] => match rest {
                ["-u", "-m", text] | ["-m", text] => message(text),
                [] | ["-u" | "--include-untracked" | "--keep-index"] => true,
                _ => false,
            },
            _ => false,
        }),
        "worktree" => command(worktree(tail)),
        "submodule" => command(matches!(
            tail,
            ["update"] | ["update", "--init"] | ["update", "--init", "--recursive"]
        )),
        "lfs" => command(matches!(tail, ["pull" | "fetch" | "status"])),
        _ => None,
    }
}

/// `git commit` with its message in the command: what is staged, or everything tracked with `-a`.
fn commit(tail: &[&str]) -> bool {
    let mut i = 0;
    let mut said = false;
    while i < tail.len() {
        match tail[i] {
            "-m" | "-am" | "--message" => {
                i += 1;
                if !tail.get(i).is_some_and(|m| message(m)) {
                    return false;
                }
                said = true;
            }
            "-a" | "--all" | "-s" | "--signoff" | "-q" | "--quiet" | "--allow-empty" => {}
            // Without its own message an amend keeps the one there was, or it opens an editor.
            "--amend" => {}
            "--no-edit" => said = true,
            _ => return false,
        }
        i += 1;
    }
    said
}

/// `git restore <path>...`, `git checkout -- <path>...`.
fn put_back(paths: &[&str], cwd: &str) -> Option<Kind> {
    let paths = named(paths.iter().copied(), cwd)?;
    (!paths.is_empty()).then_some(Kind::Reversible { paths })
}

/// The words as paths relative to the folder, or `None` when one leaves it, is a pattern or is
/// secret-shaped.
fn named<'a>(words: impl Iterator<Item = &'a str>, cwd: &str) -> Option<Vec<String>> {
    let paths: Vec<String> = words
        .map(|w| {
            let w = tools::below(w, cwd).unwrap_or(w);
            (inside_path(w) && !w.contains(['*', '?', '['])).then(|| w.to_string())
        })
        .collect::<Option<_>>()?;
    (paths.len() <= hq_core::restore_point::MAX_PATHS).then_some(paths)
}

/// `git worktree add|remove|prune|list`: a copy of the project inside it or right beside it.
/// Removing one with changes in it needs `--force`, which is not here.
fn worktree(tail: &[&str]) -> bool {
    let place = |w: &str| {
        let own = w.strip_prefix("../").filter(|name| !name.contains('/'));
        inside_path(own.unwrap_or(w))
    };
    match tail {
        ["list" | "prune"] => true,
        ["remove", path] => place(path),
        ["add", path] => place(path),
        ["add", path, start] => place(path) && branch_word(start),
        ["add", "-b", name, path] | ["add", path, "-b", name] => place(path) && branch_word(name),
        ["add", "-b", name, path, start] | ["add", path, "-b", name, start] => {
            place(path) && branch_word(name) && branch_word(start)
        }
        _ => false,
    }
}

/// `gh pr create` for the branch that is checked out, title and text in the command, with nothing
/// credential-shaped in them. No reviewer or assignee (that writes to a person), no other
/// repository, no file HQ has not read.
fn pull_request(rest: &[&str]) -> bool {
    let ["pr", "create", rest @ ..] = rest else {
        return false;
    };
    let secrets = hq_core::publish_check::env_secrets();
    let clean = |w: &str| message(w) && hq_core::publish_check::check_content(w, &secrets).is_ok();
    let (mut title, mut i) = (false, 0);
    while i < rest.len() {
        match rest[i] {
            flag @ ("--title" | "-t" | "--body" | "-b") => {
                i += 1;
                if !rest.get(i).is_some_and(|w| clean(w)) {
                    return false;
                }
                title |= matches!(flag, "--title" | "-t");
            }
            "--base" | "-B" | "--label" | "-l" => {
                i += 1;
                if !rest.get(i).is_some_and(|w| branch_word(w)) {
                    return false;
                }
            }
            "--fill" | "--fill-first" => title = true,
            "--draft" | "-d" => {}
            _ => return false,
        }
        i += 1;
    }
    title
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

/// `rm`, `mv` or `cp` with plain flags and plain paths inside the folder, no glob characters.
fn files(program: &str, rest: &[&str], cwd: &str) -> Option<Kind> {
    let (shorts, longs) = file_flags(program);
    let mut paths: Vec<&str> = Vec::new();
    for w in rest {
        if w.starts_with("--") {
            if *w == "--" || !longs.contains(w) {
                return None;
            }
        } else if let Some(bundle) = w.strip_prefix('-').filter(|b| !b.is_empty()) {
            if !bundle.chars().all(|c| shorts.contains(c)) {
                return None;
            }
        } else {
            paths.push(w);
        }
    }
    let paths = named(paths.into_iter(), cwd)?;
    let needed = if program == "rm" { 1 } else { 2 };
    (paths.len() >= needed).then_some(Kind::Reversible { paths })
}

/// `git reset [--hard | --soft | --mixed] [HEAD | HEAD~N | HEAD^ | ORIG_HEAD | <branch>]`, or
/// `git reset [HEAD] -- <path>...` to unstage. Only `--hard` changes files.
fn reset(tail: &[&str], cwd: &str) -> Option<Kind> {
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
        [] | ["--soft" | "--mixed"] => Some(Kind::Command),
        ["--soft" | "--mixed", target] | [target] if target_ok(target) => Some(Kind::Command),
        ["HEAD", "--", paths @ ..] | ["--", paths @ ..] if !paths.is_empty() => {
            named(paths.iter().copied(), cwd).map(|_| Kind::Command)
        }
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
            if remote == BOUND_REMOTE_NAME
                && branch_word(branch)
                && !is_protected_branch(branch, None) =>
        {
            Some(Kind::Push {
                branch: branch.to_string(),
                force,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
