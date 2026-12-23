//! Finds the HQ programs running on this machine, for `hq ps`, `stop`, `restart` and `kill`.
//!
//! A process counts by the program it runs and the command it was given, never by its command line
//! holding the words: `pgrep -f "hq start all"` also finds the shell that runs
//! `hq stop && hq start all`, an editor open on a note about it, and a coding agent that was told
//! to run it.

use std::ffi::OsString;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// Names HQ's binary is installed under, besides the one this process has.
const PROGRAMS: [&str; 3] = ["hq", "hq-rs", "hq-bridge"];
/// Options that come before the command and take a value.
const GLOBAL_OPTIONS: [&str; 2] = ["--config", "--vault"];
const POLL: Duration = Duration::from_millis(50);

/// One running HQ program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub pid: u32,
    /// The command and what follows it, such as `["start", "all"]`.
    pub words: Vec<String>,
}

impl Running {
    pub fn runs(&self, command: &str) -> bool {
        self.words.first().is_some_and(|w| w == command)
    }

    /// The component of a `hq start`.
    pub fn component(&self) -> Option<&str> {
        self.runs("start")
            .then(|| self.words.get(1).map_or("all", String::as_str))
    }
}

fn is_program(path: &str) -> bool {
    static OWN_NAME: LazyLock<Option<OsString>> =
        LazyLock::new(|| Some(std::env::current_exe().ok()?.file_name()?.to_owned()));
    let name = path.rsplit('/').next().unwrap_or(path);
    PROGRAMS.contains(&name) || OWN_NAME.as_deref().is_some_and(|own| own == name)
}

/// The words after `hq` and its global options in a command line, if it names `hq` at all.
fn words(command_line: &str) -> Option<Vec<String>> {
    let mut rest = command_line
        .split_whitespace()
        .skip_while(|word| !is_program(word));
    rest.next()?;
    let mut rest = rest.peekable();
    while let Some(word) = rest.peek() {
        if GLOBAL_OPTIONS.contains(word) {
            rest.next();
        } else if !word.starts_with("--") {
            break;
        }
        rest.next();
    }
    Some(rest.map(str::to_string).collect())
}

/// Every HQ program of this machine but this one. Empty where `ps` is missing.
#[cfg(unix)]
pub fn running() -> Vec<Running> {
    let me = std::process::id();
    ps(&["-A", "-ww", "-o", "pid=", "-o", "args="])
        .lines()
        .filter_map(|line| {
            let (pid, line) = line.trim_start().split_once(char::is_whitespace)?;
            let pid: u32 = pid.parse().ok()?;
            let words = words(line)?;
            // The command line only says `hq` somewhere; the program itself must be it.
            (pid != me && is_program(&program(pid))).then_some(Running { pid, words })
        })
        .collect()
}

#[cfg(not(unix))]
pub fn running() -> Vec<Running> {
    Vec::new()
}

#[cfg(unix)]
fn ps(args: &[&str]) -> String {
    std::process::Command::new("ps")
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// What process `pid` runs: a path on macOS, a file name on Linux.
#[cfg(unix)]
fn program(pid: u32) -> String {
    ps(&["-p", &pid.to_string(), "-o", "comm="])
        .trim()
        .to_string()
}

/// How long `pid` has run, as `ps` says it.
#[cfg(unix)]
pub fn uptime(pid: u32) -> String {
    let time = ps(&["-p", &pid.to_string(), "-o", "etime="]);
    match time.trim() {
        "" => "?".to_string(),
        time => time.to_string(),
    }
}

/// Whether `pid` still runs. A process that ended and was not yet collected does not.
pub fn is_alive(pid: u32) -> bool {
    if !hq_core::heartbeat::is_pid_alive(pid) {
        return false;
    }
    #[cfg(unix)]
    {
        !ps(&["-p", &pid.to_string(), "-o", "stat="])
            .trim_start()
            .starts_with('Z')
    }
    #[cfg(not(unix))]
    true
}

/// Asks `pid` and the processes of its group to end and waits up to `patience` for it: HQ finishes
/// a reply it is writing and closes its database. Then it is ended at once. Returns whether it
/// ended by itself.
pub fn end(pid: u32, patience: Duration) -> bool {
    #[cfg(unix)]
    {
        let signal = |args: &[&str]| {
            let _ = std::process::Command::new("kill").args(args).output();
        };
        let id = pid.to_string();
        signal(&["--", &format!("-{id}")]);
        signal(&[&id]);
        let started = Instant::now();
        while is_alive(pid) {
            if started.elapsed() >= patience {
                signal(&["-9", &id]);
                return false;
            }
            std::thread::sleep(POLL);
        }
        true
    }
    #[cfg(not(unix))]
    {
        let _ = (patience, POLL, Instant::now);
        // `/T` takes the child processes too, `/F` ends them without asking.
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Option<String> {
        words(line).map(|w| w.join(" "))
    }

    #[test]
    fn the_command_is_read_past_the_path_and_global_options() {
        for (line, command) in [
            ("hq start all", "start all"),
            ("/usr/local/bin/hq start daemon", "start daemon"),
            ("/Users/x/My Apps/hq web --port 80", "web --port 80"),
            ("hq --config /a/b.yaml start", "start"),
            ("hq --vault=/v --config c host serve", "host serve"),
            ("hq", ""),
        ] {
            assert_eq!(read(line).as_deref(), Some(command), "{line}");
        }
        for line in ["vim start", "/opt/hqx start all", "claude -p 'use hq-cli'"] {
            assert_eq!(read(line), None, "{line}");
        }
    }

    #[cfg(unix)]
    mod real {
        use super::*;
        use std::os::unix::process::CommandExt;
        use std::process::{Child, Command};

        /// `sh` running `script`, as a program called `name`, in a group of its own.
        fn start(name: &str, script: &str, args: &[&str]) -> (tempfile::TempDir, Child) {
            let dir = tempfile::tempdir().unwrap();
            let program = dir.path().join(name);
            std::fs::copy("/bin/sh", &program).unwrap();
            let child = Command::new(&program)
                .args(["-c", script])
                .args(args)
                .process_group(0)
                .spawn()
                .unwrap();
            (dir, child)
        }

        #[test]
        fn a_program_that_only_mentions_the_command_is_not_hq() {
            let (_dir, mut other) = start("agent", "sleep 30; :", &["hq", "start", "all"]);
            assert!(running().iter().all(|p| p.pid != other.id()));
            other.kill().unwrap();
            other.wait().unwrap();
        }

        #[test]
        fn a_program_gets_time_to_finish_and_no_more_than_that() {
            let dir = tempfile::tempdir().unwrap();
            let done = dir.path().join("done");
            let tidy = format!(
                "trap 'sleep 0.5; echo ok > {}; exit 0' TERM; while :; do sleep 0.05; done",
                done.display()
            );
            let (_a, mut child) = start("hq", &tidy, &[]);
            std::thread::sleep(Duration::from_millis(300));
            assert!(end(child.id(), Duration::from_secs(10)));
            assert!(done.exists(), "it was cut off before it finished");
            child.wait().unwrap();

            let (_b, mut child) = start("hq", "trap '' TERM; while :; do sleep 0.05; done", &[]);
            std::thread::sleep(Duration::from_millis(300));
            assert!(!end(child.id(), Duration::from_millis(300)));
            child.wait().unwrap();
        }
    }
}
