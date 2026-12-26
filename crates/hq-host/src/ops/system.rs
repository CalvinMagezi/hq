//! This computer, behind [`Machine`]: fixed commands, the process list and signals.
//!
//! On Linux the process list is read from `/proc`; on macOS from `ps`. Command lines and
//! environments are read only to tell whether HQ started a process: neither leaves this module.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use nix::errno::Errno;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use super::{Machine, Ran, Raw};
use crate::host::{Host, RUN_DIR_ENV};

/// The mark `host.exec` puts in the environment of a command it runs.
pub(crate) const STARTED_BY_ENV: &str = "HQ_STARTED_BY";
const COMMAND_TIMEOUT: Duration = Duration::from_secs(8);
const LIST_TIMEOUT: Duration = Duration::from_secs(8);
/// A process list with every environment in it is large.
const LIST_CAP: usize = 8 * 1024 * 1024;
/// How long the reply has to leave before something that can cut it starts.
const LATER: Duration = Duration::from_secs(2);

pub(crate) struct Real<'a> {
    run_dir: Option<PathBuf>,
    /// The file this host runs from, when it may replace itself with it.
    reload: Option<PathBuf>,
    restart_host: &'a dyn Fn(),
}

impl<'a> Real<'a> {
    pub(crate) fn new(host: &Host, reload: Option<&Path>, restart_host: &'a dyn Fn()) -> Self {
        Self {
            run_dir: host.run_dir(),
            reload: reload.map(Path::to_path_buf),
            restart_host,
        }
    }

