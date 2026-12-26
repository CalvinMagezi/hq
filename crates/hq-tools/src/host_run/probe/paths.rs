//! Where a look may point when it names a folder or a file in full.
//!
//! A look inside the folder it runs in needs no card, so the same look naming that folder in full
//! (`ls /home/alice/project`, `git -C /home/alice/project status`) needs none either. A path in
//! full is judged by its words here and checked again against the computer's real paths before
//! anything is read (`confined`), which also knows where the home folder really is.

use serde_json::{Value, json};

use super::{SYSTEM_TOP, inside_path, plain, plain_cwd, sensitive_name};

/// A folder a look may run in: a project-shaped folder, or one under `/root`, the home folder of a
/// computer that runs as root.
pub fn look_folder(dir: &str) -> bool {
    plain_cwd(dir) || (dir.split('/').nth(1) == Some("root") && below_home(dir).is_some())
}

/// How many of `parts` name the home folder they are in or below: `/Users/<name>`, `/home/<name>`,
/// `/root`, or the one Termux gives a person on a phone, which a Linux running inside Termux sees by
/// this path too.
pub(super) fn home_depth(parts: &[&str]) -> Option<usize> {
    match parts {
        ["root", ..] => Some(1),
        ["home" | "Users", _, ..] => Some(2),
        ["data", "data", "com.termux", "files", "home", ..] => Some(5),
        _ => None,
    }
}

/// Whether `path`, with links followed, is in Termux's home folder where a look may read.
pub fn readable_in_termux_home(path: &str) -> bool {
    path.starts_with("/data/") && below_home(path).is_some()
}

/// Where a computer keeps the programs it came with or was given: text their makers wrote, the same
/// on every computer. Not the settings among them (`etc`, `var`), where a login can be.
fn program_tree(parts: &[&str]) -> bool {
    let rest = match parts {
        [
            "usr" | "bin" | "sbin" | "lib" | "lib32" | "lib64" | "Applications",
            rest @ ..,
        ]
        | ["opt", "homebrew", rest @ ..]
        | ["data", "data", "com.termux", "files", "usr", rest @ ..] => rest,
        _ => return false,
    };
    !rest.iter().any(|c| matches!(*c, "etc" | "var"))
}

fn system_parts(path: &str) -> Option<Vec<&str>> {
    let mut parts: Vec<&str> = path
        .strip_prefix('/')?
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect();
    // A Mac keeps `/etc`, `/tmp` and `/var` in `/private`.
    if parts.len() > 1 && parts[0] == "private" {
        parts.remove(0);
    }
    let fine = parts.iter().all(|c| *c != ".." && !sensitive_name(c));
    fine.then_some(parts)
}

/// A place outside every home folder that a look may read: programs, scratch files, what the
/// computer says about itself, and the names in its top folders. Never its settings.
pub fn system_path(path: &str) -> bool {
    system_parts(path).is_some_and(|parts| {
        let process = |p: &str| p == "self" || p.bytes().all(|b| b.is_ascii_digit());
        program_tree(&parts)
            || is_top(&parts)
            || match parts.as_slice() {
                ["tmp", ..] => true,
                ["etc", file] => matches!(
                    *file,
                    "os-release"
                        | "lsb-release"
                        | "debian_version"
                        | "hostname"
                        | "hosts"
                        | "issue"
                ),
                ["proc", what] => matches!(
                    *what,
                    "cpuinfo"
                        | "loadavg"
                        | "meminfo"
                        | "mounts"
                        | "stat"
                        | "swaps"
                        | "uptime"
                        | "version"
                ),
                // Never `environ`, where a login can be.
                ["proc", pid, what] => {
                    process(pid)
                        && matches!(*what, "cmdline" | "comm" | "mounts" | "stat" | "status")
                }
                // What is in `class` leads into `devices`.
                ["sys", "class" | "devices", ..] => true,
                _ => false,
            }
    })
}

/// A folder at the top of the disk, which holds other people's or other programs' folders: its names
/// may be listed, and nothing walks down from it.
pub fn system_top(path: &str) -> bool {
    system_parts(path).is_some_and(|parts| is_top(&parts))
}

