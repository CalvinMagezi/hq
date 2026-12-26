//! Who brings the old build back when nothing else would.
//!
//! A service manager starts a host again when a new build dies on it. A host somebody started by
//! hand has no such thing, so before it becomes the new build it leaves a guard behind: the kept
//! old build, started with the host's own arguments and [`GUARD_ENV`]. The guard only waits.
//!
//! * The update is confirmed or undone, or the host was stopped on purpose: the guard leaves.
//! * The host is gone while the update still waits: the guard puts the old file back and becomes
//!   that host.
//! * The host is still there long after its own rollback should have run: it is hung, so the
//!   guard ends it first and then does the same.

use super::Journal;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// `<host pid>:<seconds>`, with `:detached` once the guard is on its own.
pub const GUARD_ENV: &str = "HQ_HOST_UPDATE_GUARD";
const DETACHED: &str = "detached";
/// What the guard allows on top of the confirm window before it takes the host for hung.
const GRACE: Duration = Duration::from_secs(90);
const POLL: Duration = Duration::from_millis(500);
/// How long a killed host gets to let go of its folder.
const LET_GO: Duration = Duration::from_secs(10);
/// Tries at starting a file that was written a moment ago ("text file busy").
const SPAWN_TRIES: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub host_pid: i32,
    pub window: Duration,
    detached: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing to do any more.
    StandDown,
    /// The host is gone or hung with its update unconfirmed; this is why.
    TakeOver(String),
}

fn parse(value: &str) -> Option<Job> {
    let mut parts = value.split(':');
    let host_pid = parts.next()?.parse().ok().filter(|p| *p > 1)?;
    let window = Duration::from_secs(parts.next()?.parse().ok()?);
    let detached = parts.next() == Some(DETACHED);
    Some(Job {
        host_pid,
        window,
        detached,
    })
}

/// The job this process was started with, if it was started as a guard.
pub fn from_env() -> Option<Job> {
    parse(&std::env::var(GUARD_ENV).ok()?)
}

fn start(exe: &Path, value: &str) -> io::Result<std::process::Child> {
    let mut tries = 0;
    loop {
        let spawned = Command::new(exe)
            .args(std::env::args_os().skip(1))
            .env(GUARD_ENV, value)
            .stdin(Stdio::null())
            // Its own group, so what ends the host from a terminal does not end the guard too.
            .process_group(0)
            .spawn();
        match spawned {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && tries < SPAWN_TRIES => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

/// Leaves a guard behind: the kept build of the update that is waiting in `dir`.
pub fn leave(dir: &Path, confirm_window: Duration) -> io::Result<()> {
    let backup = Journal::load(dir)
        .pending
        .ok_or_else(|| io::Error::other("no update is pending, nothing to guard"))?
        .backup;
    let value = format!(
        "{}:{}",
        std::process::id(),
        (confirm_window + GRACE).as_secs()
    );
    // The first process only starts the second and exits, so the host, which is about to become
    // another program, is left with no child of its own to reap.
    let status = start(&backup, &value)?.wait()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "the kept build would not start as a guard ({status})"
        )))
    }
}

fn alive(pid: i32) -> bool {
    nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
}

impl Job {
    /// Starts the guard on its own, when this process is only its starter. True when it did and
    /// this process should exit.
    pub fn detach(&self) -> io::Result<bool> {
        if self.detached {
            return Ok(false);
        }
        let value = format!("{}:{}:{DETACHED}", self.host_pid, self.window.as_secs());
        start(&std::env::current_exe()?, &value)?;
        Ok(true)
    }

    /// Waits until the update in `dir` is settled, or the host that runs it is lost.
    pub fn wait(&self, dir: &Path) -> Verdict {
        let deadline = Instant::now() + self.window;
        loop {
            match Journal::load(dir).pending {
                Some(p) if !p.stopped => {}
                _ => return Verdict::StandDown,
            }
            if crate::server::folder_is_free(dir) {
                return Verdict::TakeOver(
                    "the new build stopped before the update was confirmed".into(),
                );
            }
            // Held by somebody else than the host that was guarded: not ours to touch.
            if !alive(self.host_pid) {
                return Verdict::StandDown;
            }
            if Instant::now() >= deadline {
                return self.end_hung_host(dir);
            }
            std::thread::sleep(POLL);
        }
    }

