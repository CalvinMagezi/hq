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

mod paths;
pub use paths::{
    below_home, in_folder, look_folder, prints_a_file, readable_below_home,
    readable_in_termux_home, system_folder, system_path, system_top, target,
};

/// What a probe reads, which decides whether its output taints the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `which`, `--version`, `--help`: text the program's own author wrote.
    Static,
    /// Files, repository history, GitHub: text other people may have written.
    Reads,
    /// A strict read of a cloud account (`cloud.rs`): its text may come from other people, it
    /// reaches the network with the computer's logins, and running one trips the push tripwire.
    Cloud,
}

const MAX_PATHS: usize = 8;
/// Words after `git rev-parse`: several questions in one call are still one look.
const MAX_REV_WORDS: usize = 24;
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
    if hq_core::private_details::is_env_template(&c) {
        return false;
    }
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
        // What was typed at a shell or a prompt, passwords included.
        ".zsh_history",
        ".bash_history",
        ".sh_history",
        ".zsh_sessions",
        ".bash_sessions",
        ".python_history",
        ".node_repl_history",
        ".psql_history",
        ".mysql_history",
        ".sqlite_history",
        ".viminfo",
        ".lesshst",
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

/// Top folders that belong to the computer, not to the owner's work.
const SYSTEM_TOP: &[&str] = &[
    "etc",
    "var",
    "usr",
    "bin",
    "sbin",
    "System",
    "Library",
    "dev",
    "proc",
    "sys",
    "root",
    "boot",
    "private",
    "Applications",
    "cores",
    "Volumes",
];

/// The folder the command runs in, as written: absolute, no `..`, nothing secret-shaped, not one
/// of the computer's own folders, and not the home `Library` (mail, keychains, app data).
pub fn plain_cwd(cwd: &str) -> bool {
    let parts: Vec<&str> = cwd.split('/').filter(|c| !c.is_empty()).collect();
    cwd.starts_with('/')
        && cwd.split('/').all(|c| c != ".." && !sensitive_name(c))
        && parts.len() >= 2
        && !SYSTEM_TOP.contains(&parts[0])
        && !parts.contains(&"Library")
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
    let args = &in_folder(args);
    let argv = words(args)?;
    let prog = *argv.first()?;
    // Which shape first, then the folder: only a file read cares where it runs.
    let kind = by_its_words(&argv);
    let cwd = cwd_of(args);
    match kind {
        // `gh` reads GitHub, not the folder, so where it runs makes no difference.
        Some(Kind::Reads) if prog != "gh" && !look_folder(cwd) && !names_every_path(&argv) => None,
        // A search that walks everything under the folder is not a look at one project when the
        // folder is the home folder itself: mail, messages and app data sit below it.
        Some(Kind::Reads) if walks_down(&argv) && walks_home(&argv, cwd) => None,
        Some(Kind::Reads) if prints_a_file(prog) && names_a_home_file(&argv) => None,
        other => other,
    }
}

