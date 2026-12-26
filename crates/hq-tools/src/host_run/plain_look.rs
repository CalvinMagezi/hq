//! A command, or a shell line, that is nothing but looks: the owner is never asked about one, on
//! any computer.
//!
//! What HQ does not know runs sealed (`everyday.rs`), and some computers cannot seal a command off:
//! a Linux inside Termux on a phone, one with user namespaces switched off, an HQ from before the
//! seal. There every `ls; id; uname -m` would end on a card. So a line whose every step can be read
//! with certainty (`walk_away/shell.rs`) and only prints runs the way a single look does
//! (`probe.rs`): behind the wall a look has where there is one, and as it is where there is none.
//!
//! Nothing here is a guess, unlike [`super::everyday::only_looks`]. A step is on a list with the
//! words it may have, every file it names is one a look may read, and where each of those really
//! is gets checked on the computer before the line runs ([`Look::confined`]).

use serde_json::Value;

use super::probe::{self, Kind};
use super::walk_away::shell::{self, Joined};
use super::{jobs, words};
use crate::agent_host::Host;

/// The files and folders a line of looks reads, in full. `walks`: everything below it too.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Look {
    paths: Vec<(String, bool)>,
}

/// Stands for the home folder of the computer (`~`) until that computer says where it is. Nobody is
/// called this, so it is judged like any other home folder and names none.
const HOME: &str = "/home/@";

/// Most paths one line names: what the computer resolves in one question.
const MAX_PATHS: usize = 60;

/// How `args` reads as nothing but looks, or `None` when any of it is something else.
pub fn of(args: &Value) -> Option<Look> {
    let argv = words(args)?;
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let cwd = args.get("cwd")?.as_str()?;
    if jobs::background(args) || !folder(cwd) || argv.iter().any(|w| w.contains(HOME)) {
        return None;
    }
    let steps = match shell::line(&argv) {
        Some(line) => shell::steps_from(line, Some(HOME))?,
        None => vec![shell::Step {
            argv: argv.iter().map(|w| w.to_string()).collect(),
            joined: Joined::First,
            writes: Vec::new(),
        }],
    };
    let mut look = Look::default();
    // Every folder a step may run in: after `cd a; ls` it is `a`, or this one when there is no `a`.
    let mut places = vec![cwd.trim_end_matches('/').to_string()];
    for step in &steps {
        let argv = shell::without_settings(&step.argv)?;
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        if !step.writes.is_empty() {
            return None;
        }
        if step.joined == Joined::Pipe {
            if !shell::reshapes(&argv) {
                return None;
            }
            continue;
        }
        if let ["cd", dir] = argv.as_slice() {
            let entered: Vec<String> = places.iter().map(|p| joined(p, dir)).collect();
            // `cd -` goes back to a folder nobody named here.
            if dir.starts_with('-') || !entered.iter().all(|dir| folder(dir)) {
                return None;
            }
            look.paths
                .extend(entered.iter().map(|dir| (dir.clone(), false)));
            places.extend(entered);
            places.sort();
            places.dedup();
            continue;
        }
        let (named, walks) = reads(&argv)?;
        for place in &places {
            for name in &named {
                let path = joined(place, name);
                if !readable(&path, walks) {
                    return None;
                }
                look.paths.push((path, walks));
            }
        }
    }
    look.paths.sort();
    look.paths.dedup();
    (look.paths.len() <= MAX_PATHS).then_some(look)
}

/// Whether the call asks about the programs that run on the computer. A wall can hide those, so
/// this is the one look the owner may still be asked to let out of it.
pub fn lists_processes(args: &Value) -> bool {
    let argv = words(args).unwrap_or_default();
    argv.iter()
        .flat_map(|w| w.split(|c: char| c.is_whitespace() || ";|&".contains(c)))
        .any(|w| {
            let process = w.strip_prefix("/proc/");
            matches!(w, "ps" | "pgrep")
                || process.is_some_and(|p| p.starts_with(|c: char| c.is_ascii_digit()))
        })
}

