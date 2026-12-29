//! One agent process in a pseudo-terminal, with its emulated screen.

use crate::detect::{Detection, Dialog};
use crate::emu::{Emulator, FirstPaint, Row};
use crate::error::HostError;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use portable_pty::{ChildKiller, CommandBuilder, PtySize, native_pty_system};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

mod follow;
pub(crate) use follow::{Followed, Have};

const READ_CHUNK: usize = 16 * 1024;
/// After SIGHUP, how long a process group gets to exit before SIGKILL.
const KILL_GRACE: Duration = Duration::from_secs(2);
/// After the process exits, how long to wait for the reader to drain what it
/// printed last. Descendants that keep the terminal open must not block this.
const DRAIN_GRACE: Duration = Duration::from_millis(300);
/// Long enough for a program to see the first of two size changes.
const REDRAW_PAUSE: Duration = Duration::from_millis(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneStatus {
    Running,
    Exited { code: u32 },
}

struct State {
    last_output: Instant,
    bytes: u64,
    exit: Option<u32>,
    reader_done: bool,
}

struct Shared {
    emu: Mutex<Box<dyn Emulator>>,
    state: Mutex<State>,
    changed: Condvar,
    /// The last output, for viewers that follow. Written only while the emulator is locked, and
    /// never held while another lock here is taken.
    tail: Mutex<follow::Tail>,
    /// Viewers attached to this pane. Locked only while the emulator is, in that order.
    viewers: Mutex<Vec<SyncSender<Frame>>>,
}

/// What a viewer is sent after its first paint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Frame {
    /// Output exactly as the process wrote it.
    Out(Vec<u8>),
    /// The process ended with this code; nothing follows.
    Exit(u32),
    /// Nothing to send: wakes a viewer's sending side so it looks at once whether its viewer left.
    Check,
}

/// How many output chunks a viewer may fall behind before it is cut loose (16 KiB each at most).
const VIEWER_QUEUE: usize = 512;

/// A viewer's first paint and the stream that follows it, with nothing between them lost.
pub(crate) struct Attached {
    pub paint: FirstPaint,
    pub frames: Receiver<Frame>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Shared {
    /// Sends output to every viewer. One that is full or gone is dropped, so a stuck viewer can
    /// never slow the pane; it sees its stream end and attaches again for a fresh paint.
    fn broadcast(&self, bytes: &[u8]) {
        let mut viewers = lock(&self.viewers);
        if viewers.is_empty() {
            return;
        }
        viewers.retain(|tx| match tx.try_send(Frame::Out(bytes.to_vec())) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        });
    }

    /// Wakes every viewer's sending side. Used when one viewer left, so its sender ends now and
    /// not at its next timer; the others look and carry on.
    fn nudge(&self) {
        for tx in lock(&self.viewers).iter() {
            let _ = tx.try_send(Frame::Check);
        }
    }

    fn broadcast_exit(&self, code: u32) {
        for tx in lock(&self.viewers).drain(..) {
            let _ = tx.try_send(Frame::Exit(code));
        }
    }