/// Which shape `argv` has by its words alone, wherever it runs.
pub(super) fn by_its_words(argv: &[&str]) -> Option<Kind> {
    let prog = *argv.first()?;
    if !program_name(prog) || argv.iter().any(|w| w.chars().any(char::is_control)) {
        return None;
    }
    match prog {
        "pwd" | "whoami" | "hostname" | "date" | "df" | "uptime" | "arch" | "sw_vers" | "id"
            if argv.len() == 1 =>
        {
            Some(Kind::Static)
        }
        "df" => disks(&argv[1..]).then_some(Kind::Static),
        "uname" => (argv.len() <= 2
            && argv[1..]
                .iter()
                .all(|w| matches!(*w, "-a" | "-s" | "-m" | "-r")))
        .then_some(Kind::Static),
        "wc" => counting(&argv[1..]).then_some(Kind::Reads),
        "tail" => head(&argv[1..]).then_some(Kind::Reads),
        "stat" | "file" => {
            (argv.len() >= 2 && argv.len() <= 1 + MAX_PATHS && argv[1..].iter().all(|w| target(w)))
                .then_some(Kind::Reads)
        }
        "du" => sizes(&argv[1..]).then_some(Kind::Reads),
        "tree" => tree(&argv[1..]).then_some(Kind::Reads),
        "grep" => search(&argv[1..], false).then_some(Kind::Reads),
        "rg" => search(&argv[1..], true).then_some(Kind::Reads),
        "which" => (argv.len() >= 2
            && argv.len() <= 1 + MAX_PATHS
            && argv[1..].iter().all(|w| program_name(w)))
        .then_some(Kind::Static),
        "ls" => ls(&argv[1..]).then_some(Kind::Reads),
        "cat" => {
            let files = if argv.get(1) == Some(&"-n") {
                &argv[2..]
            } else {
                &argv[1..]
            };
            (!files.is_empty() && files.len() <= MAX_PATHS && files.iter().all(|w| target(w)))
                .then_some(Kind::Reads)
        }
        "find" => finding(&argv[1..]).then_some(Kind::Reads),
        "diff" => comparing(&argv[1..]).then_some(Kind::Reads),
        "head" => head(&argv[1..]).then_some(Kind::Reads),
        "sed" => print_lines(&argv[1..]).then_some(Kind::Reads),
        "git" => git(&argv[1..]),
        "gh" => gh(&argv[1..]),
        "gws" | "az" | "kubectl" | "vercel" => super::cloud::read(argv).then_some(Kind::Cloud),
        _ => None,
    }
    .or_else(|| informational(argv))
}

/// Whether a file-reading look says in full everything it reads, so the folder it runs in does not
/// matter.
fn names_every_path(argv: &[&str]) -> bool {
    let named = file_words(argv);
    reads_program(argv[0]) && !named.is_empty() && named.iter().all(|w| w.starts_with('/'))
}

/// Whether a walk starts at the home folder itself, named in full or by running there, or at a
/// folder of the computer's that such a folder may sit below.
fn walks_home(argv: &[&str], cwd: &str) -> bool {
    let named = file_words(argv);
    let from_cwd = named.is_empty() || named.iter().any(|w| !w.starts_with('/'));
    (from_cwd && at_home(cwd)) || named.iter().any(|w| at_home(w) || system_top(w))
}

/// Whether a path written in full is a file directly in the home folder (or the folder itself).
fn names_a_home_file(argv: &[&str]) -> bool {
    file_words(argv)
        .iter()
        .any(|w| below_home(w).is_some_and(|parts| parts.len() < 2))
}

/// `df [-h] [path]`: how full the disks are. It prints sizes and where each disk is mounted. The
/// path is the root, a Mac's data disk, or one a look could name: never just any folder, since
/// asking about some folders makes the computer mount them.
fn disks(rest: &[&str]) -> bool {
    rest.len() <= 4
        && rest.iter().all(|w| {
            matches!(*w, "-h" | "-k" | "-H" | "-g" | "-m" | "-T" | "-i" | "-l")
                || matches!(*w, "/" | "/System/Volumes/Data" | "/home")
                || target(w)
        })
}

/// Whether the command reads every file below the folder it runs in.
pub(super) fn walks_down(argv: &[&str]) -> bool {
    match argv[0] {
        "find" | "rg" | "tree" | "du" => true,
        "diff" => argv[1..]
            .iter()
            .any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('r')),
        "grep" => argv[1..]
            .iter()
            .any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('r')),
        "ls" => argv[1..]
            .iter()
            .any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('R')),
        _ => false,
    }
}

/// The home folder itself (`/Users/<name>`, `/home/<name>` or Termux's), not a folder in it.
pub(super) fn at_home(dir: &str) -> bool {
    let parts: Vec<&str> = dir.split('/').filter(|c| !c.is_empty()).collect();
    paths::home_depth(&parts) == Some(parts.len())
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
            if flags.is_empty() || !flags.chars().all(|c| "lahAtSrF1dRpiGn".contains(c)) {
                return false;
            }
        } else if target(w) {
            paths += 1;
        } else {
            return false;
        }
    }
    paths <= MAX_PATHS
}

