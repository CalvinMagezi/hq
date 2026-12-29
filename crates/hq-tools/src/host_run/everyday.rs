//! What a `host_run` command that is neither a look nor a fixed workspace shape does with no card.
//!
//! The owner's rule: ask only when something cannot be undone or reaches somebody else. So a
//! command is judged by what it can do, not by whether HQ has seen its spelling before:
//!
//! - **Ordinary project work** in a work folder ([`Everyday::Work`]): the shapes walk-away mode
//!   already knows (`walk_away.rs`), such as a project script, an install from the lockfile or a
//!   shell line of plain steps. A delete, move, copy, reset or clean is one only with a restore
//!   point taken first (`restore.rs`), so it can be put back.
//! - **A private save** in the owner's own Drive ([`Everyday::PrivateSave`]), checked with Google
//!   right before a write into a file that exists.
//! - **A feature branch or a pull request** in a private repository only the owner can open
//!   (`own_repo.rs`), after the outbound check read what it sends.
//! - **Anything else** runs **sealed** ([`Everyday::Sealed`]): on its computer, able to read what
//!   the owner sees in their folders, and unable to write elsewhere, to reach the network, or to see a login
//!   or HQ's own files (`hq-host`, `sandbox/command.rs`). A command nobody has listed cannot do harm
//!   there, whatever it is called. A computer that cannot make that wall runs nothing but lines
//!   made of looks alone (`plain_look.rs`), which run there as a single look does.
//!
//!   In a project ([`changes`]) the wall has one opening: the project folder itself, once a restore
//!   point holds what is in it. There a one-line script, an archive or a `sed -i` may change files,
//!   since each can be put back. What no point holds (git's own files, what git ignores, a
//!   repository inside it) stays closed.
//!
//! A command that is no use sealed (it pushes, installs, deletes, signs in, opens a connection)
//! goes straight to the owner, so no turn is spent on a run that must fail. So does one HQ marks
//! with [`FULL_ARG`] after a sealed run was not enough.
//!
//! None of this decides on what the chat read before. A sealed command has no way out, and what it
//! prints is outside text like any other look's, so what could carry it off still asks.

use serde_json::{Value, json};

mod split;

use super::probe::{at_home, look_folder, sensitive_name, system_folder};
use super::{folders, jobs, plain_look, private_save, walk_away, words};

/// The call says a sealed run is not enough: it must write, reach the network or use a login.
pub const FULL_ARG: &str = "full_access";
/// Set by the governance layer on a call it let through to run sealed; never by a caller.
pub const SEALED_ARG: &str = "_hq_native_sealed";
/// The same for a private save: the file is checked first.
pub const PRIVATE_ARG: &str = "_hq_native_private_save";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Everyday {
    /// Ordinary work in one of the owner's work folders, with a way back when it removes something.
    Work,
    /// Saves something in the owner's own Drive where nobody else sees it (`private_save.rs`).
    PrivateSave,
    /// Runs where it can only look.
    Sealed,
}

/// How `args` runs with no card, or `None` when it is for the owner to say.
pub fn everyday(args: &Value, work_folder: bool) -> Option<Everyday> {
    if full_access(args) {
        return None;
    }
    if work_folder
        && matches!(
            walk_away::kind(args),
            Some(walk_away::Kind::Command | walk_away::Kind::Reversible { .. })
        )
    {
        return Some(Everyday::Work);
    }
    if !jobs::background(args) && private_save::of(args).is_some() {
        return Some(Everyday::PrivateSave);
    }
    // Nothing but looks runs whatever the folder and on every computer (`plain_look.rs`).
    (plain_look::of(args).is_some() || changes(args, work_folder).is_some())
        .then_some(Everyday::Sealed)
}

/// What a command that runs sealed may do to the folder it runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changes {
    /// Nothing: it is no project, so nothing there could be put back.
    Never,
    /// Whatever it does there can be put back. Without a restore point it still has its use as a
    /// look, so it runs with none and can change nothing.
    MayWrite,
    /// It is there to write a file, so without a restore point it does not run.
    Writes,
}

