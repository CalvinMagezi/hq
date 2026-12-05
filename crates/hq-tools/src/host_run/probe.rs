//! The read-only commands `host_run` runs without a card.
//!
//! Learning a program on the owner's computer takes a handful of looks: is it installed, which
//! version, what does `--help` say. Asking the owner to approve each one would make the owner the
//! loop. So a fixed set of shapes runs without a card, and everything else still asks.
//!
//! This is a list of shapes, not a judgement about intent. A call is a probe only when the whole
//! command matches one shape below word for word. Anything else (a redirect, a pipe, a variable, a
//! path that leaves the folder, a flag nobody listed) is not a probe and keeps the exact-command
//! card. The check is pure and runs in the approval layer; the tool re-checks the folder against
//! the computer's real paths before it reads a file (`run`), so a link cannot lead out.
//!
//! A probe never runs on a turn with nobody to ask, and one that reads files, history or GitHub
//! also asks once the chat read outside text (governance, `host_probe_unasked`). A look at a
//! program's own words (`which`, `--version`, `--help`) runs in a tainted chat too: there is one
//! long chat, and it cannot carry anything out.

use serde_json::Value;

/// What a probe reads, which decides whether its output taints the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `which`, `--version`, `--help`: text the program's own author wrote.
    Static,
    /// Files, repository history, GitHub: text other people may have written.
    Reads,
}

const MAX_PATHS: usize = 8;
const MAX_LOG_COUNT: u32 = 200;
const MAX_HEAD_LINES: u32 = 1000;

/// Programs that run what they are given, so `<prog> something --help` could run `something`.
const RUNNERS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "ksh",
    "csh",
    "tcsh",
    "env",
    "sudo",
    "doas",
    "su",
    "xargs",
    "nohup",
    "nice",
    "time",
    "watch",
    "timeout",
    "exec",
    "eval",
    "command",
    "builtin",
    "ssh",
    "scp",
    "open",
    "osascript",
    "npx",
    "bunx",
    "pnpx",
    "uvx",
    "pipx",
    "docker",
    "podman",
    "kubectl",
    "find",
    "awk",
    "sed",
    "perl",
    "ruby",
    "php",
    "lua",
    "deno",
    "tclsh",
    "expect",
];
/// Interpreters: `--version` is a fine probe, but a word after the name could be a script to run.
const INTERPRETERS: &[&str] = &["python", "python3", "node", "bun", "java", "go", "swift"];
/// Subcommands that run something else.
const RUNNING_SUBCOMMANDS: &[&str] = &[
    "run",
    "exec",
    "x",
    "dlx",
    "start",
    "shell",
    "repl",
    "script",
    "eval",
    "do",
    "test",
    "serve",
    "install",
    "add",
    "remove",
    "uninstall",
    "update",
    "upgrade",
    "publish",
    "login",
    "logout",
];

/// A folder or file name that holds secrets, so a probe never reads into it.
pub fn sensitive_name(component: &str) -> bool {
    let c = component.to_ascii_lowercase();
    const EXACT: &[&str] = &[
        ".ssh",
        ".aws",
        ".gnupg",
        ".gpg",
        ".kube",
        ".docker",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".git",
        ".git-credentials",
        ".config",
        ".azure",
        ".password-store",
        "keychain",
        "keychains",
    ];
    const STARTS: &[&str] = &[".env", "id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"];
    const ENDS: &[&str] = &[".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".kdbx"];
    const HAS: &[&str] = &[
        "secret",
        "token",
        "password",
        "passwd",
        "credential",
        "private_key",
    ];
    EXACT.contains(&c.as_str())
        || STARTS.iter().any(|s| c.starts_with(s))
        || ENDS.iter().any(|s| c.ends_with(s))
        || HAS.iter().any(|s| c.contains(s))
}

fn words(args: &Value) -> Option<Vec<&str>> {
    args.get("argv")?
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect()
}

fn cwd_of(args: &Value) -> &str {
    args.get("cwd").and_then(Value::as_str).unwrap_or_default()
}

/// Letters, digits and the few marks a program name, flag value or branch uses.
pub(super) fn plain(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= 120
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-/=,:@".contains(c))
}

pub(super) fn program_name(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= 60
        && !w.starts_with(['-', '.'])
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
}

fn subcommand(w: &str) -> bool {
    w.len() <= 30
        && w.starts_with(|c: char| c.is_ascii_lowercase())
        && w.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c))
}

/// A path inside the folder the command runs in: relative, no `..`, nothing secret-shaped.
pub fn inside_path(w: &str) -> bool {
    plain(w)
        && !w.starts_with(['/', '-', '~'])
        && w.split('/').all(|c| c != ".." && !sensitive_name(c))
}