/// A glob for `find -name`: letters, digits and the marks a file name pattern uses.
fn glob(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= 80
        && !w.contains("..")
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-*?[]/".contains(c))
}

/// `find [path ...] [-maxdepth n] [-mindepth n] [-type f|d|l] [-name|-iname|-path|-ipath glob]
/// [-not]`: listing files under the folder. Nothing that runs a program, writes, deletes or
/// follows a link out (`-exec`, `-ok`, `-delete`, `-fprint`, `-L`).
fn finding(rest: &[&str]) -> bool {
    let at = rest
        .iter()
        .position(|w| w.starts_with('-') || *w == "!")
        .unwrap_or(rest.len());
    let (paths, tests) = rest.split_at(at);
    if paths.len() > MAX_PATHS || !paths.iter().all(|w| target(w)) {
        return false;
    }
    let mut i = 0;
    while i < tests.len() {
        match tests[i] {
            "-not" | "!" => {}
            "-maxdepth" | "-mindepth" => {
                i += 1;
                if !tests.get(i).is_some_and(|n| number(n, 12)) {
                    return false;
                }
            }
            "-type" => {
                i += 1;
                if !matches!(tests.get(i), Some(&("f" | "d" | "l"))) {
                    return false;
                }
            }
            "-name" | "-iname" | "-path" | "-ipath" => {
                i += 1;
                if !tests.get(i).is_some_and(|g| glob(g)) {
                    return false;
                }
            }
            _ => return false,
        }
        i += 1;
    }
    true
}

/// `diff [-u] [-q] [-r] [-w] [-b] a b`: two files or folders inside the folder.
fn comparing(rest: &[&str]) -> bool {
    let flags = rest.iter().take_while(|w| w.starts_with('-')).count();
    let files = &rest[flags..];
    rest[..flags]
        .iter()
        .all(|w| w.len() > 1 && w[1..].chars().all(|c| "uqrwbB".contains(c)))
        && files.len() == 2
        && files.iter().all(|w| target(w))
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
    !files.is_empty() && files.len() <= MAX_PATHS && files.iter().all(|w| target(w))
}

/// `sed -n <from>[,<to>]p file ...`: printing numbered lines. The script may only be line
/// addresses followed by `p`, so none of sed's commands that write, run or edit fits.
fn print_lines(rest: &[&str]) -> bool {
    let ["-n", script, files @ ..] = rest else {
        return false;
    };
    let line = |w: &str| w.parse::<u32>().is_ok_and(|n| n > 0);
    let range = |part: &str| {
        part.strip_suffix('p')
            .is_some_and(|addresses| match addresses.split_once(',') {
                Some((from, to)) => line(from) && (to == "$" || line(to)),
                None => line(addresses),
            })
    };
    script.split(';').all(range)
        && !files.is_empty()
        && files.len() <= MAX_PATHS
        && files.iter().all(|w| target(w))
}

/// `wc -l file ...`: counting lines, words or bytes of files inside the folder.
fn counting(rest: &[&str]) -> bool {
    let flags = rest.iter().take_while(|w| w.starts_with('-')).count();
    let files = &rest[flags..];
    rest[..flags]
        .iter()
        .all(|w| w.len() > 1 && w[1..].chars().all(|c| "lwcm".contains(c)))
        && !files.is_empty()
        && files.len() <= MAX_PATHS
        && files.iter().all(|w| target(w))
}

/// `du -sh path ...`: how big something inside the folder is.
fn sizes(rest: &[&str]) -> bool {
    let flags = rest.iter().take_while(|w| w.starts_with('-')).count();
    rest[..flags]
        .iter()
        .all(|w| w.len() > 1 && w[1..].chars().all(|c| "shkmc".contains(c)))
        && rest[flags..].len() <= MAX_PATHS
        && rest[flags..].iter().all(|w| target(w))
}