    /// Blocks until the process exits, returning its exit code.
    fn wait_exit(&self, timeout: Duration) -> Result<u32, HostError> {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.state);
        loop {
            if let Some(code) = state.exit {
                return Ok(code);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(HostError::Timeout(timeout));
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }
}

/// Called once a pane's process has exited and its output has been read.
pub(crate) type ExitHook = Arc<dyn Fn() + Send + Sync>;

/// How to start a pane again after a host restart.
#[derive(Clone)]
pub(crate) struct Resume {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub scrollback_rows: usize,
}

/// A state an agent reported through a hook, and the event that said so.
#[derive(Debug, Clone)]
pub(crate) struct Reported {
    pub state: crate::detect::AgentState,
    pub event: String,
}

/// What the rules read off the screen, and what the screen was when they did. The host looks at
/// every pane four times a second, so a screen nobody wrote to is read once.
struct DialogRead {
    bytes: u64,
    size: (u16, u16),
    /// The agent kind whose rules were asked.
    kind: String,
    detection: Option<Detection>,
    /// The dialog the rule in `detection` reads, once someone asked for it.
    dialog: Option<Option<Arc<Dialog>>>,
}

/// How long typing into a pane may take before the host gives up on it.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// How often a write waits to see whether the one ahead of it finished.
const WRITE_RETRY: Duration = Duration::from_millis(5);
pub(crate) struct Pane {
    pub(crate) argv: Vec<String>,
    pub(crate) resume: Option<Resume>,
    pub(crate) agent: Option<String>,
    pub(crate) sandbox: Option<crate::sandbox::SandboxSpec>,
    pub(crate) idle_ttl: Option<std::time::Duration>,
    /// When the host ends it by itself, in unix seconds, whoever can or cannot reach the host then.
    /// Zero for a pane with no limit. Set at the start and moved only by [`Pane::keep_until`].
    ends_at: std::sync::atomic::AtomicU64,
    /// Who started it and why, as the starter said (`spawned_by` and so on); shown, never acted on.
    pub(crate) meta: std::collections::BTreeMap<String, String>,
    pub(crate) cwd: PathBuf,
    pub(crate) pid: Option<u32>,
    pub(crate) started: Instant,
    shared: Arc<Shared>,
    /// Someone asked this process to stop; it may take a moment to exit.
    stopping: AtomicBool,
    /// Sequence number of the last state-change event for this agent: a counter
    /// that only goes up, for clients that alert once per change.
    state_seq: AtomicU64,
    /// A turn finished and the agent has not worked since.
    done: AtomicBool,
    /// The last state an event was sent for; None before the first one. Held
    /// while a change is announced, so the watcher and a hook report cannot
    /// announce the same change twice.
    announced: Mutex<Option<crate::detect::AgentState>>,
    /// A later command to resume with, replacing `resume.argv`.
    resume_argv: Mutex<Option<Vec<String>>>,
    /// The agent kind to read this pane's screen as, set while it runs: a shell that a person
    /// started an agent in. A kind given at spawn wins.
    detect_as: Mutex<Option<String>>,
    /// What the agent last said about itself through a hook.
    reported: Mutex<Option<Reported>>,
    /// The agent's own id for its conversation, as its hooks reported it.
    session_id: Mutex<Option<String>>,
    /// The dialog last read off the screen, kept until the output or the size changes.
    dialog_read: Mutex<Option<DialogRead>>,
    /// The dialog the agent is waiting at, as `(identity, number)`: answers name it by number.
    dialog_seq: Mutex<Option<(u64, u64)>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    /// A write is in flight and has not finished: the program is not reading.
    writing: Arc<AtomicBool>,
    /// The controlling side of the terminal.
    pub(crate) tty: OwnedFd,
    /// The library's way to end the child; a pane taken over from another host has none.
    killer: Mutex<Option<Box<dyn ChildKiller + Send + Sync>>>,
    /// The egress listener this pane's sandbox is allowed to reach.
    pub(crate) egress_port: Option<u16>,
    /// A private copy of a login made for this pane, removed when it ends.
    pub(crate) staged: Option<PathBuf>,
    pub(crate) scrollback_rows: usize,
}

pub(crate) struct LaunchArgs {
    pub argv: Vec<String>,
    /// What actually runs when it differs from `argv` (the command inside a sandbox).
    pub exec: Option<Vec<String>>,
    pub sandbox: Option<crate::sandbox::SandboxSpec>,
    pub idle_ttl: Option<std::time::Duration>,
    pub ends_at: Option<u64>,
    pub meta: std::collections::BTreeMap<String, String>,
    pub resume: Option<Resume>,
    pub on_exit: Option<ExitHook>,
    pub agent: Option<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub rows: u16,
    pub cols: u16,
    pub egress_port: Option<u16>,
    pub staged: Option<PathBuf>,
    pub scrollback_rows: usize,
}

/// A running (or finished) pane another host image left for this one. `emu` already holds its
/// screen.
pub(crate) struct AdoptArgs {
    pub tty: OwnedFd,
    pub pid: Option<u32>,
    pub exit: Option<u32>,
    pub bytes: u64,
    pub quiet: Duration,
    pub age: Duration,
    pub argv: Vec<String>,
    pub sandbox: Option<crate::sandbox::SandboxSpec>,
    pub idle_ttl: Option<Duration>,
    pub ends_at: Option<u64>,
    pub meta: std::collections::BTreeMap<String, String>,
    pub resume: Option<Resume>,
    pub agent: Option<String>,
    pub cwd: PathBuf,
    pub egress_port: Option<u16>,
    pub staged: Option<PathBuf>,
    pub scrollback_rows: usize,
    pub on_exit: Option<ExitHook>,
}

/// What a pane remembers about its agent, which a new host image must not have to work out again.
#[derive(Default)]
pub(crate) struct Memory {
    pub state_seq: u64,
    pub done: bool,
    pub announced: Option<crate::detect::AgentState>,
    pub resume_argv: Option<Vec<String>>,
    pub detect_as: Option<String>,
    pub reported: Option<Reported>,
    pub session_id: Option<String>,
    /// The announced dialog, as `(identity, number)`.
    pub dialog_seq: Option<(u64, u64)>,
}

impl Pane {
    pub(crate) fn spawn(args: LaunchArgs, emu: Box<dyn Emulator>) -> Result<Self, HostError> {
        let command = args.argv.join(" ");
        let spawn_err = |detail: String| HostError::Spawn {
            command: command.clone(),
            detail,
        };
        let (program, rest) = args
            .exec
            .as_ref()
            .unwrap_or(&args.argv)
            .split_first()
            .ok_or_else(|| spawn_err("empty command".into()))?;
        // The pty library quietly starts the process in the home directory when
        // the working directory is missing, so check it here.
        if !args.cwd.is_absolute() || !args.cwd.is_dir() {
            return Err(spawn_err(format!(
                "working directory {} is not an existing absolute directory",
                args.cwd.display()
            )));
        }

        let pair = native_pty_system()
            .openpty(PtySize {
                rows: args.rows,
                cols: args.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| spawn_err(e.to_string()))?;
        // Take our own hold on the terminal before starting the process, so a failure here
        // cannot leave an untracked child behind.
        let tty = pair
            .master
            .as_raw_fd()
            .ok_or_else(|| spawn_err("the terminal has no descriptor".into()))
            .and_then(|raw| crate::tty::duplicate(raw).map_err(|e| spawn_err(e.to_string())))?;
        let (reader, writer) = ends(&tty).map_err(|e| spawn_err(e.to_string()))?;
        let mut builder = CommandBuilder::new(program);
        builder.args(rest);
        builder.cwd(&args.cwd);
        builder.env_clear();
        for (k, v) in &args.env {
            builder.env(k, v);
        }
        // The process is started on the thread that then waits for it, which lives as long as the
        // process does. A sandbox wrapper that dies with its parent (bubblewrap's
        // `--die-with-parent`) is tied by Linux to the parent *thread*: started from a request's
        // thread, it was killed the moment that request ended.
        let shared = Shared::new(emu, Instant::now(), 0, None);
        let slave = pair.slave;
        let (ready, started) = mpsc::channel();
        let (waited, on_exit) = (shared.clone(), args.on_exit);
        std::thread::Builder::new()
            .name("hq-pane".into())
            .spawn(move || {
                let child = slave.spawn_command(builder);
                // The terminal closes when the process does, not when this thread ends.
                drop(slave);
                let mut child = match child {
                    Ok(child) => child,
                    Err(e) => {
                        let _ = ready.send(Err(e.to_string()));
                        return;
                    }
                };
                let _ = ready.send(Ok((child.process_id(), child.clone_killer())));
                let code = child.wait().map(|s| s.exit_code()).unwrap_or(u32::MAX);
                publish_exit(code, &waited, on_exit);
            })
            .map_err(|e| spawn_err(e.to_string()))?;
        let (pid, killer) = started
            .recv()
            .map_err(|_| spawn_err("its thread stopped before it started".into()))?
            .map_err(spawn_err)?;
        spawn_reader(reader, shared.clone());

        Ok(Self {
            argv: args.argv,
            resume: args.resume,
            agent: args.agent,
            sandbox: args.sandbox,
            idle_ttl: args.idle_ttl,
            ends_at: args.ends_at.unwrap_or(0).into(),
            meta: args.meta,
            cwd: args.cwd,
            pid,
            started: Instant::now(),
            shared,
            stopping: AtomicBool::new(false),
            state_seq: AtomicU64::new(0),
            done: AtomicBool::new(false),
            announced: Mutex::new(None),
            resume_argv: Mutex::new(None),
            detect_as: Mutex::new(None),
            reported: Mutex::new(None),
            session_id: Mutex::new(None),
            dialog_read: Mutex::new(None),
            dialog_seq: Mutex::new(None),
            writer: Arc::new(Mutex::new(Box::new(writer))),
            writing: Arc::new(AtomicBool::new(false)),
            tty,
            killer: Mutex::new(Some(killer)),
            egress_port: args.egress_port,
            staged: args.staged,
            scrollback_rows: args.scrollback_rows,
        })
    }

    /// Takes over a pane whose process was started by an earlier image of this same process,
    /// which is why it can still be waited for.
    pub(crate) fn adopt(
        args: AdoptArgs,
        emu: Box<dyn Emulator>,
        memory: Memory,
    ) -> std::io::Result<Self> {
        let (reader, writer) = ends(&args.tty)?;
        let now = Instant::now();
        let back = |d: Duration| now.checked_sub(d).unwrap_or(now);
        let shared = Shared::new(emu, back(args.quiet), args.bytes, args.exit);
        if args.exit.is_none() {
            spawn_reader(reader, shared.clone());
            let pid = args.pid.and_then(|p| i32::try_from(p).ok());
            spawn_waiter(move || wait_for(pid), shared.clone(), args.on_exit);
        }
        Ok(Self {
            argv: args.argv,
            resume: args.resume,
            agent: args.agent,
            sandbox: args.sandbox,
            idle_ttl: args.idle_ttl,
            ends_at: args.ends_at.unwrap_or(0).into(),
            meta: args.meta,
            cwd: args.cwd,
            pid: args.pid,
            started: back(args.age),
            shared,
            stopping: AtomicBool::new(false),
            state_seq: AtomicU64::new(memory.state_seq),
            done: AtomicBool::new(memory.done),
            announced: Mutex::new(memory.announced),
            resume_argv: Mutex::new(memory.resume_argv),
            detect_as: Mutex::new(memory.detect_as),
            reported: Mutex::new(memory.reported),
            session_id: Mutex::new(memory.session_id),
            dialog_read: Mutex::new(None),
            dialog_seq: Mutex::new(memory.dialog_seq),
            writer: Arc::new(Mutex::new(Box::new(writer))),
            writing: Arc::new(AtomicBool::new(false)),
            tty: args.tty,
            killer: Mutex::new(None),
            egress_port: args.egress_port,
            staged: args.staged,
            scrollback_rows: args.scrollback_rows,
        })
    }

    /// What the agent has told the host so far, to hand to the next image.
    pub(crate) fn memory(&self) -> Memory {
        Memory {
            state_seq: self.state_seq(),
            done: self.is_done(),
            announced: *lock(&self.announced),
            resume_argv: lock(&self.resume_argv).clone(),
            detect_as: lock(&self.detect_as).clone(),
            reported: self.reported(),
            session_id: self.agent_session_id(),
            dialog_seq: *lock(&self.dialog_seq),
        }
    }

    /// The screen, held still: while the guard lives, nothing more is read from the terminal.
    pub(crate) fn freeze(&self) -> MutexGuard<'_, Box<dyn Emulator>> {
        lock(&self.shared.emu)
    }