/// The folder the command runs in, as written: absolute, no `..`, nothing secret-shaped.
pub fn plain_cwd(cwd: &str) -> bool {
    cwd.starts_with('/')
        && cwd.split('/').all(|c| c != ".." && !sensitive_name(c))
        && cwd.split('/').filter(|c| !c.is_empty()).count() >= 2
}

fn number(w: &str, max: u32) -> bool {
    w.parse::<u32>().is_ok_and(|n| (1..=max).contains(&n))
}

/// A revision: a branch, tag, commit or a range of them. No path, no flag, no reflog syntax.
pub(super) fn revision(w: &str) -> bool {
    w.len() <= 100
        && !w.starts_with(['-', '/', '~', '^', '.'])
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-/~^".contains(c))
        && w.split('/')
            .all(|c| !c.is_empty() && c != ".." && !sensitive_name(c))
}

/// Which read-only shape `args` is, or `None` when it is anything else (and so asks).
pub fn classify(args: &Value) -> Option<Kind> {
    let argv = words(args)?;
    let prog = *argv.first()?;
    if !program_name(prog) || argv.iter().any(|w| w.chars().any(char::is_control)) {
        return None;
    }
    // Which shape first, then the folder: only a file read cares where it runs.
    let kind = match prog {
        "which" => (argv.len() >= 2
            && argv.len() <= 1 + MAX_PATHS
            && argv[1..].iter().all(|w| program_name(w)))
        .then_some(Kind::Static),
        "ls" => ls(&argv[1..]).then_some(Kind::Reads),
        "cat" => (argv.len() >= 2
            && argv.len() <= 1 + MAX_PATHS
            && argv[1..].iter().all(|w| inside_path(w)))
        .then_some(Kind::Reads),
        "head" => head(&argv[1..]).then_some(Kind::Reads),
        "git" => git(&argv[1..]),
        "gh" => gh(&argv[1..]),
        _ => None,
    }
    .or_else(|| informational(&argv));
    match kind {
        Some(Kind::Reads) if !plain_cwd(cwd_of(args)) => None,
        other => other,
    }
}

/// `<prog> --version` and `<prog> [sub [sub]] --help`.
fn informational(argv: &[&str]) -> Option<Kind> {
    let prog = argv[0];
    if argv.len() < 2 || RUNNERS.contains(&prog) {
        return None;
    }
    let last = *argv.last()?;
    if argv.len() == 2 && matches!(last, "--version" | "-V") {
        return Some(Kind::Static);
    }
    let help = matches!(last, "--help" | "-h");
    let subs = &argv[1..argv.len() - 1];
    (help
        && subs.len() <= 2
        && !INTERPRETERS.contains(&prog)
        && subs
            .iter()
            .all(|s| subcommand(s) && !RUNNING_SUBCOMMANDS.contains(s)))
    .then_some(Kind::Static)
}

fn ls(rest: &[&str]) -> bool {
    let mut paths = 0;
    for w in rest {
        if let Some(flags) = w.strip_prefix('-') {
            if flags.is_empty() || !flags.chars().all(|c| "lahAtSrF1".contains(c)) {
                return false;
            }
        } else if inside_path(w) {
            paths += 1;
        } else {
            return false;
        }
    }
    paths <= MAX_PATHS
}

fn head(rest: &[&str]) -> bool {
    let mut at = 0;
    if rest.first() == Some(&"-n") {
        if !rest.get(1).is_some_and(|n| number(n, MAX_HEAD_LINES)) {
            return false;
        }
        at = 2;
    } else if let Some(n) = rest.first().and_then(|w| w.strip_prefix('-')) {
        if !number(n, MAX_HEAD_LINES) {
            return false;
        }
        at = 1;
    }
    let files = &rest[at..];
    !files.is_empty() && files.len() <= MAX_PATHS && files.iter().all(|w| inside_path(w))
}

/// `git status`, `git log`, `git diff` in their plain forms. A flag that writes a file, opens an
/// editor or runs a program is not on the list.
/// Checks the flag at `rest[0]`; steps the index past a value word it takes.
type FlagCheck = fn(&[&str], &mut usize) -> bool;

fn git(rest: &[&str]) -> Option<Kind> {
    let (sub, rest) = rest.split_first()?;
    let (flags_ok, takes_revs, takes_paths): (FlagCheck, bool, bool) = match *sub {
        "status" => (status_flag, false, false),
        "log" => (log_flag, true, true),
        "diff" => (diff_flag, true, true),
        _ => return None,
    };
    let mut i = 0;
    let (mut revs, mut after_dashes) = (0, false);
    while i < rest.len() {
        let w = rest[i];
        if after_dashes {
            if !takes_paths || !inside_path(w) {
                return None;
            }
        } else if w == "--" {
            after_dashes = true;
        } else if w.starts_with('-') {
            if !flags_ok(&rest[i..], &mut i) {
                return None;
            }
        } else if takes_revs && revs < 2 && revision(w) {
            revs += 1;
        } else {
            return None;
        }
        i += 1;
    }
    Some(Kind::Reads)
}