/// `tree [-d] [-L n] [path]`: the shape of a folder.
fn tree(rest: &[&str]) -> bool {
    let mut i = 0;
    let mut paths = 0;
    while i < rest.len() {
        match rest[i] {
            "-d" | "--dirsfirst" => {}
            "-L" => {
                i += 1;
                if !rest.get(i).is_some_and(|n| number(n, 8)) {
                    return false;
                }
            }
            w if target(w) => paths += 1,
            _ => return false,
        }
        i += 1;
    }
    paths <= MAX_PATHS
}

/// Words that name a file holding logins or keys, which a search never reads into.
const SEARCH_SKIPS: &[&str] = &[
    ".env*",
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "*.kdbx",
    "id_rsa*",
    "id_ed25519*",
    "id_ecdsa*",
    "*secret*",
    "*token*",
    "*password*",
    "*credential*",
    ".netrc",
    ".npmrc",
    ".pypirc",
];
const SEARCH_SKIP_DIRS: &[&str] = &[
    ".git", ".ssh", ".aws", ".gnupg", ".kube", ".docker", ".azure",
];

/// `grep` and `rg` (ripgrep) looking for one pattern in files inside the folder. Only plain
/// switches: nothing that runs a program (`rg --pre`), reads a pattern file, unzips with another
/// program or reaches hidden and ignored files (`-u`, `--hidden`); `safe_argv` adds the skips.
fn search(rest: &[&str], ripgrep: bool) -> bool {
    let switches = if ripgrep {
        "nilcwFvsSHhI1"
    } else {
        "rnilLcwFEvHhsIxq"
    };
    let (mut i, mut pattern, mut paths, mut files_mode) = (0, false, 0, false);
    while i < rest.len() {
        let w = rest[i];
        if ripgrep && w == "--files" {
            files_mode = true;
        } else if ripgrep
            && matches!(
                w,
                "--no-heading"
                    | "--line-number"
                    | "--ignore-case"
                    | "--files-with-matches"
                    | "--count"
                    | "--fixed-strings"
                    | "--word-regexp"
            )
        {
            // a plain switch
        } else if ripgrep && matches!(w, "-A" | "-B" | "-C" | "-m") {
            i += 1;
            if !rest.get(i).is_some_and(|n| number(n, 200)) {
                return false;
            }
        } else if ripgrep && w == "-t" {
            i += 1;
            if !rest.get(i).is_some_and(|t| subcommand(t)) {
                return false;
            }
        } else if let Some(letters) = w.strip_prefix('-') {
            if letters.is_empty() || !letters.chars().all(|c| switches.contains(c)) {
                return false;
            }
        } else if !pattern && !files_mode {
            if w.is_empty() || w.chars().count() > 200 || w.chars().any(char::is_control) {
                return false;
            }
            pattern = true;
        } else if target(w) {
            paths += 1;
        } else {
            return false;
        }
        i += 1;
    }
    (pattern || files_mode) && paths <= MAX_PATHS
}

/// `git status`, `git log`, `git diff` in their plain forms. A flag that writes a file, opens an
/// editor or runs a program is not on the list.
/// Checks the flag at `rest[0]`; steps the index past a value word it takes.
type FlagCheck = fn(&[&str], &mut usize) -> bool;

fn git(rest: &[&str]) -> Option<Kind> {
    // `git --no-pager log` is how a program asks for plain output; `safe_argv` drops the word.
    let rest = rest.strip_prefix(&["--no-pager"]).unwrap_or(rest);
    let (sub, rest) = rest.split_first()?;
    let (flags_ok, takes_revs, takes_paths): (FlagCheck, bool, bool) = match *sub {
        "status" => (status_flag, false, false),
        "log" | "show" => (log_flag, true, true),
        "diff" => (diff_flag, true, true),
        _ => return git_listing(sub, rest),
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
        } else if takes_revs && revs < 2 && (revision(w) || revision_path(w)) {
            revs += 1;
        } else {
            return None;
        }
        i += 1;
    }
    Some(Kind::Reads)
}

/// `HEAD:src/lib.rs`: a file as it was in a revision, with the path inside the folder.
fn revision_path(w: &str) -> bool {
    w.split_once(':')
        .is_some_and(|(rev, path)| revision(rev) && inside_path(path))
}