/// How `args` runs sealed, or `None` when a sealed run is no use or it names a secret.
pub fn changes(args: &Value, work_folder: bool) -> Option<Changes> {
    let argv = words(args)?;
    let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or_default();
    if jobs::background(args)
        || !(look_folder(cwd) || at_home(cwd) || system_folder(cwd))
        || argv.iter().any(|w| names_a_secret(w))
    {
        return None;
    }
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let (steps, redirects) = match shell_line(&refs) {
        Some(line) => (commands(line), writes_a_file(line)),
        None => (vec![refs.clone()], false),
    };
    let needs: Vec<Need> = steps.iter().map(|s| need(s)).collect();
    if needs.contains(&Need::Out) {
        return None;
    }
    if !redirects && !needs.contains(&Need::Files) {
        return Some(if work_folder {
            Changes::MayWrite
        } else {
            Changes::Never
        });
    }
    // Outside the folder the wall would stop it halfway, so that is asked about first.
    let stays = steps
        .iter()
        .zip(&needs)
        .filter(|(_, need)| redirects || **need == Need::Files)
        // The program itself may be named by its full path (`/bin/rm`).
        .all(|(step, _)| step.iter().skip(1).all(|w| !leaves(w, cwd)));
    (work_folder && stays).then_some(Changes::Writes)
}

/// Whether a word names a place outside `cwd`: a full path elsewhere, the home folder, `..`.
fn leaves(word: &str, cwd: &str) -> bool {
    let word = word.trim_matches(['"', '\'', '>', '<']);
    let word = match word.split_once(['=', '>']) {
        Some((_, value)) if value.starts_with(['/', '~', '$', '.']) => value,
        _ => word,
    };
    let below = word
        .strip_prefix(cwd.trim_end_matches('/'))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    word.split('/').any(|part| part == "..")
        || (word.starts_with('/') && !below && !word.starts_with("/dev/null"))
        || word.starts_with(['~'])
        || word.starts_with("$HOME")
        || word.starts_with("${HOME")
}

/// Whether the call asks to run outside the wall. Not for one that only reads the folder it runs in
/// ([`only_looks`]) or is nothing but looks (`plain_look.rs`): it needs nothing the wall takes away,
/// so there is nothing to ask the owner. A list of what runs on the computer is what a wall can hide.
pub fn full_access(args: &Value) -> bool {
    args.get(FULL_ARG).and_then(Value::as_bool) == Some(true)
        && !only_looks(args)
        && (plain_look::of(args).is_none() || plain_look::lists_processes(args))
}

/// Programs that only print what they read, as long as no word sends the output to a file or starts
/// another program.
const LOOKERS: &[&str] = &[
    "arch",
    "awk",
    "basename",
    "cat",
    "cd",
    "cmp",
    "column",
    "comm",
    "cut",
    "date",
    "df",
    "diff",
    "dirname",
    "du",
    "echo",
    "egrep",
    "false",
    "fgrep",
    "file",
    "find",
    "fold",
    "grep",
    "groups",
    "head",
    "hostname",
    "id",
    "jq",
    "ls",
    "lscpu",
    "md5",
    "md5sum",
    "nl",
    "nproc",
    "od",
    "paste",
    "printf",
    "pwd",
    "readlink",
    "realpath",
    "rg",
    "sed",
    "sha256sum",
    "shasum",
    "sort",
    "stat",
    "strings",
    "tail",
    "test",
    "tr",
    "tree",
    "true",
    "uname",
    "uniq",
    "uptime",
    "wc",
    "which",
    "whoami",
    "xxd",
    "yq",
];

/// Whether every command in the call is one that only reads, in the folder it runs in. It decides
/// one thing: that the owner is not asked. What the command may then do is up to the wall, so a
/// guess that is wrong costs a failed run and nothing else.
pub fn only_looks(args: &Value) -> bool {
    let Some(argv) = words(args) else {
        return false;
    };
    let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or_default();
    // A system folder is no project whose every file is there to be read.
    if jobs::background(args) || system_folder(cwd) || argv.iter().any(|w| names_a_secret(w)) {
        return false;
    }
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let steps = match shell_line(&refs) {
        Some(line) if writes_a_file(line) => return false,
        Some(line) => commands(line),
        None => vec![refs.clone()],
    };
    !steps.is_empty()
        && steps.iter().all(|step| {
            let looks = match name_of(step[0]) {
                // Judged by its own words: a subcommand that only reads.
                "git" => true,
                name => LOOKERS.contains(&name),
            };
            looks && need(step) == Need::Nothing && step.iter().skip(1).all(|w| !leaves(w, cwd))
        })
}

