//! Handing the running terminals to a new image of the host, and taking them over.

use super::*;
use crate::emu::{FirstPaint, Saved};
use crate::handoff::{Inherited, PaneHandoff};
use crate::pane::{AdoptArgs, Memory, Reported};
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use std::os::fd::{AsRawFd, OwnedFd};

/// How long a write in flight gets to finish before the terminal is moved anyway.
const WRITE_DRAIN: Duration = Duration::from_secs(1);
/// How long an agent that cannot be moved gets to end before the new image starts.
const STOP_WAIT: Duration = Duration::from_secs(4);

/// What `Host::adopt` did.
#[derive(Debug, Default)]
pub struct AdoptReport {
    pub adopted: Vec<String>,
    /// `(name, reason)`: these were stopped, and a resumable one is started again by `restore`.
    pub failed: Vec<(String, String)>,
}

/// Whether a new image can take this terminal over. bubblewrap ties a sandbox's life to the
/// thread that started it (`--die-with-parent`), and `exec` ends every thread. One already told
/// to stop is finished off instead: the thread that would follow up does not survive either.
fn movable(pane: &Pane) -> bool {
    if pane.is_stopping() && pane.status() == PaneStatus::Running {
        return false;
    }
    let confined = pane
        .sandbox
        .as_ref()
        .is_some_and(|s| s.mode == Mode::Process);
    !(cfg!(target_os = "linux") && confined)
}

impl Host {
    /// The names a handover would keep running, and the ones it would stop and start again.
    pub fn handover_plan(&self) -> (Vec<String>, Vec<String>) {
        let (mut kept, mut restarted) = (Vec::new(), Vec::new());
        for (name, pane) in lock(&self.panes).iter() {
            if movable(pane) {
                kept.push(name.clone());
            } else {
                restarted.push(name.clone());
            }
        }
        restarted.extend(lock(&self.acp).keys().cloned());
        (kept, restarted)
    }