/// Free text of a search flag (`--author=`, `--grep=`): printable, short, and a single word of the
/// command, so it can never become another flag.
fn search_text(v: &str) -> bool {
    !v.is_empty() && v.chars().count() <= 80 && !v.chars().any(char::is_control)
}

/// A log format: a name (`oneline`) or `format:` with placeholders. Nothing here runs anything.
fn log_format(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 120
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "%:,|-_ .()/[]<>".contains(c))
}

/// A date for `--since=` and `--until=`: `2.weeks.ago`, `2026-12-01`, `yesterday`.
fn log_date(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 40
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || " .-_:".contains(c))
}

/// The read-only git commands with a fixed shape: listings of branches, remotes, tags, files and
/// stashes, who changed a line, and a revision's name. Nothing that writes, and no word that is
/// not a switch from the list, a revision or a path inside the folder.
fn git_listing(sub: &str, rest: &[&str]) -> Option<Kind> {
    let ok = match sub {
        "branch" => branches(rest),
        "remote" => matches!(rest, [] | ["-v"]),
        "tag" => matches!(rest, [] | ["-l"] | ["--list"]),
        "stash" => matches!(rest, ["list"] | ["show"] | ["show", "-p" | "--stat"]),
        "worktree" => matches!(rest, ["list"] | ["list", "--porcelain"]),
        "merge-base" => match rest {
            ["--is-ancestor", a, b] | [a, b] => revision(a) && revision(b),
            _ => false,
        },
        "ls-tree" => {
            let flags = rest.iter().take_while(|w| w.starts_with('-')).count();
            rest[..flags].iter().all(|w| {
                matches!(
                    *w,
                    "-r" | "-t" | "-l" | "-d" | "--name-only" | "--name-status"
                )
            }) && rest
                .get(flags)
                .is_some_and(|w| revision(w) || revision_path(w))
                && within(&rest[flags + 1..])
        }
        "cat-file" => {
            matches!(rest, ["-p" | "-t" | "-s" | "-e", what] if revision_path(what))
        }
        "describe" => rest.iter().all(|w| {
            matches!(
                *w,
                "--tags" | "--always" | "--dirty" | "--all" | "--long" | "--abbrev=0"
            ) || revision(w)
        }),
        "name-rev" => match rest {
            ["--name-only", rev] | [rev] => revision(rev),
            _ => false,
        },
        "show-ref" => rest.iter().all(|w| {
            matches!(
                *w,
                "--heads" | "--tags" | "--verify" | "--quiet" | "-q" | "--head" | "-s"
            ) || revision(w)
        }),
        "for-each-ref" => rest.iter().all(|w| {
            w.strip_prefix("--format=").is_some_and(log_format)
                || w.strip_prefix("--sort=").is_some_and(plain)
                || w.strip_prefix("--count=")
                    .is_some_and(|n| number(n, MAX_LOG_COUNT))
                || (!w.starts_with('-') && glob(w))
        }),
        "shortlog" => {
            rest.iter().all(|w| {
                matches!(
                    *w,
                    "-s" | "-n" | "-e" | "-sn" | "-ns" | "-sne" | "--all" | "--no-merges"
                ) || revision(w)
            }) && rest.iter().any(|w| !w.starts_with('-') || *w == "--all")
        }
        "config" => {
            matches!(
                rest,
                // A name alone reads it too; a value after it would write.
                [
                    "--get" | "--get-all",
                    "init.defaultBranch" | "user.name" | "user.email"
                ] | ["init.defaultBranch" | "user.name" | "user.email"]
            ) || matches!(rest, ["--get", key] if key.strip_prefix("branch.").is_some_and(|k| {
                (k.ends_with(".remote") || k.ends_with(".merge")) && plain(k)
            }))
        }
        // Prints names, folders and commit ids: it opens no file, and no switch of it runs a
        // program or writes one. `--git-path` and its like only say where something would be.
        "rev-parse" => {
            rest.len() <= MAX_REV_WORDS
                && rest.iter().all(|w| {
                    revision(w)
                        || (w.starts_with("--") || *w == "-q") && plain(w)
                        || w.strip_prefix('^').is_some_and(revision)
                        || w.split_once("^{").is_some_and(|(rev, kind)| {
                            revision(rev)
                                && matches!(kind, "commit}" | "tree}" | "tag}" | "object}" | "}")
                        })
                })
        }
        "rev-list" => match rest {
            ["--count", revs @ ..] | ["--left-right", "--count", revs @ ..] => {
                (1..=3).contains(&revs.len()) && revs.iter().all(|w| revision(w))
            }
            _ => false,
        },
        "ls-files" => rest.iter().all(|w| {
            matches!(
                *w,
                "-m" | "-o" | "-s" | "--others" | "--modified" | "--exclude-standard"
            ) || inside_path(w)
        }),
        "blame" => match rest {
            [path] | ["-w", path] => inside_path(path),
            _ => false,
        },
        "grep" => {
            let flags = rest.iter().take_while(|w| w.starts_with('-')).count();
            rest[..flags]
                .iter()
                .all(|w| w.len() > 1 && w[1..].chars().all(|c| "nilcwFEvI".contains(c)))
                && rest.get(flags).is_some_and(|p| {
                    !p.is_empty() && p.chars().count() <= 200 && !p.chars().any(char::is_control)
                })
                && grepped(&rest[flags + 1..])
        }
        _ => false,
    };
    ok.then_some(Kind::Reads)
}