    /// Makes a full-screen program draw itself again, by changing the terminal's size and
    /// changing it back: its scroll margins are not carried between images. A program on the
    /// normal screen is left alone, since drawing again there can repeat lines in the scrollback.
    pub(crate) fn redraw(&self) {
        let (rows, cols) = self.size();
        if self.with_emu(|e| e.alt_screen())
            && rows > 1
            && crate::tty::set_size(&self.tty, rows - 1, cols).is_ok()
        {
            std::thread::sleep(REDRAW_PAUSE);
            let _ = crate::tty::set_size(&self.tty, rows, cols);
        }
    }

    /// Waits a moment for a write in flight to finish. False when it has not.
    pub(crate) fn drain_writes(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while self.writing.load(Ordering::SeqCst) {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(WRITE_RETRY);
        }
        true
    }

    pub(crate) fn status(&self) -> PaneStatus {
        match lock(&self.shared.state).exit {
            Some(code) => PaneStatus::Exited { code },
            None => PaneStatus::Running,
        }
    }

    pub(crate) fn bytes_seen(&self) -> u64 {
        lock(&self.shared.state).bytes
    }

    pub(crate) fn quiet_for(&self) -> Duration {
        lock(&self.shared.state).last_output.elapsed()
    }

    pub(crate) fn size(&self) -> (u16, u16) {
        lock(&self.shared.emu).size()
    }