    /// Saves the state file, stops what cannot move, holds every other screen still and calls
    /// `run` with what the new image needs. `run` returns only when it failed, and then the
    /// terminals are as they were.
    pub(crate) fn hand_over(
        &self,
        run: impl FnOnce(Vec<PaneHandoff>) -> std::io::Error,
    ) -> std::io::Error {
        // Waits for starts in flight and holds new ones off until the exec, or until this fails.
        let _no_starts = self.starts.write().unwrap_or_else(|p| p.into_inner());
        self.save();
        if let Some(state) = &self.state {
            state.freeze();
        }
        let all: Vec<(String, Arc<Pane>)> = lock(&self.panes)
            .iter()
            .map(|(n, p)| (n.clone(), p.clone()))
            .collect();
        let (moving, staying): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, p)| movable(p));
        let acp: Vec<Arc<AcpPane>> = lock(&self.acp).values().cloned().collect();
        for (_, pane) in &staying {
            pane.kill();
        }
        for pane in &acp {
            pane.kill();
        }
        // Their SIGKILL follows on a thread that the exec would end.
        for (_, pane) in &staying {
            if pane.wait_exit(STOP_WAIT).is_err() {
                pane.kill_now();
            }
        }
        // An ACP agent must be gone before the new image loads its session again.
        let deadline = Instant::now() + STOP_WAIT;
        while acp.iter().any(|p| p.status() == PaneStatus::Running) && Instant::now() < deadline {
            std::thread::sleep(STATE_POLL);
        }
        for (_, pane) in &moving {
            pane.drain_writes(WRITE_DRAIN);
        }
        // From here nothing may lock the pane list: a pane that exits holds it while it waits for
        // the screens held here.
        let mut screens: Vec<_> = moving.iter().map(|(_, p)| p.freeze()).collect();
        let mut records = Vec::new();
        let mut saved = Vec::new();
        for ((name, pane), screen) in moving.iter().zip(screens.iter_mut()) {
            let (rows, cols) = screen.size();
            let picture = screen.save();
            records.push(self.record_of(name, pane, rows, cols, &picture));
            saved.push(picture);
        }
        let mut failed = None;
        for (_, pane) in &moving {
            if let Err(e) = crate::tty::keep_across_exec(&pane.tty, true) {
                failed = Some(e);
                break;
            }
        }
        let failed = failed.unwrap_or_else(|| run(records));
        for (((_, pane), screen), picture) in moving.iter().zip(screens.iter_mut()).zip(&saved) {
            let _ = crate::tty::keep_across_exec(&pane.tty, false);
            screen.keep(picture);
        }
        failed
    }

    fn record_of(
        &self,
        name: &str,
        pane: &Pane,
        rows: u16,
        cols: u16,
        picture: &Saved,
    ) -> PaneHandoff {
        let memory = pane.memory();
        let exit = match pane.status() {
            PaneStatus::Exited { code } => Some(code),
            PaneStatus::Running => None,
        };
        let millis = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        PaneHandoff {
            name: name.to_string(),
            tty_fd: pane.tty.as_raw_fd(),
            pid: pane.pid,
            exit,
            argv: pane.argv.clone(),
            cwd: pane.cwd.clone(),
            agent: pane.agent.clone(),
            sandbox: pane.sandbox.clone(),
            idle_ttl_secs: pane.idle_ttl.map(|t| t.as_secs()),
            ends_at: pane.ends_at(),
            meta: pane.meta.clone(),
            resume: pane.resume.as_ref().map(|r| {
                let keys = r.env.iter().map(|(k, _)| k.clone()).collect();
                (r.argv.clone(), keys)
            }),
            resume_argv: memory.resume_argv,
            token: lock(&self.pane_tokens).get(name).cloned(),
            egress: pane
                .egress_port
                .and_then(|port| self.egress.current(name).filter(|(p, _)| *p == port)),
            staged: pane.staged.clone(),
            rows,
            cols,
            scrollback_rows: pane.scrollback_rows,
            bytes: pane.bytes_seen(),
            quiet_ms: millis(pane.quiet_for()),
            age_ms: millis(pane.started.elapsed()),
            state_seq: memory.state_seq,
            done: memory.done,
            announced: memory.announced,
            detect_as: memory.detect_as,
            reported: memory.reported.map(|r| (r.state, r.event)),
            session_id: memory.session_id,
            dialog_seq: memory.dialog_seq,
            scrollback: picture.main.scrollback.clone(),
            screen: picture.main.screen.clone(),
            alternate: picture
                .alternate
                .as_ref()
                .map(|a| String::from_utf8_lossy(a).into_owned()),
            title: picture.title.clone(),
        }
    }

    /// Takes over the terminals an earlier image left. Call once, after the server has bound and
    /// before `restore`, which starts again whatever was not taken over.
    pub fn adopt(&self, inherited: Inherited) -> AdoptReport {
        let mut report = AdoptReport::default();
        // The file still lists what the old image stopped; `restore` releases it.
        if let Some(state) = &self.state {
            state.hold();
        }
        let locked = self.lockdown_status();
        for (record, tty) in inherited.panes {
            let name = record.name.clone();
            let pid = record.pid;
            let running = record.exit.is_none();
            let taken = match &locked {
                Some(held) => Err(format!("the host is locked down: {}", held.reason)),
                None => tty
                    .map_err(|e| e.to_string())
                    .and_then(|tty| self.take_over(record, tty)),
            };
            match taken {
                Ok(()) => report.adopted.push(name),
                Err(why) => {
                    if running && let Some(group) = pid.and_then(|p| i32::try_from(p).ok()) {
                        let _ = killpg(Pid::from_raw(group), Signal::SIGKILL);
                    }
                    report.failed.push((name, why));
                }
            }
        }
        report
    }

    fn take_over(&self, rec: PaneHandoff, tty: OwnedFd) -> Result<(), String> {
        if !valid_name(&rec.name) {
            return Err("its name is not one this host gives".to_string());
        }
        check_size(rec.rows, rec.cols).map_err(|e| e.to_string())?;
        let scrollback_rows = rec.scrollback_rows.min(MAX_SCROLLBACK_ROWS);
        let mut emu = VtEmulator::new(rec.rows, rec.cols, scrollback_rows);
        emu.restore(&Saved {
            main: FirstPaint {
                scrollback: rec.scrollback,
                screen: rec.screen,
                rows: rec.rows,
                cols: rec.cols,
            },
            alternate: rec.alternate.map(String::into_bytes),
            title: rec.title,
        });
        let egress_port = match rec.egress {
            Some((port, rules)) => {
                self.egress
                    .reopen(&rec.name, port, rules)
                    .map_err(|e| format!("its network door (port {port}): {e}"))?;
                Some(port)
            }
            None => None,
        };
        let resume = rec.resume.map(|(argv, keys)| Resume {
            argv,
            // Only the names are ever saved, so only the names are carried.
            env: keys.into_iter().map(|k| (k, String::new())).collect(),
            scrollback_rows,
        });
        let running = rec.exit.is_none();
        let on_exit = self.exit_hook(&rec.name, egress_port, rec.staged.clone());
        let args = AdoptArgs {
            tty,
            pid: rec.pid,
            exit: rec.exit,
            bytes: rec.bytes,
            quiet: Duration::from_millis(rec.quiet_ms),
            age: Duration::from_millis(rec.age_ms),
            argv: rec.argv,
            sandbox: rec.sandbox,
            idle_ttl: rec.idle_ttl_secs.map(Duration::from_secs),
            ends_at: rec.ends_at,
            meta: rec.meta,
            resume,
            agent: rec.agent,
            cwd: rec.cwd,
            egress_port,
            staged: rec.staged,
            scrollback_rows,
            on_exit: Some(on_exit),
        };
        let memory = Memory {
            state_seq: rec.state_seq,
            done: rec.done,
            announced: rec.announced,
            resume_argv: rec.resume_argv,
            detect_as: rec.detect_as,
            reported: rec.reported.map(|(state, event)| Reported { state, event }),
            session_id: rec.session_id,
            dialog_seq: rec.dialog_seq,
        };
        let pane = Pane::adopt(args, Box::new(emu), memory).map_err(|e| e.to_string())?;
        let pane = Arc::new(pane);
        if let Some(token) = rec.token {
            lock(&self.pane_tokens).insert(rec.name.clone(), token);
        }
        lock(&self.panes).insert(rec.name, pane.clone());
        if running {
            pane.redraw();
        }
        Ok(())
    }
}