fn is_top(parts: &[&str]) -> bool {
    matches!(
        parts,
        [] | ["data"
            | "dev"
            | "etc"
            | "home"
            | "media"
            | "mnt"
            | "opt"
            | "proc"
            | "run"
            | "srv"
            | "sys"
            | "Users"
            | "var"
            | "Volumes"]
    )
}

/// One of the computer's own folders, or the top of its disk, as the folder a command runs in: a
/// place to look from that holds no project. Not `/root`, which is somebody's home folder.
pub fn system_folder(dir: &str) -> bool {
    let parts: Vec<&str> = dir.split('/').filter(|c| !c.is_empty()).collect();
    dir.starts_with('/')
        && parts.iter().all(|c| *c != ".." && !sensitive_name(c))
        && parts
            .first()
            .is_none_or(|top| *top == "tmp" || (*top != "root" && SYSTEM_TOP.contains(top)))
}

/// The parts of `path` below a home folder, when it is written in full and lies in one that a look
/// may read: nothing hidden at the top of the home folder (where logins and histories sit) but the
/// owner's notes, no
/// `Library` (mail, keychains, app data), no `..` and nothing secret-shaped.
pub fn below_home(path: &str) -> Option<Vec<&str>> {
    let rest = path.strip_prefix('/')?;
    let parts: Vec<&str> = rest.split('/').filter(|c| !c.is_empty()).collect();
    let skip = home_depth(&parts)?;
    let fine = parts.iter().all(|c| *c != ".." && !sensitive_name(c))
        && readable_below_home(&parts[skip..]);
    fine.then(|| parts[skip..].to_vec())
}

/// The same rule for the parts below the home folder once links are followed. The owner's own notes
/// are the one hidden folder a look may read: the vault's `Notebooks`, never what lies beside it
/// (HQ's database and settings).
pub fn readable_below_home(parts: &[&str]) -> bool {
    let parts = match parts {
        [".vault", "Notebooks", notes @ ..] => notes,
        _ => parts,
    };
    // A Mac's disk ignores case, so the home `Library` is matched however it is spelled.
    !parts
        .first()
        .is_some_and(|top| top.starts_with('.') || top.eq_ignore_ascii_case("library"))
        && parts.iter().all(|c| *c != "Library" && !sensitive_name(c))
}

/// A file or folder written in full that a look may name.
pub fn full_path(w: &str) -> bool {
    plain(w) && below_home(w).is_some()
}

/// What a file-reading look may name: a path inside its folder, or one written in full.
pub fn target(w: &str) -> bool {
    inside_path(w) || full_path(w) || (plain(w) && system_path(w))
}

/// Programs that print what is in the file named, so they never take a file that sits directly in
/// the home folder: only one in a folder below it.
pub fn prints_a_file(program: &str) -> bool {
    matches!(program, "cat" | "head" | "tail" | "wc" | "sed" | "diff")
}

/// `git -C <folder> …` as the same command run in that folder, so it is judged, confined and run
/// like any other git look. Anything else comes back as it was.
pub fn in_folder(args: &Value) -> Value {
    rewritten(args).unwrap_or_else(|| args.clone())
}

fn rewritten(args: &Value) -> Option<Value> {
    let argv = args.get("argv")?.as_array()?;
    let [program, flag, folder, rest @ ..] = argv.as_slice() else {
        return None;
    };
    if program.as_str() != Some("git") || flag.as_str() != Some("-C") || rest.is_empty() {
        return None;
    }
    let folder = folder.as_str()?;
    let folder = if folder.starts_with('/') && plain(folder) {
        folder.to_string()
    } else if inside_path(folder) {
        let cwd = args.get("cwd").and_then(Value::as_str)?;
        format!("{}/{folder}", cwd.trim_end_matches('/'))
    } else {
        return None;
    };
    let mut out = args.clone();
    out["cwd"] = json!(folder);
    out["argv"] = Value::Array(
        std::iter::once(program.clone())
            .chain(rest.iter().cloned())
            .collect(),
    );
    Some(out)
}