    pub(crate) fn with_emu<T>(&self, f: impl FnOnce(&mut dyn Emulator) -> T) -> T {
        f(lock(&self.shared.emu).as_mut())
    }

    pub(crate) fn rows(&self, whole_history: bool) -> Vec<Row> {
        self.with_emu(|e| {
            if whole_history {
                e.history()
            } else {
                e.visible()
            }
        })
    }

    /// Types `bytes` into the pane. The write runs on its own thread and this
    /// gives up after `WRITE_TIMEOUT`, so a program that stopped reading its
    /// terminal cannot hold a connection forever. While one write is stuck, the
    /// next ones fail at once instead of piling up behind it.
    pub(crate) fn write(&self, bytes: &[u8]) -> Result<(), HostError> {
        let deadline = Instant::now() + WRITE_TIMEOUT;
        // Another write may be mid-flight. A healthy one finishes at once; a
        // stuck one outlasts the deadline and this one gives up too.
        while self.writing.swap(true, Ordering::SeqCst) {
            if Instant::now() >= deadline {
                return Err(HostError::Timeout(WRITE_TIMEOUT));
            }
            std::thread::sleep(WRITE_RETRY);
        }
        let (writer, writing) = (self.writer.clone(), self.writing.clone());
        let data = bytes.to_vec();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().spawn(move || {
            let result = {
                let mut w = lock(&writer);
                w.write_all(&data).and_then(|()| w.flush())
            };
            writing.store(false, Ordering::SeqCst);
            let _ = done_tx.send(result);
        });
        if let Err(e) = spawned {
            self.writing.store(false, Ordering::SeqCst);
            return Err(HostError::Io(e.to_string()));
        }
        match done_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(result) => result.map_err(|e| HostError::Io(e.to_string())),
            Err(_) => Err(HostError::Timeout(WRITE_TIMEOUT)),
        }
    }

