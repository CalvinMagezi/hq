//! Which process listens on a loopback port, for the This computer card when something other
//! than this app answers where HQ would ("another copy holds the port"). Read-only: the app
//! names the process and never signals it.

use serde::Serialize;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A lookup that takes longer than this counts as unknown, so a report never hangs on it.
pub const LOOKUP_LIMIT: Duration = Duration::from_secs(2);
/// How long a name stands before the port is looked at again: the card asks every few seconds.
const KEPT_FOR: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(20);
#[cfg(target_os = "macos")]
const LSOF: &str = "/usr/sbin/lsof";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PortHolder {
    pub pid: u32,
    /// The program's short name, as the OS reports it.
    pub name: String,
}

/// Runs `cmd` with nothing on stdin and stderr, and returns its stdout, or none when it could not
/// start or ran past `limit` (then it is killed).
pub fn run_bounded(mut cmd: Command, limit: Duration) -> Option<String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + limit;
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(POLL);
    }
    let out = child.wait_with_output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The first process in `lsof -F pc` output: a `p<pid>` line, then its `c<name>` line.
pub fn parse_lsof(out: &str) -> Option<PortHolder> {
    let mut pid = None;
    for line in out.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse().ok();
        } else if let (Some(n), Some(pid)) = (line.strip_prefix('c'), pid) {
            return Some(PortHolder {
                pid,
                name: n.to_string(),
            });
        }
    }
    pid.map(|pid| PortHolder {
        pid,
        name: String::new(),
    })
}

/// The process listening on TCP `port` on this machine. Blocking; at most [`LOOKUP_LIMIT`].
#[cfg(target_os = "macos")]
pub fn listener_of(port: u16) -> Option<PortHolder> {
    let mut cmd = Command::new(LSOF);
    cmd.args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-Fpc"]);
    parse_lsof(&run_bounded(cmd, LOOKUP_LIMIT)?)
}

#[cfg(not(target_os = "macos"))]
pub fn listener_of(_port: u16) -> Option<PortHolder> {
    None
}

/// Who holds the port, looked up now and then while something else answers there.
#[derive(Default)]
pub struct PortWatch {
    last: Mutex<Option<(Instant, Option<PortHolder>)>>,
}

impl PortWatch {
    pub async fn holder(&self, port: u16) -> Option<PortHolder> {
        if let Some((at, holder)) = &*self.last.lock().unwrap()
            && at.elapsed() < KEPT_FOR
        {
            return holder.clone();
        }
        let holder = tokio::task::spawn_blocking(move || listener_of(port))
            .await
            .ok()
            .flatten();
        *self.last.lock().unwrap() = Some((Instant::now(), holder.clone()));
        holder
    }

    /// Nothing else answers there now, so the next one is looked up afresh.
    pub fn clear(&self) {
        *self.last.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_listener_is_named() {
        let out = "p4321\ncnode\nf12\np99\nchq\n";
        assert_eq!(
            parse_lsof(out),
            Some(PortHolder {
                pid: 4321,
                name: "node".into()
            })
        );
        assert_eq!(parse_lsof(""), None);
        assert_eq!(parse_lsof("pnot-a-pid\ncx\n"), None);
        assert_eq!(parse_lsof("p7\n").map(|h| h.pid), Some(7));
    }

    #[cfg(unix)]
    #[test]
    fn a_command_that_runs_too_long_is_stopped() {
        let mut slow = Command::new("/bin/sleep");
        slow.arg("5");
        let started = Instant::now();
        assert_eq!(run_bounded(slow, Duration::from_millis(100)), None);
        assert!(started.elapsed() < Duration::from_secs(2));
        let mut echo = Command::new("/bin/echo");
        echo.arg("hi");
        assert_eq!(run_bounded(echo, LOOKUP_LIMIT).as_deref(), Some("hi\n"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_real_listener_is_found() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let found = listener_of(port).expect("lsof found this test's own listener");
        assert_eq!(found.pid, std::process::id());
    }
}