/// Called by governance on a call that runs sealed.
pub fn mark_sealed(args: &mut Value) {
    mark(args, SEALED_ARG);
}

/// Whether governance let exactly this call through to run sealed.
pub fn sealed(args: &Value) -> bool {
    marked(args, SEALED_ARG)
}

/// Called by governance on a private save it let through with no card.
pub fn mark_private_save(args: &mut Value) {
    mark(args, PRIVATE_ARG);
}

pub fn private_save(args: &Value) -> bool {
    marked(args, PRIVATE_ARG)
}

pub(super) fn mark(args: &mut Value, name: &str) {
    let digest = hq_core::approval_key::args_digest(args);
    if let Some(map) = args.as_object_mut() {
        map.insert(name.into(), Value::String(digest));
    }
}

pub(super) fn marked(args: &Value, name: &str) -> bool {
    args.get(name)
        .and_then(Value::as_str)
        .is_some_and(|m| m == hq_core::approval_key::args_digest(args))
}

/// The same for a line that would ask only because it makes or removes a folder among its looks
/// (`folders.rs`).
fn folders_apart(args: &Value) -> Option<String> {
    let cwd = args.get("cwd").and_then(Value::as_str)?;
    let argv = words(args)?;
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let line = shell_line(&argv)?;
    if writes_a_file(line) || everyday(args, super::runs_unasked_here(cwd)).is_some() {
        return None;
    }
    let mut apart = Vec::new();
    let mut moves = false;
    for part in folders::cut(line)? {
        if let Some(step) = folders::step(part, cwd) {
            apart.push(step);
            continue;
        }
        for command in commands(part) {
            if need(&command) != Need::Nothing {
                return None;
            }
            moves |= command.first() == Some(&"cd");
        }
    }
    // After a `cd`, a folder named from where the line began may be another one.
    let relative = |step: &Vec<String>| {
        step.iter()
            .skip(1)
            .any(|w| !w.starts_with('/') && w != "-p")
    };
    if apart.is_empty() || (moves && apart.iter().any(relative)) {
        return None;
    }
    let calls: Vec<String> = apart.iter().map(|step| json!(step).to_string()).collect();
    Some(format!(
        "Not run, and nobody was asked. Call host_run with argv {} on its own, then run the rest of the line without it: making a folder or removing an empty one needs no card as a call of its own.",
        calls.join(" and then ")
    ))
}

/// How to run a shell line that only reads, but asks because a step in it reads GitHub or a cloud
/// service: that step has its login, and needs no card, as a call of its own. Said to the model
/// instead of a card, so the owner is not asked about a pipe.
pub fn as_its_own_call(args: &Value) -> Option<String> {
    if let Some(how) = split::script_of_reads(args) {
        return Some(how);
    }
    if full_access(args) {
        return None;
    }
    if let Some(how) = folders_apart(args) {
        return Some(how);
    }
    let argv = words(args)?;
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let line = shell_line(&argv)?;
    if writes_a_file(line) {
        return None;
    }
    let cwd = args.get("cwd")?;
    // A redirect that is left writes nothing (`2>/dev/null`), and is no word of the command.
    let steps = commands(line).into_iter().map(|step| {
        let words = step.into_iter().filter(|w| !w.contains('>'));
        words.collect::<Vec<_>>()
    });
    let (looks, others): (Vec<_>, Vec<_>) = steps.partition(|step| {
        matches!(
            step.first(),
            Some(&("gh" | "gws" | "az" | "kubectl" | "vercel"))
        ) && super::probe::classify(&json!({ "cwd": cwd, "argv": step })).is_some()
    });
    let first = looks.first()?;
    if others
        .iter()
        .any(|s| needs_out(s) && s.first() != Some(&"cd"))
    {
        return None;
    }
    Some(format!(
        "Not run, and nobody was asked. Call host_run with argv {} on its own: a read like that needs no card, while a shell line with one in it does. Work on its output yourself, or use its own flags (--jq, --json, --limit).",
        json!(first)
    ))
}