    /// Starts a viewer: the screen as it is now and every byte the process writes after it. Both
    /// are taken under the emulator's lock, which the reader also holds while it feeds the
    /// emulator and the viewers, so no byte falls between the paint and the stream.
    pub(crate) fn attach(&self, scrollback_limit: usize) -> Attached {
        let mut emu = lock(&self.shared.emu);
        let paint = emu.first_paint(scrollback_limit);
        let (tx, frames) = sync_channel(VIEWER_QUEUE);
        lock(&self.shared.viewers).push(tx);
        Attached { paint, frames }
    }

    /// See [`Shared::nudge`].
    pub(crate) fn nudge_viewers(&self) {
        self.shared.nudge();
    }

    pub(crate) fn resize(&self, rows: u16, cols: u16) -> Result<(), HostError> {
        crate::tty::set_size(&self.tty, rows, cols).map_err(|e| HostError::Io(e.to_string()))?;
        lock(&self.shared.emu).resize(rows, cols);
        Ok(())
    }

    /// Keeps what an agent's own hook said: its state, and the session to resume it by.
    pub(crate) fn record_report(
        &self,
        state: Option<crate::detect::AgentState>,
        event: &str,
        session_id: Option<String>,
    ) {
        if let Some(state) = state {
            *lock(&self.reported) = Some(Reported {
                state,
                event: event.to_string(),
            });
        }
        if let Some(id) = session_id.filter(|id| !id.is_empty()) {
            *lock(&self.session_id) = Some(id);
        }
    }

    pub(crate) fn set_state_seq(&self, seq: u64) {
        self.state_seq.store(seq, Ordering::SeqCst);
    }