    /// For service commands only: no run folder, no reload.
    pub(crate) fn for_services(restart_host: &'a dyn Fn()) -> Self {
        Self {
            run_dir: None,
            reload: None,
            restart_host,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(run_dir: &Path, restart_host: &'a dyn Fn()) -> Self {
        Self {
            run_dir: Some(run_dir.to_path_buf()),
            reload: None,
            restart_host,
        }
    }
}

fn run_fixed(argv: &[String]) -> Result<Ran, String> {
    let (name, args) = argv.split_first().ok_or("empty command")?;
    let path = crate::exec::search_path();
    // These are the system's own, so its copy comes before one on a path an agent can write to.
    let program = hq_sandbox::root_owned_program(name, std::env::split_paths(&path))
        .or_else(|| which::which_in(name, Some(&path), Path::new("/")).ok())
        .ok_or_else(|| format!("`{name}` is not on this computer"))?;
    let mut cmd = Command::new(&program);
    cmd.args(args)
        .current_dir("/")
        .env("PATH", &path)
        .env("LC_ALL", "C");
    let report = crate::exec::supervise(cmd, None, COMMAND_TIMEOUT, &program)
        .map_err(|e| e.message().to_string())?;
    Ok(Ran {
        ok: report.exit_code == Some(0),
        stdout: report.stdout,
        stderr: report.stderr,
    })
}

/// Whether one `NAME=value` entry of an environment says HQ started the process.
fn is_mark(entry: &str, run_dir: Option<&Path>) -> bool {
    let Some((name, value)) = entry.split_once('=') else {
        return false;
    };
    name == STARTED_BY_ENV
        || (name == RUN_DIR_ENV && run_dir.is_some_and(|d| Path::new(value) == d))
}

impl Machine for Real<'_> {
    fn run(&self, argv: &[&str]) -> Result<Ran, String> {
        run_fixed(&argv.iter().map(ToString::to_string).collect::<Vec<_>>())
    }

    fn later(&self, argv: Vec<String>) {
        let _ = std::thread::Builder::new().spawn(move || {
            std::thread::sleep(LATER);
            match run_fixed(&argv) {
                Ok(r) if r.ok => {}
                Ok(r) => eprintln!("hq host: {} failed: {}", argv.join(" "), r.stderr.trim()),
                Err(e) => eprintln!("hq host: {} failed: {e}", argv.join(" ")),
            }
        });
    }

    fn restart_host(&self) {
        (self.restart_host)();
    }

    fn host_reloads(&self) -> bool {
        self.reload.as_deref().is_some_and(crate::handoff::supports)
    }

    fn processes(&self) -> Vec<Raw> {
        list(self.run_dir.as_deref())
    }

    fn alive(&self, pid: u32, start: u64) -> bool {
        alive(pid, start)
    }

    fn signal(&self, pid: u32, force: bool) -> Result<(), String> {
        let Ok(raw) = i32::try_from(pid) else {
            return Err("not a process number".into());
        };
        // 0 and negative numbers mean whole groups.
        if raw <= 1 {
            return Err("not a process that can be stopped".into());
        }
        let signal = if force {
            Signal::SIGKILL
        } else {
            Signal::SIGTERM
        };
        match kill(Pid::from_raw(raw), signal) {
            Ok(()) | Err(Errno::ESRCH) => Ok(()),
            Err(e) => Err(format!("could not stop it: {e}")),
        }
    }
}

// ---- Linux: /proc ----

/// Clock ticks a second in `/proc`, fixed at 100 for every Linux HQ builds for.
const TICKS: u64 = 100;

/// State, parent, ticks used and start tick from `/proc/<pid>/stat`. The name sits in
/// parentheses and may hold spaces, so the fields are counted from the last `)`.
pub(super) fn parse_stat(text: &str) -> Option<(char, u32, u64, u64)> {
    let rest = &text[text.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    let state = f.first()?.chars().next()?;
    let ppid = f.get(1)?.parse().ok()?;
    let used = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    let start = f.get(19)?.parse().ok()?;
    Some((state, ppid, used, start))
}

fn status_number(text: &str, name: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn proc_one(pid: u32, uptime: u64, run_dir: Option<&Path>) -> Option<Raw> {
    let dir = PathBuf::from(format!("/proc/{pid}"));
    let (state, ppid, used, start) = parse_stat(&std::fs::read_to_string(dir.join("stat")).ok()?)?;
    if state == 'Z' {
        return None;
    }
    let status = std::fs::read_to_string(dir.join("status")).ok()?;
    let age = uptime.saturating_sub(start / TICKS);
    // Unreadable for another user's process, which then is never HQ's.
    let marked = std::fs::read(dir.join("environ")).is_ok_and(|env| {
        env.split(|b| *b == 0)
            .any(|e| std::str::from_utf8(e).is_ok_and(|e| is_mark(e, run_dir)))
    });
    Some(Raw {
        pid,
        ppid,
        uid: u32::try_from(status_number(&status, "Uid")?).ok()?,
        start,
        name: std::fs::read_to_string(dir.join("comm"))
            .ok()?
            .trim()
            .to_string(),
        memory_bytes: status_number(&status, "VmRSS").unwrap_or(0) * 1024,
        cpu_percent: if age == 0 {
            0.0
        } else {
            (used as f32 / TICKS as f32 / age as f32) * 100.0
        },
        age_secs: age,
        marked,
        cwd: std::fs::read_link(dir.join("cwd")).ok(),
    })
}

fn proc_list(run_dir: Option<&Path>) -> Vec<Raw> {
    let uptime = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| t.split('.').next()?.parse::<u64>().ok())
        .unwrap_or(0);
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|pid| proc_one(pid, uptime, run_dir))
        .collect()
}

// ---- macOS: ps ----

/// `[[dd-]hh:]mm:ss`.
pub(super) fn parse_etime(text: &str) -> Option<u64> {
    let (days, clock) = match text.split_once('-') {
        Some((d, c)) => (d.parse::<u64>().ok()?, c),
        None => (0, text),
    };
    let mut secs = 0u64;
    for part in clock.split(':') {
        secs = secs * 60 + part.parse::<u64>().ok()?;
    }
    Some(days * 86_400 + secs)
}

/// A number that stands for a start time as `ps` words it.
pub(super) fn start_of(words: &[&str]) -> u64 {
    words
        .join(" ")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// One line of `ps -axo pid=,ppid=,uid=,rss=,%cpu=,etime=,lstart=,comm=`. The program is last
/// because its path may hold spaces.
pub(super) fn parse_ps_line(line: &str) -> Option<Raw> {
    let f: Vec<&str> = line.split_whitespace().collect();
    if f.len() < 12 {
        return None;
    }
    let comm = f[11..].join(" ");
    Some(Raw {
        pid: f[0].parse().ok()?,
        ppid: f[1].parse().ok()?,
        uid: f[2].parse().ok()?,
        memory_bytes: f[3].parse::<u64>().ok()?.saturating_mul(1024),
        cpu_percent: f[4].parse().ok()?,
        age_secs: parse_etime(f[5])?,
        start: start_of(&f[6..11]),
        name: comm.rsplit('/').next().unwrap_or_default().to_string(),
        marked: false,
        cwd: None,
    })
}

/// The processes `ps -axEww -o pid=,command=` shows HQ's mark for: it prints each command
/// followed by its environment, space separated.
pub(super) fn marked_in(text: &str, run_dir: Option<&Path>) -> HashSet<u32> {
    let dir = run_dir.map(|d| format!(" {RUN_DIR_ENV}={}", d.display()));
    let by = format!(" {STARTED_BY_ENV}=");
    text.lines()
        .filter(|line| {
            line.contains(&by)
                || dir.as_deref().is_some_and(|d| {
                    line.match_indices(d).any(|(at, _)| {
                        let after = &line[at + d.len()..];
                        after.is_empty() || after.starts_with(' ')
                    })
                })
        })
        .filter_map(|line| line.split_whitespace().next()?.parse().ok())
        .collect()
}

fn ps(args: &[&str]) -> Option<String> {
    let argv: Vec<String> = ["env", "LC_ALL=C", "ps"]
        .iter()
        .chain(args)
        .map(ToString::to_string)
        .collect();
    crate::quota::run_capture(&argv, None, LIST_TIMEOUT, LIST_CAP)
        .ok()
        .map(|c| c.stdout)
}

fn ps_list(run_dir: Option<&Path>) -> Vec<Raw> {
    let Some(table) = ps(&["-axo", "pid=,ppid=,uid=,rss=,%cpu=,etime=,lstart=,comm="]) else {
        return Vec::new();
    };
    let marked = ps(&["-axEww", "-o", "pid=,command="])
        .map(|t| marked_in(&t, run_dir))
        .unwrap_or_default();
    table
        .lines()
        .filter_map(parse_ps_line)
        .map(|mut r| {
            r.marked = marked.contains(&r.pid);
            r
        })
        .collect()
}

fn list(run_dir: Option<&Path>) -> Vec<Raw> {
    if cfg!(target_os = "macos") {
        ps_list(run_dir)
    } else {
        proc_list(run_dir)
    }
}

fn alive(pid: u32, start: u64) -> bool {
    if cfg!(target_os = "macos") {
        let pid = pid.to_string();
        let Some(line) = ps(&["-o", "stat=,lstart=", "-p", &pid]) else {
            return false;
        };
        let f: Vec<&str> = line.split_whitespace().collect();
        f.len() >= 6 && !f[0].starts_with('Z') && start_of(&f[1..6]) == start
    } else {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|t| parse_stat(&t))
            .is_some_and(|(state, _, _, s)| state != 'Z' && s == start)
    }
}