/// The line a shell is given, however it is spelled.
pub(super) fn shell_line<'a>(argv: &[&'a str]) -> Option<&'a str> {
    let shell = matches!(name_of(argv.first()?), "sh" | "bash" | "zsh" | "dash");
    (shell && argv.len() > 1).then(|| *argv.last().unwrap_or(&""))
}

/// The words of each command in a shell line, split where one can start. A guess, and only ever
/// used to spare a run that would fail: what the line may do is up to the wall.
pub(super) fn commands(line: &str) -> Vec<Vec<&str>> {
    line.split([';', '|', '&', '\n', '(', ')', '{', '}', '`'])
        .map(|part| {
            part.split_whitespace()
                .skip_while(|w| {
                    matches!(
                        *w,
                        "then" | "do" | "else" | "if" | "while" | "!" | "time" | "env"
                    ) || w.split_once('=').is_some_and(|(k, _)| {
                        !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    })
                })
                .collect::<Vec<_>>()
        })
        .filter(|words| !words.is_empty())
        .collect()
}

/// A redirect into anything but `/dev/null` or another stream.
fn writes_a_file(line: &str) -> bool {
    line.match_indices('>').any(|(at, _)| {
        let rest = line[at + 1..].trim_start_matches(['>', ' ']);
        !(rest.starts_with("/dev/null") || rest.starts_with('&') || rest.starts_with('='))
            && !line[..at].ends_with('>')
            && !line[..at].ends_with('-')
    })
}

fn name_of(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// Programs that exist to change files: of use where the folder is theirs to change.
const FILES: &[&str] = &[
    "rm", "rmdir", "mv", "cp", "ln", "mkdir", "touch", "chmod", "tee", "truncate", "unzip", "tar",
    "gzip", "gunzip", "zip", "patch",
];

/// Programs that exist to change something else, reach somewhere or use a login.
const NEEDS_OUT: &[&str] = &[
    // The network, and other computers.
    "curl",
    "wget",
    "ssh",
    "scp",
    "sftp",
    "rsync",
    "nc",
    "ncat",
    "telnet",
    "ftp",
    "ping",
    "dig",
    "nslookup",
    "host",
    // Keeps its files outside the project (`~/.kibiina`) and reaches the owner's other devices.
    "kibiina",
    // Accounts.
    "gh",
    "gws",
    "az",
    "aws",
    "gcloud",
    "gsutil",
    "kubectl",
    "helm",
    "vercel",
    "supabase",
    "firebase",
    "fly",
    "flyctl",
    "heroku",
    "netlify",
    "wrangler",
    "convex",
    "terraform",
    "stripe",
    "docker",
    "podman",
    "security",
    // Installing and building.
    "brew",
    "port",
    "apt",
    "apt-get",
    "dnf",
    "pacman",
    "pip",
    "pip3",
    "pipx",
    "uv",
    "poetry",
    "npm",
    "pnpm",
    "yarn",
    "bun",
    "npx",
    "bunx",
    "cargo",
    "rustup",
    "go",
    "gem",
    "bundle",
    "composer",
    "mvn",
    "gradle",
    "gradlew",
    "make",
    "cmake",
    "ninja",
    "xcodebuild",
    "swift",
    // Files, in ways a folder of its own does not hold.
    "chown",
    "dd",
    "install",
    "trash",
    // The computer itself, and other programs on it.
    "sudo",
    "su",
    "doas",
    "kill",
    "killall",
    "pkill",
    "open",
    "osascript",
    "launchctl",
    "systemctl",
    "service",
    "crontab",
    "defaults",
    "shutdown",
    "reboot",
    "pmset",
    "networksetup",
    "say",
    "screencapture",
    "hq",
    "claude",
    "codex",
    // Phones, boards and what is plugged in.
    "adb",
    "fastboot",
    "heimdall",
    "esptool",
    "esptool.py",
    "espefuse",
    "espefuse.py",
    "idf.py",
    "pio",
    "platformio",
    "arduino-cli",
    "mpremote",
    "ampy",
    "rshell",
    "probe-rs",
    "openocd",
    "pyocd",
    "avrdude",
    "dfu-util",
    "picotool",
    "st-flash",
    "west",
    // System tools that ask a service to do it.
    "diskutil",
    "hdiutil",
    "tmutil",
    "shortcuts",
    "automator",
];

/// Git subcommands that only read, whatever flags follow.
const GIT_READS: &[&str] = &[
    "log",
    "show",
    "diff",
    "status",
    "grep",
    "blame",
    "annotate",
    "ls-files",
    "ls-tree",
    "cat-file",
    "rev-list",
    "rev-parse",
    "describe",
    "shortlog",
    "for-each-ref",
    "show-ref",
    "merge-base",
    "name-rev",
    "reflog",
    "whatchanged",
    "range-diff",
    "cherry",
    "count-objects",
    "diff-tree",
    "diff-index",
    "diff-files",
    "check-ignore",
    "check-attr",
    "var",
    "version",
];

/// What one command needs to be of any use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Need {
    Nothing,
    /// To write in the folder it runs in.
    Files,
    /// The network, a login, another program or a place outside.
    Out,
}