/// Where `git grep` looks, after its pattern: revisions, then `--` and paths (`origin/main -- src`).
/// Without `--` each word may be either, and git says so itself when it is neither.
fn grepped(rest: &[&str]) -> bool {
    match rest.iter().position(|w| *w == "--") {
        Some(at) => {
            let paths = &rest[at + 1..];
            at <= MAX_PATHS && rest[..at].iter().all(|w| revision(w)) && within(paths)
        }
        None => rest.len() <= MAX_PATHS && rest.iter().all(|w| inside_path(w) || revision(w)),
    }
}

/// Paths and patterns inside the folder, none of them naming a file that holds secrets.
fn within(paths: &[&str]) -> bool {
    let pattern =
        |w: &str| glob(w) && !w.starts_with(['/', '-']) && !w.split('/').any(sensitive_name);
    paths.len() <= MAX_PATHS && paths.iter().all(|w| inside_path(w) || pattern(w))
}

/// `git branch` in its listing forms. A bare name would create a branch, so a word that is not a
/// switch is only a revision after `--contains` or `--merged`, or a pattern after `--list`.
fn branches(rest: &[&str]) -> bool {
    let mut listing = false;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "-a" | "-r" | "-v" | "-vv" | "-av" | "-avv" | "--all" | "--remotes" | "--verbose"
            | "--show-current" => {}
            "--list" => listing = true,
            "--contains" | "--no-contains" | "--merged" | "--no-merged" => {
                if rest.get(i + 1).is_some_and(|w| !w.starts_with('-')) {
                    i += 1;
                    if !revision(rest[i]) {
                        return false;
                    }
                }
            }
            w => {
                let sorted = w.strip_prefix("--sort=").is_some_and(plain);
                let shaped = w.strip_prefix("--format=").is_some_and(log_format);
                let pattern = listing && !w.starts_with('-') && glob(w);
                if !(sorted || shaped || pattern) {
                    return false;
                }
            }
        }
        i += 1;
    }
    true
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
            | "-uno"
            | "-unormal"
            | "-uall"
            | "--untracked-files=no"
            | "--untracked-files=normal"
            | "--untracked-files=all"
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
            | "--all"
            | "--branches"
            | "--remotes"
            | "--tags"
            | "--reverse"
            | "--abbrev-commit"
            | "--follow"
            | "--merges"
            | "--color=never"
            | "--summary"
            | "--numstat"
            // How a search reads, and in what order commits come.
            | "-i"
            | "--regexp-ignore-case"
            | "-E"
            | "--extended-regexp"
            | "-F"
            | "--fixed-strings"
            | "--all-match"
            | "--invert-grep"
            | "-s"
            | "--no-patch"
            | "--no-decorate"
            | "--no-renames"
            | "--topo-order"
            | "--date-order"
            | "--cherry-pick"
            | "--left-right"
    ) {
        return true;
    }
    // `-Sword` and `-Gword`: commits that touched the text.
    if let Some(text) = w.strip_prefix("-S").or_else(|| w.strip_prefix("-G")) {
        return search_text(text);
    }
    if let Some((flag, value)) = w.split_once('=') {
        match flag {
            "--pretty" | "--format" => return log_format(value),
            "--since" | "--until" | "--after" | "--before" => return log_date(value),
            "--author" | "--committer" | "--grep" => return search_text(value),
            "--date" => {
                return matches!(
                    value,
                    "short" | "relative" | "iso" | "local" | "human" | "default" | "iso-strict"
                );
            }
            _ => {}
        }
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
            | "--color=never"
            | "-p"
            | "--patch"
            | "--no-ext-diff"
            | "--no-textconv"
            | "-w"
            | "-b"
            | "--ignore-all-space"
            | "--ignore-space-change"
            | "--numstat"
            | "--summary"
            | "--no-renames"
            | "--minimal"
    ) || w.strip_prefix("--diff-filter=").is_some_and(|f| {
        !f.is_empty() && f.len() <= 8 && f.chars().all(|c| "ACDMRTUXBacdmrtuxb".contains(c))
    }) || w
        .strip_prefix("--unified=")
        .or_else(|| w.strip_prefix("-U"))
        .is_some_and(|n| n.parse::<u32>().is_ok_and(|n| n <= 20))
}