/// Each `*_flag` checks the flag at `rest[0]` and, when it takes a value word, steps `i` past it.
fn status_flag(rest: &[&str], _i: &mut usize) -> bool {
    matches!(
        rest[0],
        "-s" | "-b"
            | "-sb"
            | "--short"
            | "--branch"
            | "--porcelain"
            | "--porcelain=v1"
            | "--porcelain=v2"
    )
}

fn log_flag(rest: &[&str], i: &mut usize) -> bool {
    let w = rest[0];
    if matches!(
        w,
        "--oneline"
            | "--stat"
            | "--graph"
            | "--decorate"
            | "--no-color"
            | "--name-only"
            | "--name-status"
            | "--shortstat"
            | "--no-merges"
            | "--first-parent"
            | "-p"
            | "--patch"
            | "--no-ext-diff"
            | "--no-textconv"
    ) {
        return true;
    }
    if w == "-n" {
        let ok = rest.get(1).is_some_and(|n| number(n, MAX_LOG_COUNT));
        if ok {
            *i += 1;
        }
        return ok;
    }
    if let Some(n) = w.strip_prefix("--max-count=") {
        return number(n, MAX_LOG_COUNT);
    }
    // `-5` is "the last five".
    w.strip_prefix('-')
        .is_some_and(|n| number(n, MAX_LOG_COUNT))
}

fn diff_flag(rest: &[&str], _i: &mut usize) -> bool {
    let w = rest[0];
    matches!(
        w,
        "--stat"
            | "--name-only"
            | "--name-status"
            | "--shortstat"
            | "--cached"
            | "--staged"
            | "--no-color"
            | "-p"
            | "--patch"
            | "--no-ext-diff"
            | "--no-textconv"
    ) || w
        .strip_prefix("--unified=")
        .or_else(|| w.strip_prefix("-U"))
        .is_some_and(|n| n.parse::<u32>().is_ok_and(|n| n <= 20))
}

const GH_NOUNS: &[&str] = &["pr", "issue", "run", "repo", "release", "workflow"];
/// Flags that take no value, and flags that take one plain value.
const GH_SWITCHES: &[&str] = &["--comments", "-c", "--log", "--log-failed"];
const GH_VALUED: &[&str] = &[
    "--json",
    "--limit",
    "-L",
    "--state",
    "--repo",
    "-R",
    "--branch",
    "--author",
    "--label",
    "--workflow",
    "--status",
];

/// `gh auth status`, and `gh <noun> view|list|status` (plus `checks` and `diff` on a pull
/// request). No `--web`, no template or jq expression.
fn gh(rest: &[&str]) -> Option<Kind> {
    if rest == ["auth", "status"] {
        return Some(Kind::Reads);
    }
    let (noun, rest) = rest.split_first()?;
    let (verb, rest) = rest.split_first()?;
    let verb_ok = match *verb {
        "view" | "list" | "status" => true,
        "checks" | "diff" => *noun == "pr",
        _ => false,
    };
    if !GH_NOUNS.contains(noun) || !verb_ok {
        return None;
    }
    let (mut positional, mut i) = (0, 0);
    while i < rest.len() {
        let w = rest[i];
        if let Some((flag, value)) = w.split_once('=')
            && GH_VALUED.contains(&flag)
            && plain(value)
        {
            // `--limit=5`
        } else if GH_SWITCHES.contains(&w) {
            // a switch
        } else if GH_VALUED.contains(&w) {
            i += 1;
            if !rest.get(i).is_some_and(|v| plain(v) && !v.starts_with('-')) {
                return None;
            }
        } else if !w.starts_with('-') && plain(w) && positional < 2 {
            positional += 1;
        } else {
            return None;
        }
        i += 1;
    }
    Some(Kind::Reads)
}

/// Whether the command reads files from the folder (so the tool checks the real paths first).
pub fn reads_files(args: &Value) -> bool {
    matches!(words(args).as_deref(), Some([p, ..]) if ["ls", "cat", "head"].contains(p))
}

/// The command a probe actually runs: the same words, with `git` told not to run anything the
/// repository's own config names (a file watcher, hooks, external diff or text converters).
pub fn safe_argv(argv: &[String]) -> Vec<String> {
    if argv.first().map(String::as_str) != Some("git") || argv.len() < 2 {
        return argv.to_vec();
    }
    let mut out: Vec<String> = [
        "git",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "--no-optional-locks",
    ]
    .map(String::from)
    .into();
    out.push(argv[1].clone());
    if matches!(argv[1].as_str(), "log" | "diff") {
        out.extend(["--no-ext-diff", "--no-textconv"].map(String::from));
    }
    out.extend(argv[2..].iter().cloned());
    out
}

#[cfg(test)]
mod tests;