    pub(crate) fn announced(&self) -> MutexGuard<'_, Option<crate::detect::AgentState>> {
        lock(&self.announced)
    }

    pub(crate) fn set_done(&self, done: bool) {
        self.done.store(done, Ordering::SeqCst);
    }

    pub(crate) fn is_done(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }

    pub(crate) fn state_seq(&self) -> u64 {
        self.state_seq.load(Ordering::SeqCst)
    }

    pub(crate) fn set_detect_as(&self, kind: Option<String>) {
        *lock(&self.detect_as) = kind;
    }

    /// The agent kind whose rules read this pane: the one it was started as, else the one set
    /// since.
    pub(crate) fn detect_kind(&self) -> Option<String> {
        self.agent.clone().or_else(|| lock(&self.detect_as).clone())
    }

    pub(crate) fn set_resume_argv(&self, argv: Vec<String>) {
        *lock(&self.resume_argv) = Some(argv);
    }

    /// The command that brings this agent back, if it can be brought back.
    pub(crate) fn resume_argv(&self) -> Option<Vec<String>> {
        let own = self.resume.as_ref()?;
        Some(
            lock(&self.resume_argv)
                .clone()
                .unwrap_or_else(|| own.argv.clone()),
        )
    }

    pub(crate) fn reported(&self) -> Option<Reported> {
        lock(&self.reported).clone()
    }

    /// What the rules of `kind` make of the screen, worked out again only when the output, the
    /// size or the kind changed.
    pub(crate) fn detection(
        &self,
        kind: &str,
        detect: impl FnOnce(&mut dyn Emulator) -> Option<Detection>,
    ) -> Option<Detection> {
        // Output position and size are taken under the screen lock, so the reading matches them.
        let mut emu = lock(&self.shared.emu);
        let (bytes, size) = (self.bytes_seen(), emu.size());
        let mut cached = lock(&self.dialog_read);
        if let Some(c) = cached
            .as_ref()
            .filter(|c| c.bytes == bytes && c.size == size && c.kind == kind)
        {
            return c.detection.clone();
        }
        let detection = detect(emu.as_mut());
        *cached = Some(DialogRead {
            bytes,
            size,
            kind: kind.to_string(),
            detection: detection.clone(),
            dialog: None,
        });
        detection
    }

    /// The dialog behind `detection`, read off the screen it was made from. When the screen has
    /// moved on since, it is read off the screen as it is now and not kept.
    pub(crate) fn dialog(
        &self,
        detection: &Detection,
        read: impl FnOnce(&mut dyn Emulator) -> Option<Dialog>,
    ) -> Option<Arc<Dialog>> {
        let mut emu = lock(&self.shared.emu);
        let (bytes, size) = (self.bytes_seen(), emu.size());
        let mut cached = lock(&self.dialog_read);
        let mut current = cached.as_mut().filter(|c| {
            c.bytes == bytes && c.size == size && c.detection.as_ref() == Some(detection)
        });
        if let Some(known) = current.as_ref().and_then(|c| c.dialog.clone()) {
            return known;
        }
        let dialog = read(emu.as_mut()).map(Arc::new);
        if let Some(c) = current.as_mut() {
            c.dialog = Some(dialog.clone());
        }
        dialog
    }

    /// The number of the dialog with `identity`, if it is the one announced.
    pub(crate) fn dialog_seq(&self, identity: u64) -> Option<u64> {
        lock(&self.dialog_seq)
            .filter(|(id, _)| *id == identity)
            .map(|(_, seq)| seq)
    }

    pub(crate) fn set_dialog_seq(&self, numbered: Option<(u64, u64)>) {
        *lock(&self.dialog_seq) = numbered;
    }

    pub(crate) fn has_dialog_seq(&self) -> bool {
        lock(&self.dialog_seq).is_some()
    }

    pub(crate) fn agent_session_id(&self) -> Option<String> {
        lock(&self.session_id).clone()
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// Stops the process and everything it started: SIGHUP to the process
    /// group (the agent is its own session leader), then SIGKILL to the group
    /// if the leader is still alive after a grace period. Does nothing once
    /// When the host ends it by itself, in unix seconds; `None` with no limit.
    pub(crate) fn ends_at(&self) -> Option<u64> {
        Some(self.ends_at.load(Ordering::SeqCst)).filter(|at| *at != 0)
    }

    /// Moves the end of a pane that already has one; whether it has one. A pane started with no
    /// limit is never given one.
    pub(crate) fn keep_until(&self, at: u64) -> bool {
        let had = self.ends_at().is_some();
        if had {
            self.ends_at.store(at.max(1), Ordering::SeqCst);
        }
        had
    }

    /// the process has exited, so a recycled pid is never signalled.
    pub(crate) fn kill(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if lock(&self.shared.state).exit.is_some() {
            return;
        }
        let Some(pid) = self.pid.and_then(|p| i32::try_from(p).ok()) else {
            if let Some(killer) = lock(&self.killer).as_mut() {
                let _ = killer.kill();
            }
            return;
        };
        let group = Pid::from_raw(pid);
        let _ = killpg(group, Signal::SIGHUP);
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            if shared.wait_exit(KILL_GRACE).is_err() {
                let _ = killpg(group, Signal::SIGKILL);
            }
        });
    }

    /// Kills the process group at once, with no grace period: for a lockdown,
    /// where a child that ignores SIGHUP must not outlive its leader. Like `kill`
    /// it leaves a pane whose process already exited alone: an exited pane can
    /// sit in the registry for hours, and by then its group id may belong to an
    /// unrelated program.
    pub(crate) fn kill_now(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if lock(&self.shared.state).exit.is_some() {
            return;
        }
        match self.pid.and_then(|p| i32::try_from(p).ok()) {
            Some(pid) => {
                let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
            }
            None => {
                if let Some(killer) = lock(&self.killer).as_mut() {
                    let _ = killer.kill();
                }
            }
        }
    }

    pub(crate) fn wait_exit(&self, timeout: Duration) -> Result<u32, HostError> {
        self.shared.wait_exit(timeout)
    }

    /// Blocks until the pane has printed nothing for `quiet`, or exits.
    pub(crate) fn wait_quiet(&self, quiet: Duration, timeout: Duration) -> Result<(), HostError> {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.shared.state);
        loop {
            if state.exit.is_some() || state.last_output.elapsed() >= quiet {
                return Ok(());
            }
            let until_quiet = quiet.saturating_sub(state.last_output.elapsed());
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(HostError::Timeout(timeout));
            }
            state = self
                .shared
                .changed
                .wait_timeout(state, until_quiet.min(left))
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.kill();
    }
}

