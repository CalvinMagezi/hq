//! Keeping the machine awake while agents run (`agent_host.keep_awake: while_sessions`).
//!
//! A laptop that sleeps stops every agent on it, and nobody is told until HQ's unreachable
//! alert fires. The host holds a sleep assertion while at least one agent's process is
//! running and lets go when the last one ends. The assertion is a child process the OS knows
//! (`caffeinate` on macOS, `systemd-inhibit` on Linux) that also watches the host's own pid,
//! so a host that dies without cleaning up does not keep the machine awake for good.
//!
//! Agent processes are not the only reason to stay up. A job card the owner approved (or work the
//! pipeline is waiting on: a queued builder, a review, a CI watch) keeps going between agents, and
//! a Mac that naps in that gap ends a pull request watch and costs the night. HQ, which knows what
//! is live, asks the host to stay awake with `host.hold_awake`. That is a lease, not a switch: it
//! is bounded by the time HQ names (the card's end) and by [`HOLD_LEASE_SECS`] from the last ask,
//! so an HQ that stops asking, or a phone that goes to sleep, lets the machine sleep again.

use serde::Serialize;
use serde_json::{Value, json};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// How long a hold outlasts the ask that made it. HQ asks every minute while it wants the hold,
/// so a few missed asks are survived, and a dead HQ costs at most this much awake time.
pub const HOLD_LEASE_SECS: i64 = 5 * 60;
/// Longest reason kept; it is shown to the owner on the host's status.
const MAX_REASON_CHARS: usize = 120;

/// What HQ asked the host to stay awake for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hold {
    /// When HQ says the reason ends (a job card's end), in seconds since 1970.
    pub until: i64,
    /// A short plain-words reason, cleaned of control characters.
    pub reason: String,
    /// When the lease runs out unless HQ asks again.
    pub lease_ends: i64,
}

impl Hold {
    /// The moment this hold stops counting: the reason's end or the lease, whichever is first.
    pub fn ends(&self) -> i64 {
        self.until.min(self.lease_ends)
    }
}

/// The hold HQ last asked for, and whether the sleep assertion itself is up. One per host.
#[derive(Default)]
pub struct AwakeBook {
    hold: Mutex<Option<Hold>>,
    held: AtomicBool,
    failed: AtomicBool,
}

impl AwakeBook {
    /// Records HQ's ask. A `until` that is not in the future releases the hold. Returns the hold
    /// now in force.
    pub fn hold(&self, until: i64, reason: &str, now: i64) -> Option<Hold> {
        let mut slot = self.hold.lock().unwrap_or_else(|p| p.into_inner());
        *slot = (until > now).then(|| Hold {
            until,
            reason: clean_reason(reason),
            lease_ends: now + HOLD_LEASE_SECS,
        });
        slot.clone()
    }

    /// The hold in force at `now`; one that ran out is forgotten.
    pub fn current(&self, now: i64) -> Option<Hold> {
        let mut slot = self.hold.lock().unwrap_or_else(|p| p.into_inner());
        if slot.as_ref().is_some_and(|h| h.ends() <= now) {
            *slot = None;
        }
        slot.clone()
    }

    /// What the assertion thread reports after each look.
    pub fn note_assertion(&self, held: bool, failed: bool) {
        self.held.store(held, Ordering::Relaxed);
        self.failed.store(failed, Ordering::Relaxed);
    }

    /// The part of `host.status` that says whether this machine is being held awake and why.
    pub fn report(&self, now: i64) -> Value {
        json!({
            "hold": self.current(now),
            "assertion_held": self.held.load(Ordering::Relaxed),
            "assertion_failed": self.failed.load(Ordering::Relaxed),
        })
    }
}

/// The reason as the owner will read it: one line, no control characters, cut short.
fn clean_reason(reason: &str) -> String {
    reason
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_REASON_CHARS)
        .collect()
}

/// The command that holds this platform's sleep assertion until the host (`pid`) exits, or
/// `None` where HQ knows none.
pub fn assertion_command(pid: u32) -> Option<Vec<String>> {
    let pid = pid.to_string();
    if cfg!(target_os = "macos") {
        // -i: no idle sleep. -w: release when that process exits.
        Some(vec!["caffeinate".into(), "-i".into(), "-w".into(), pid])
    } else if cfg!(target_os = "linux") {
        Some(vec![
            "systemd-inhibit".into(),
            "--what=sleep:idle".into(),
            "--who=hq host".into(),
            "--why=Agent sessions are running".into(),
            "--mode=block".into(),
            "tail".into(),
            format!("--pid={pid}"),
            "-f".into(),
            "/dev/null".into(),
        ])
    } else {
        None
    }
}

/// One sleep assertion, held or not.
pub struct KeepAwake {
    argv: Vec<String>,
    child: Option<Child>,
    /// The command could not start; said once, then left alone.
    failed: bool,
}

impl KeepAwake {
    pub fn new(argv: Vec<String>) -> Self {
        KeepAwake {
            argv,
            child: None,
            failed: false,
        }
    }