/// A folder a look may run in: a project, the home folder, or one of the computer's own.
fn folder(dir: &str) -> bool {
    probe::look_folder(dir) || probe::at_home(dir) || probe::system_folder(dir)
}

fn joined(place: &str, name: &str) -> String {
    match name {
        "." if place.is_empty() => "/".to_string(),
        "." => place.to_string(),
        _ if name.starts_with('/') => name.to_string(),
        _ => format!("{place}/{name}"),
    }
}

/// Whether a look may read `path`, by its name. Nothing walks down from the home folder or from the
/// top of the disk, where mail, messages and other programs' data sit below.
fn readable(path: &str, walks: bool) -> bool {
    let known = probe::below_home(path).is_some() || probe::system_path(path);
    known && !(walks && holds_everything(path))
}

fn holds_everything(path: &str) -> bool {
    probe::at_home(path) || probe::system_top(path)
}

/// What one step reads, as it names it, and whether it walks down from there. `None` when the step
/// is not known to do nothing but print.
fn reads(argv: &[&str]) -> Option<(Vec<String>, bool)> {
    let nothing = Some((Vec::new(), false));
    if prints(argv) {
        return nothing;
    }
    if let Some(names) = asks_about(argv) {
        let names: Vec<String> = names.iter().map(|w| w.to_string()).collect();
        return names
            .iter()
            .all(|w| probe::target(w))
            .then_some((names, false));
    }
    match probe::by_its_words(argv)? {
        Kind::Static => nothing,
        // Its login and the network.
        Kind::Cloud => None,
        Kind::Reads => {
            let walks = probe::walks_down(argv);
            // A search of whole folders skips the files that hold logins only as a call of its own,
            // and so does git with what a repository tells it to run. `diff -r` prints what is
            // behind a link wherever it leads, which nothing below can check.
            if matches!(argv[0], "git" | "gh" | "rg")
                || (matches!(argv[0], "grep" | "diff") && walks)
            {
                return None;
            }
            let mut named: Vec<String> = probe::file_words(argv)
                .into_iter()
                .map(str::to_string)
                .collect();
            if named.is_empty() {
                named.push(".".to_string());
            }
            Some((named, walks))
        }
    }
}

/// Programs that print something about the computer or their own words, whatever folder they run in.
fn prints(argv: &[&str]) -> bool {
    let (program, rest) = (argv[0], &argv[1..]);
    let all = |known: &[&str]| rest.iter().all(|w| known.contains(w));
    match program {
        "echo" | "printf" => true,
        "true" | "false" | ":" | "groups" | "nproc" | "lscpu" | "tty" => rest.is_empty(),
        "exit" => all(&["0", "1"]) && rest.len() <= 1,
        "set" => all(&["-e", "-u", "-x", "-eu", "-ex", "-eux"]),
        "id" => all(&["-u", "-g", "-G", "-n", "-un", "-gn", "-Gn"]),
        "date" => rest.iter().all(|w| w.starts_with('+') || *w == "-u"),
        "free" => all(&["-h", "-m", "-g", "-b", "-k", "-t"]),
        "uname" => rest
            .iter()
            .all(|w| w.starts_with('-') && w[1..].chars().all(|c| "amnoprsv".contains(c))),
        // Names only: a key can be among the words a program was started with.
        "ps" => processes(rest),
        "pgrep" => {
            let (flags, names): (Vec<&str>, Vec<&str>) =
                rest.iter().copied().partition(|w| w.starts_with('-'));
            names.len() == 1 && flags.iter().all(|w| matches!(*w, "-l" | "-x" | "-lx"))
        }
        "command" => matches!(rest, ["-v" | "-V", names @ ..]
            if !names.is_empty() && names.iter().all(|w| probe::program_name(w))),
        "type" => !rest.is_empty() && rest.iter().all(|w| probe::program_name(w)),
        _ => false,
    }
}