    fn end_hung_host(&self, dir: &Path) -> Verdict {
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(self.host_pid),
            nix::sys::signal::Signal::SIGKILL,
        );
        let deadline = Instant::now() + LET_GO;
        while !crate::server::folder_is_free(dir) {
            if Instant::now() >= deadline {
                return Verdict::StandDown;
            }
            std::thread::sleep(POLL);
        }
        Verdict::TakeOver("the new build stopped answering and never confirmed the update".into())
    }
}

/// Puts the old build back and says which file to become.
pub fn take_over(dir: &Path, why: &str) -> io::Result<PathBuf> {
    let exe = Journal::load(dir)
        .pending
        .ok_or_else(|| io::Error::other("no update is pending"))?
        .exe;
    super::roll_back(dir, why)?;
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::super::{Outcome, begin, stood_down};
    use super::*;
    use crate::update::Build;
    use std::fs;

    fn swapped() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let exe = dir.path().join("hq");
        let staged = dir.path().join(".hq.staged");
        fs::create_dir_all(&run).unwrap();
        fs::write(&exe, "old build").unwrap();
        fs::write(&staged, "new build").unwrap();
        let build = |v: &str, sha: &str| Build {
            version: v.into(),
            git_sha: sha.into(),
        };
        begin(
            &run,
            &exe,
            &staged,
            build("0.9.0", "aaaaaaa1111"),
            build("0.9.1", "bbbbbbb2222"),
        )
        .unwrap();
        (dir, run, exe)
    }

    fn job(host_pid: u32, window: Duration) -> Job {
        parse(&format!("{host_pid}:{}:{DETACHED}", window.as_secs())).unwrap()
    }

    fn hold(run: &Path) -> fs::File {
        let lock = fs::File::create(run.join("host.lock")).unwrap();
        lock.try_lock().unwrap();
        lock
    }

    #[test]
    fn only_a_whole_job_is_read() {
        let first = parse("4242:390").unwrap();
        assert_eq!((first.host_pid, first.detached), (4242, false));
        assert_eq!(first.window, Duration::from_secs(390));
        assert!(parse("4242:390:detached").unwrap().detached);
        for bad in ["", "4242", "x:1", "0:1", "1:1", "-1:5", "4242:x"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_host_that_is_gone_is_taken_over_with_the_old_file() {
        let (_dir, run, exe) = swapped();
        let verdict = job(std::process::id(), Duration::from_secs(60)).wait(&run);
        let Verdict::TakeOver(why) = verdict else {
            panic!("{verdict:?}");
        };
        assert_eq!(take_over(&run, &why).unwrap(), exe);
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old build");
        let last = Journal::load(&run).last.unwrap();
        assert_eq!(last.outcome, Outcome::RolledBack);
    }

    #[test]
    fn a_settled_or_stopped_host_is_left_alone() {
        let (_dir, run, exe) = swapped();
        stood_down(&run);
        assert_eq!(
            job(std::process::id(), Duration::from_secs(60)).wait(&run),
            Verdict::StandDown
        );
        super::super::confirm(
            &run,
            &Build {
                version: "0.9.1".into(),
                git_sha: "bbbbbbb2222".into(),
            },
            "bbbbbbb2222",
        )
        .unwrap();
        assert_eq!(
            job(std::process::id(), Duration::from_secs(60)).wait(&run),
            Verdict::StandDown
        );
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new build");
    }

    #[test]
    fn another_host_in_the_folder_is_not_touched() {
        let (_dir, run, exe) = swapped();
        let _held = hold(&run);
        let mut gone = Command::new("true").spawn().unwrap();
        let pid = gone.id();
        gone.wait().unwrap();
        assert_eq!(
            job(pid, Duration::from_secs(60)).wait(&run),
            Verdict::StandDown
        );
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new build");
    }

    #[test]
    fn a_hung_host_is_ended_before_anything_is_changed() {
        let (_dir, run, _exe) = swapped();
        // The child holds the folder's lock, as a hung host would.
        let held = hold(&run);
        let mut hung = Command::new("sleep")
            .arg("60")
            .stdin(Stdio::from(held))
            .spawn()
            .unwrap();
        let pid = hung.id();
        let reaper = std::thread::spawn(move || hung.wait().unwrap());
        let verdict = job(pid, Duration::from_secs(1)).wait(&run);
        assert!(matches!(verdict, Verdict::TakeOver(_)), "{verdict:?}");
        assert!(!reaper.join().unwrap().success(), "it was killed");
    }
}