impl Shared {
    fn new(
        emu: Box<dyn Emulator>,
        last_output: Instant,
        bytes: u64,
        exit: Option<u32>,
    ) -> Arc<Self> {
        Arc::new(Shared {
            emu: Mutex::new(emu),
            state: Mutex::new(State {
                last_output,
                bytes,
                exit,
                reader_done: exit.is_some(),
            }),
            changed: Condvar::new(),
            tail: Mutex::new(follow::Tail::starting_at(bytes)),
            viewers: Mutex::new(Vec::new()),
        })
    }
}

/// The reading and writing ends of a terminal, each its own descriptor.
fn ends(tty: &OwnedFd) -> std::io::Result<(File, File)> {
    Ok((File::from(tty.try_clone()?), File::from(tty.try_clone()?)))
}

/// Waits for a child of this process to end and gives the code the terminal library would.
fn wait_for(pid: Option<i32>) -> u32 {
    let Some(pid) = pid.and_then(rustix::process::Pid::from_raw) else {
        return u32::MAX;
    };
    loop {
        match rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::empty()) {
            Ok(Some((_, status))) => {
                return status
                    .exit_status()
                    .and_then(|c| u32::try_from(c).ok())
                    .unwrap_or(1);
            }
            Ok(None) | Err(rustix::io::Errno::INTR) => {}
            Err(_) => return u32::MAX,
        }
    }
}

/// Output is read only while the screen is locked, so whoever holds that lock knows nothing has
/// been taken from the terminal that the screen does not show.
fn spawn_reader(mut tty: File, shared: Arc<Shared>) {
    std::thread::spawn(move || {
        let mut buf = vec![0u8; READ_CHUNK];
        while crate::tty::wait_readable(&tty) {
            let n = {
                let mut emu = lock(&shared.emu);
                let n = match tty.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                emu.process(&buf[..n]);
                lock(&shared.tail).push(&buf[..n]);
                shared.broadcast(&buf[..n]);
                n
            };
            let mut state = lock(&shared.state);
            state.last_output = Instant::now();
            state.bytes += n as u64;
            drop(state);
            shared.changed.notify_all();
        }
        lock(&shared.state).reader_done = true;
        shared.changed.notify_all();
    });
}

fn spawn_waiter(
    wait: impl FnOnce() -> u32 + Send + 'static,
    shared: Arc<Shared>,
    on_exit: Option<ExitHook>,
) {
    std::thread::spawn(move || publish_exit(wait(), &shared, on_exit));
}

fn publish_exit(code: u32, shared: &Shared, on_exit: Option<ExitHook>) {
    // Publish the exit only after the reader has taken the last output, so
    // a caller that sees the exit also sees everything the process printed.
    let deadline = Instant::now() + DRAIN_GRACE;
    let mut state = lock(&shared.state);
    while !state.reader_done {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        state = shared
            .changed
            .wait_timeout(state, left)
            .unwrap_or_else(|p| p.into_inner())
            .0;
    }
    state.exit = Some(code);
    drop(state);
    shared.changed.notify_all();
    shared.broadcast_exit(code);
    if let Some(hook) = on_exit {
        hook();
    }
}
