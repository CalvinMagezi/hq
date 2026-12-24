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
//!   the owner sees in their folders, and unable to write, to reach the network, or to see a login
//!   or HQ's own files (`hq-host`, `sandbox/command.rs`). A command nobody has listed cannot do harm
//!   there, whatever it is called. A computer that cannot make that wall runs nothing.
//!
//! A command that is no use sealed (it pushes, installs, deletes, signs in, opens a connection)
//! goes straight to the owner, so no turn is spent on a run that must fail. So does one HQ marks
//! with [`FULL_ARG`] after a sealed run was not enough.
//!
//! None of this decides on what the chat read before. A sealed command has no way out, and what it
//! prints is outside text like any other look's, so what could carry it off still asks.

use serde_json::Value;

use super::probe::{plain_cwd, sensitive_name};
use super::{jobs, private_save, walk_away, words};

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
    sealable(args).then_some(Everyday::Sealed)
}

pub fn full_access(args: &Value) -> bool {
    args.get(FULL_ARG).and_then(Value::as_bool) == Some(true)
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

/// Whether a sealed run of `args` can be of any use and names nothing that holds a secret.
fn sealable(args: &Value) -> bool {
    let Some(argv) = words(args) else {
        return false;
    };
    let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or_default();
    if jobs::background(args) || !(plain_cwd(cwd) || super::probe::at_home(cwd)) {
        return false;
    }
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let steps = match shell_line(&refs) {
        Some(line) => {
            if writes_a_file(line) {
                return false;
            }
            commands(line)
        }
        None => vec![refs.clone()],
    };
    !steps.iter().any(|s| needs_out(s)) && !argv.iter().any(|w| names_a_secret(w))
}

/// How to run a shell line that only reads, but asks because a step in it reads GitHub or a cloud
/// service: that step has its login, and needs no card, as a call of its own. Said to the model
/// instead of a card, so the owner is not asked about a pipe.
pub fn as_its_own_call(args: &Value) -> Option<String> {
    if full_access(args) {
        return None;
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
        ) && super::probe::classify(&serde_json::json!({ "cwd": cwd, "argv": step })).is_some()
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
        serde_json::json!(first)
    ))
}

/// The line a shell is given, however it is spelled.
fn shell_line<'a>(argv: &[&'a str]) -> Option<&'a str> {
    let shell = matches!(name_of(argv.first()?), "sh" | "bash" | "zsh" | "dash");
    (shell && argv.len() > 1).then(|| *argv.last().unwrap_or(&""))
}

/// The words of each command in a shell line, split where one can start. A guess, and only ever
/// used to spare a run that would fail: what the line may do is up to the wall.
fn commands(line: &str) -> Vec<Vec<&str>> {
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

/// Programs that exist to change something, reach somewhere or use a login.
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
    // Files.
    "rm",
    "rmdir",
    "mv",
    "cp",
    "ln",
    "mkdir",
    "touch",
    "chmod",
    "chown",
    "tee",
    "dd",
    "truncate",
    "install",
    "trash",
    "unzip",
    "tar",
    "zip",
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

/// Whether this one command is no use where it can only look.
fn needs_out(argv: &[&str]) -> bool {
    let Some((program, rest)) = argv.split_first() else {
        return false;
    };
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
            !sub.is_some_and(|s| GIT_READS.contains(s))
        }
        "sed" | "perl" | "ruby" => rest
            .iter()
            .any(|w| w.starts_with("-i") || *w == "--in-place"),
        "find" => rest
            .iter()
            .any(|w| matches!(*w, "-delete" | "-fprint" | "-fprintf" | "-fls")),
        // A program that starts another: whichever word that one begins at.
        "xargs" | "nohup" | "nice" | "timeout" | "env" | "time" | "command" | "caffeinate"
        | "stdbuf" => (0..rest.len()).any(|at| needs_out(&rest[at..])),
        name => NEEDS_OUT.contains(&name),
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