/// `ps -A`, or `ps -eo pid,etime,comm`: which programs run, without the words they were started with
/// (`aux`, `-f`, the column `args`) or their settings (`e`, `-E`).
fn processes(rest: &[&str]) -> bool {
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        let fine = match *word {
            "-A" | "-e" | "--no-headers" => true,
            "-o" | "-eo" | "-Ao" => words.next().is_some_and(|columns| {
                columns
                    .split(',')
                    .all(|c| COLUMNS.contains(&c.trim_end_matches('=')))
            }),
            "-p" | "-u" => words
                .next()
                .is_some_and(|w| probe::plain(w) && !w.starts_with('-')),
            _ => false,
        };
        if !fine {
            return false;
        }
    }
    true
}

const COLUMNS: &[&str] = &[
    "pid", "ppid", "pgid", "user", "uid", "comm", "etime", "lstart", "start", "time", "stat",
    "state", "tty", "tt", "pcpu", "%cpu", "pmem", "%mem", "rss", "vsz",
];

/// The paths of a step that says where a file is, whether it is there, or its fingerprint.
fn asks_about<'a>(argv: &[&'a str]) -> Option<Vec<&'a str>> {
    let (flags, names): (Vec<&str>, Vec<&str>) =
        argv[1..].iter().copied().partition(|w| w.starts_with('-'));
    let known = match argv[0] {
        "readlink" | "realpath" => flags.iter().all(|w| matches!(*w, "-f" | "-e" | "-m")),
        "md5" | "md5sum" | "sha1sum" | "sha256sum" => flags.is_empty(),
        "shasum" => matches!(argv[1..], ["-a", "1" | "256" | "512", ..]) || flags.is_empty(),
        "test" => {
            matches!(argv[1..], [flag, _] if matches!(flag,
                "-d" | "-e" | "-f" | "-h" | "-L" | "-r" | "-s" | "-w" | "-x"))
        }
        _ => false,
    };
    let names = match (argv[0], argv.get(1)) {
        ("shasum", Some(&"-a")) => names[1..].to_vec(),
        _ => names,
    };
    (known && !names.is_empty()).then_some(names)
}

impl Look {
    /// Checks, on the computer itself, that everything this reads is where a look may read once
    /// links are followed. Gives why not.
    pub fn confined(&self, host: &Host) -> Result<(), String> {
        if self.paths.is_empty() {
            return Ok(());
        }
        let resolve = |asked: &[String]| {
            host.realpaths(asked)
                .filter(|real| !real.home.is_empty() && real.resolved.len() == asked.len())
                .ok_or("it cannot say where those paths really are")
        };
        let mut asked: Vec<String> = self.paths.iter().map(|(path, _)| path.clone()).collect();
        if asked.iter().any(|path| path.starts_with(HOME)) {
            let home = resolve(&["/".to_string()])?.home;
            for path in &mut asked {
                if let Some(rest) = path.strip_prefix(HOME) {
                    *path = format!("{}{rest}", home.trim_end_matches('/'));
                }
            }
        }
        let real = resolve(&asked)?;
        let home = real.home.trim_end_matches('/');
        for ((named, (_, walks)), path) in asked.iter().zip(&self.paths).zip(&real.resolved) {
            let at_home = path == home;
            let below: Option<Vec<&str>> = path
                .strip_prefix(home)
                .and_then(|rest| rest.strip_prefix('/'))
                .map(|rest| rest.split('/').collect());
            let fine = at_home
                || below.map_or_else(
                    || probe::system_path(path) || probe::readable_in_termux_home(path),
                    |parts| probe::readable_below_home(&parts),
                );
            if !fine || (*walks && (at_home || holds_everything(path))) {
                return Err(format!("{named} leads somewhere a look may not read"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