    /// Holds the assertion while `busy`, lets go of it otherwise. True while it is held.
    pub fn update(&mut self, busy: bool) -> bool {
        // An assertion that ended by itself is gone. One the OS refused (no permission to
        // inhibit sleep on this machine) fails the same way every time, so it is not retried.
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => {}
                Ok(Some(status)) => {
                    self.child = None;
                    if !status.success() {
                        self.give_up(&format!("it exited with {status}"));
                    }
                }
                Err(_) => self.child = None,
            }
        }
        if !busy {
            self.release();
            return false;
        }
        if self.child.is_none() && !self.failed {
            match self.spawn() {
                Ok(child) => self.child = Some(child),
                Err(e) => self.give_up(&e.to_string()),
            }
        }
        self.child.is_some()
    }

    fn give_up(&mut self, why: &str) {
        self.failed = true;
        eprintln!(
            "hq host could not keep this machine awake with {}: {why}",
            self.argv.first().map_or("", String::as_str)
        );
    }

    pub fn held(&self) -> bool {
        self.child.is_some()
    }

    /// The OS refused the assertion (or there is no command), so it is not retried.
    pub fn failed(&self) -> bool {
        self.failed
    }

    fn spawn(&self) -> std::io::Result<Child> {
        let (program, args) = self
            .argv
            .split_first()
            .ok_or_else(|| std::io::Error::other("no command"))?;
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    }

    fn release(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alive(pid: u32) -> bool {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
            || Command::new("kill")
                .args(["-0", &pid.to_string()])
                .status()
                .is_ok_and(|s| s.success())
    }

    #[test]
    fn held_while_busy_and_let_go_after() {
        let mut awake = KeepAwake::new(vec!["sleep".into(), "30".into()]);
        assert!(!awake.update(false));
        assert!(awake.update(true));
        let pid = awake.child.as_ref().unwrap().id();
        assert!(awake.update(true), "held, not started twice");
        assert_eq!(awake.child.as_ref().unwrap().id(), pid);
        assert!(!awake.update(false));
        assert!(!alive(pid), "the assertion is gone once nothing runs");
        assert!(awake.update(true), "and comes back with the next agent");
        let pid = awake.child.as_ref().unwrap().id();
        drop(awake);
        assert!(!alive(pid), "a stopped host lets go");
    }

    #[test]
    fn a_missing_command_is_tried_once() {
        let mut awake = KeepAwake::new(vec!["hq-no-such-sleep-command".into()]);
        assert!(!awake.update(true));
        assert!(awake.failed);
        assert!(!awake.update(true));
    }

    #[test]
    fn an_assertion_that_ended_by_itself_is_started_again() {
        let mut awake = KeepAwake::new(vec!["true".into()]);
        assert!(awake.update(true));
        std::thread::sleep(std::time::Duration::from_millis(200));
        let first = awake.child.as_ref().unwrap().id();
        awake.update(true);
        assert_ne!(awake.child.as_ref().map(Child::id), Some(first));
    }

    #[test]
    fn an_assertion_the_os_refused_is_not_retried() {
        let mut awake = KeepAwake::new(vec!["false".into()]);
        assert!(awake.update(true));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!awake.update(true));
        assert!(awake.failed);
    }

    #[test]
    fn a_hold_ends_with_its_reason_or_its_lease_whichever_is_first() {
        let book = AwakeBook::default();
        assert!(book.current(1_000).is_none());
        let hold = book
            .hold(1_000 + 3_600, "job card until 07:00", 1_000)
            .unwrap();
        assert_eq!(hold.ends(), 1_000 + HOLD_LEASE_SECS, "the lease is shorter");
        assert!(book.current(1_000 + HOLD_LEASE_SECS - 1).is_some());
        assert!(
            book.current(1_000 + HOLD_LEASE_SECS).is_none(),
            "an HQ that stops asking lets the machine sleep"
        );
        // Asked again close to the reason's end: the reason wins.
        let hold = book.hold(2_000, "job card", 1_900).unwrap();
        assert_eq!(hold.ends(), 2_000);
        assert!(book.current(1_999).is_some());
        assert!(book.current(2_000).is_none());
    }

    #[test]
    fn a_hold_is_released_by_a_time_that_is_not_ahead() {
        let book = AwakeBook::default();
        book.hold(5_000, "job card", 1_000);
        assert!(book.hold(0, "", 1_100).is_none());
        assert!(book.current(1_100).is_none());
        assert!(book.hold(1_100, "", 1_100).is_none(), "now is not ahead");
    }

    #[test]
    fn the_reason_is_one_clean_short_line() {
        let book = AwakeBook::default();
        let long = format!("job\ncard\u{1b}[31m {}", "x".repeat(500));
        let hold = book.hold(9_999, &long, 1_000).unwrap();
        assert!(!hold.reason.contains('\n') && !hold.reason.contains('\u{1b}'));
        assert_eq!(hold.reason.chars().count(), MAX_REASON_CHARS);
        assert!(hold.reason.starts_with("job card [31m"));
    }

    #[test]
    fn the_report_says_whether_the_assertion_is_up() {
        let book = AwakeBook::default();
        book.hold(9_999, "job card", 1_000);
        book.note_assertion(true, false);
        let report = book.report(1_001);
        assert_eq!(report["hold"]["reason"], "job card");
        assert_eq!(report["assertion_held"], true);
        assert_eq!(report["assertion_failed"], false);
        assert!(book.report(10_000)["hold"].is_null());
    }

    #[test]
    fn the_platform_command_watches_the_host() {
        if let Some(argv) = assertion_command(4242) {
            assert!(argv.iter().any(|a| a.contains("4242")), "{argv:?}");
        }
    }
}