const GH_NOUNS: &[&str] = &["pr", "issue", "run", "repo", "release", "workflow"];
/// Flags that take no value, and flags that take one plain value.
/// No `--template`: it can print the environment, tokens included. A jq expression has its own check
/// ([`jq_picks`]).
const GH_SWITCHES: &[&str] = &[
    "--comments",
    "-c",
    "--log",
    "--log-failed",
    "--exit-status",
    "--verbose",
    "--draft",
    "--required",
];
const GH_VALUED: &[&str] = &[
    "--job",
    "--attempt",
    "--commit",
    "--event",
    "--base",
    "--head",
    "--assignee",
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
/// request), or a plain `gh api` read. No `--web` and no template.
fn gh(rest: &[&str]) -> Option<Kind> {
    if rest == ["auth", "status"] {
        return Some(Kind::Reads);
    }
    if let Some((&"api", rest)) = rest.split_first() {
        return gh_api(rest).then_some(Kind::Reads);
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
        } else if matches!(w, "--jq" | "-q") {
            i += 1;
            if !rest.get(i).is_some_and(|v| jq_picks(v)) {
                return None;
            }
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

/// `gh api <path>` that only fetches: one path on GitHub itself, no field and no body (either makes
/// it a write) and no other method.
fn gh_api(rest: &[&str]) -> bool {
    let (mut path, mut i) = (None, 0);
    while i < rest.len() {
        let ok = match rest[i] {
            "--paginate" | "--slurp" | "-i" | "--include" | "--method=GET" | "-XGET" => true,
            "-X" | "--method" => {
                i += 1;
                rest.get(i) == Some(&"GET")
            }
            "--jq" | "-q" => {
                i += 1;
                rest.get(i).is_some_and(|v| jq_picks(v))
            }
            w if path.is_none() && api_path(w) => {
                path = Some(w);
                true
            }
            _ => false,
        };
        if !ok {
            return false;
        }
        i += 1;
    }
    path.is_some()
}

/// A jq expression that can only pick from the answer. jq reaches the environment, where a token can
/// be, by the words `env` and `$ENV` alone, and nothing in jq builds a name from text.
fn jq_picks(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 1000
        && !v.starts_with('-')
        && !v.chars().any(char::is_control)
        && !v
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|word| word.eq_ignore_ascii_case("env"))
}

/// `repos/acme/app/pulls?state=open`: a path with an optional query, never an address.
fn api_path(w: &str) -> bool {
    let w = w.strip_prefix('/').unwrap_or(w);
    w.starts_with(|c: char| c.is_ascii_alphanumeric())
        && w != "graphql"
        && w.len() <= 300
        && !w.contains("//")
        && !w.contains("..")
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/?&=%+:,@{}".contains(c))
}

/// Whether the command reads files from the folder (so the tool checks the real paths first).
pub fn reads_files(args: &Value) -> bool {
    matches!(words(args).as_deref(), Some([p, ..]) if reads_program(p))
}

fn reads_program(program: &str) -> bool {
    [
        "ls", "cat", "head", "tail", "wc", "stat", "file", "du", "tree", "grep", "rg", "find",
        "diff", "sed",
    ]
    .contains(&program)
}

/// The words of a file-reading probe that name files or folders, for the check of where they
/// really lead: every word that is not a switch, except a search's pattern and the values of its
/// switches (a pattern such as `token` is not a path, and must not be judged as one).
pub fn file_words<S: AsRef<str>>(argv: &[S]) -> Vec<&str> {
    let program = argv.first().map(AsRef::as_ref);
    let rest = argv.iter().skip(1).map(AsRef::as_ref);
    if program == Some("find") {
        // The folders to look in come first; after the first test come patterns, not paths.
        return rest
            .take_while(|w| !w.starts_with('-') && *w != "!")
            .collect();
    }
    // For `sed` the first word that is not a switch is its script, as a search's is its pattern.
    let search = matches!(program, Some("grep" | "rg" | "sed"));
    let files_mode = argv.iter().any(|w| w.as_ref() == "--files");
    let (mut out, mut pattern_seen, mut skip) = (Vec::new(), files_mode, false);
    for w in rest {
        // A count after a switch is not a file.
        let takes_value = (search && matches!(w, "-A" | "-B" | "-C" | "-m" | "-t"))
            || (matches!(program, Some("head" | "tail")) && w == "-n")
            || (program == Some("tree") && w == "-L");
        if skip {
            skip = false;
        } else if takes_value {
            skip = true;
        } else if w.starts_with('-') {
            // a switch
        } else if search && !pattern_seen {
            pattern_seen = true;
        } else {
            out.push(w);
        }
    }
    out
}

/// The command a probe actually runs: the same words, with `git` told not to run anything the
/// repository's own config names (a file watcher, hooks, external diff or text converters).
pub fn safe_argv(argv: &[String]) -> Vec<String> {
    match argv.first().map(String::as_str) {
        Some("rg") => return search_argv(argv, true),
        Some("grep") => return search_argv(argv, false),
        _ => {}
    }
    if argv.first().map(String::as_str) != Some("git") || argv.len() < 2 {
        return argv.to_vec();
    }
    if argv[1] == "--no-pager" {
        let rest: Vec<String> = std::iter::once(argv[0].clone())
            .chain(argv[2..].iter().cloned())
            .collect();
        return safe_argv(&rest);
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

/// A search with the skips of [`SEARCH_SKIPS`] put in front, so a recursive search never reads a
/// file that holds logins or keys, and `rg` ignores its own config file (which could name a
/// program to run on every file).
fn search_argv(argv: &[String], ripgrep: bool) -> Vec<String> {
    let mut out = vec![argv[0].clone()];
    if ripgrep {
        out.push("--no-config".into());
        out.extend(SEARCH_SKIPS.iter().map(|g| format!("--glob=!{g}")));
        out.extend(SEARCH_SKIP_DIRS.iter().map(|g| format!("--glob=!{g}")));
    } else {
        out.extend(SEARCH_SKIPS.iter().map(|g| format!("--exclude={g}")));
        out.extend(
            SEARCH_SKIP_DIRS
                .iter()
                .map(|g| format!("--exclude-dir={g}")),
        );
    }
    out.extend(argv[1..].iter().cloned());
    out
}

#[cfg(test)]
mod tests;