/// Whether this one command is no use where it can only look.
fn needs_out(argv: &[&str]) -> bool {
    need(argv) != Need::Nothing
}

fn need(argv: &[&str]) -> Need {
    let Some((program, rest)) = argv.split_first() else {
        return Need::Nothing;
    };
    let when = |yes: bool, need: Need| if yes { need } else { Need::Nothing };
    match name_of(program) {
        "git" => {
            let mut rest = rest.iter();
            let sub = loop {
                match rest.next() {
                    Some(&"-C" | &"-c" | &"--git-dir" | &"--work-tree") => {
                        rest.next();
                    }
                    Some(w) if w.starts_with('-') => {}
                    other => break other,
                }
            };
            when(!sub.is_some_and(|s| GIT_READS.contains(s)), Need::Out)
        }
        "sed" | "perl" | "ruby" => when(
            rest.iter()
                .any(|w| w.starts_with("-i") || *w == "--in-place"),
            Need::Files,
        ),
        "find" => when(
            rest.iter()
                .any(|w| matches!(*w, "-delete" | "-fprint" | "-fprintf" | "-fls")),
            Need::Files,
        ),
        // A program that starts another: whichever word that one begins at.
        "xargs" | "nohup" | "nice" | "timeout" | "env" | "time" | "command" | "caffeinate"
        | "stdbuf" => (0..rest.len())
            .map(|at| need(&rest[at..]))
            .max()
            .unwrap_or(Need::Nothing),
        name if FILES.contains(&name) => Need::Files,
        name => when(NEEDS_OUT.contains(&name), Need::Out),
    }
}

/// Whether a word names a file that holds secrets (`.env`, `server.pem`, `id_rsa`), also inside a
/// script. A plain word such as `token` is what somebody looks for, not a file.
pub(crate) fn names_a_secret(word: &str) -> bool {
    word.split(|c: char| !(c.is_ascii_alphanumeric() || "._-*".contains(c)))
        .filter(|c| !matches!(*c, ".git" | ".config"))
        .any(|c| {
            sensitive_name(c)
                && (c.starts_with('.')
                    || c.to_ascii_lowercase().starts_with("id_")
                    || is_file_name(c))
        })
}

/// `credentials.json`, not `os.environ` or `token.count`: a name with a data file's ending.
fn is_file_name(c: &str) -> bool {
    const ENDINGS: &[&str] = &[
        "json", "yaml", "yml", "toml", "txt", "ini", "conf", "cfg", "csv", "db", "sqlite", "pem",
        "key", "p12", "pfx", "keystore", "jks", "kdbx", "env", "xml", "plist",
    ];
    c.rsplit_once('.')
        .is_some_and(|(_, ending)| ENDINGS.contains(&ending.to_ascii_lowercase().as_str()))
}

#[cfg(test)]
mod tests;
