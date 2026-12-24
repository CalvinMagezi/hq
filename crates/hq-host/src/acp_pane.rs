//! A coding agent driven over the Agent Client Protocol instead of a terminal. Everything the host
//! reads off a screen for a pty agent (state, the dialog, whether a turn is done, the text it wrote)
//! comes here from the protocol, so there are no rule files and no keystrokes to lose.
//!
//! One thread owns the connection. Callers hand it commands and read a shared view, which the
//! thread keeps current and announces through the same event log the pty panes use.

use crate::detect::{AgentState, AnswerMethod, Dialog, DialogKind, DialogOption};
use crate::error::HostError;
use crate::events::{EventKind, EventLog};
use crate::host::{AcpFacts, PaneInfo};
use crate::pane::{ExitHook, PaneStatus};
use crate::sandbox::{Mode, SandboxSpec};
use crate::turn_changes::Gauge;
use crate::turn_record::TurnChanges;
use hq_acp::{
    AgentState as WireState, Choice, ClientError, Connection, FailureKind, OptionKind, StopReason,
    ToolKind, TurnEnd, Waker,
};
use serde_json::json;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Longest the driver sleeps with nothing to do. A message from the agent, its end and a command
/// each end the sleep at once, so this is only a safety net.
const IDLE_WAIT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const COMMAND_ACK_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_GRACE: Duration = Duration::from_secs(2);
/// Prompts held back while a turn runs; more are refused so a runaway caller cannot grow memory.
const MAX_QUEUED_PROMPTS: usize = 16;
const RULE: &str = "acp";
/// What the last turn reports when it ended with no answer twice.
const NO_ANSWER: &str = "no answer after one retry";
const CLIENT_NAME: &str = "agent-hq-host";
const MCP_SERVER_NAME: &str = "agent-hq";
const NO_LOAD_SESSION: &str =
    "the agent cannot load a stored session, so it cannot be brought back";
/// Most characters of a turn's final text handed to callers; the transcript has the rest.
const RESULT_MAX_CHARS: usize = 4000;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) struct AcpLaunch {
    pub name: String,
    pub agent: Option<String>,
    /// What the caller asked to run, shown in listings.
    pub argv: Vec<String>,
    /// What actually runs: `argv`, or the sandbox wrapper around it.
    pub exec: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
    pub sandbox: Option<SandboxSpec>,
    pub idle_ttl: Option<Duration>,
    pub meta: std::collections::BTreeMap<String, String>,
    pub mcp: Option<crate::host::McpEndpoint>,
    /// A stored session to load instead of opening a new one.
    pub resume_session: Option<String>,
    /// The model to switch a new session to.
    pub model: Option<String>,
    /// Names of the extra variables it was started with, kept so a restart can ask for them again.
    pub env_keys: Vec<String>,
    pub events: Arc<EventLog>,
    pub on_exit: ExitHook,
}

/// A dialog the agent waits at, with what it takes to answer it.
struct OpenDialog {
    /// The event number the host announced it with; what callers name when they answer.
    host_seq: u64,
    wire_seq: u64,
    dialog: Arc<Dialog>,
    option_ids: Vec<String>,
    decline: Choice,
}

struct View {
    state: AgentState,
    state_seq: u64,
    done: bool,
    pending: Option<OpenDialog>,
    lines: VecDeque<String>,
    dropped: u64,
    partial: String,
    status: PaneStatus,
    last_activity: Instant,
    bytes: u64,
    facts: AcpFacts,
}

enum Cmd {
    Prompt(String, Sender<Result<(), String>>),
    Answer(u64, Choice, Sender<Result<(), String>>),
    Cancel(Sender<Result<(), String>>),
    Stop,
}

pub(crate) struct AcpPane {
    pub agent: Option<String>,
    pub env_keys: Vec<String>,
    stopping: AtomicBool,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub sandbox: Option<SandboxSpec>,
    pub idle_ttl: Option<Duration>,
    pub meta: std::collections::BTreeMap<String, String>,
    pub started: Instant,
    pid: u32,
    session_id: String,
    /// The model the session is on, kept so a restart can choose it again.
    pub model: Option<String>,
    view: Arc<Mutex<View>>,
    cmds: Sender<Cmd>,
    /// Ends the driver's sleep, so a command is taken at once.
    waker: Waker,
}

impl AcpPane {
    /// Starts the agent, completes the handshake and opens a session. Fails with the agent's own
    /// words when it needs a login or cannot start.
    pub(crate) fn launch(l: AcpLaunch) -> Result<Self, HostError> {
        // The agent is started on the thread that then drives it, which lives as long as the agent
        // does. A sandbox wrapper that dies with its parent (bubblewrap's `--die-with-parent`) is
        // tied by Linux to the parent *thread*: started from a request's thread, it was killed the
        // moment that thread answered and ended, right after its handshake.
        let (ready, answer) = channel();
        let started = std::thread::Builder::new()
            .name("hq-acp-driver".into())
            .spawn(move || match Self::start(l) {
                Ok((pane, driver)) => {
                    let _ = ready.send(Ok(pane));
                    driver.run();
                }
                Err(e) => {
                    let _ = ready.send(Err(e));
                }
            });
        if let Err(e) = started {
            return Err(HostError::Io(format!(
                "could not start the agent's thread: {e}"
            )));
        }
        answer.recv().unwrap_or_else(|_| {
            Err(HostError::Io(
                "the agent's thread ended before it answered".into(),
            ))
        })
    }

    /// Starts the agent, completes the handshake and opens a session, and hands back the pane with
    /// the driver that has still to run (on this same thread, see `launch`).
    fn start(l: AcpLaunch) -> Result<(Self, Driver), HostError> {
        let program = l.exec.first().cloned().unwrap_or_default();
        let spawn_error = |detail: String| HostError::Spawn {
            command: program.clone(),
            detail,
        };
        let mut cmd = std::process::Command::new(&program);
        cmd.args(&l.exec[1..])
            .env_clear()
            .envs(l.env.iter().cloned())
            .current_dir(&l.cwd);
        let mut conn = Connection::spawn(cmd).map_err(|e| spawn_error(e.to_string()))?;
        let started = conn
            .initialize(CLIENT_NAME, HANDSHAKE_TIMEOUT)
            .and_then(|caps| {
                let servers = mcp_servers(l.mcp.as_ref(), &caps);
                let cwd = l.cwd.to_string_lossy();
                match &l.resume_session {
                    Some(_) if !caps.load_session => {
                        Err(hq_acp::ClientError::Protocol(NO_LOAD_SESSION))
                    }
                    Some(id) => conn
                        .load_session(id, &cwd, servers, HANDSHAKE_TIMEOUT)
                        .and_then(|()| {
                            // A saved model the agent no longer offers must not cost the session,
                            // which keeps the model it stored itself. Any other failure is real.
                            let saved = l.model.as_deref().filter(|_| conn.models().is_some());
                            match saved.map(|m| conn.select_model(m, HANDSHAKE_TIMEOUT)) {
                                Some(Err(e)) if !matches!(e, ClientError::UnknownModel { .. }) => {
                                    Err(e)
                                }
                                _ => Ok(id.clone()),
                            }
                        }),
                    None => conn
                        .new_session(&cwd, servers, HANDSHAKE_TIMEOUT)
                        .and_then(|id| {
                            if let Some(model) = &l.model {
                                conn.select_model(model, HANDSHAKE_TIMEOUT)?;
                            }
                            Ok(id)
                        }),
                }
            });
        let session_id = started.map_err(|e| spawn_error(with_stderr(&e.to_string(), &conn)))?;
        let pid = conn.pid();
        let model = conn
            .models()
            .and_then(|m| m.current.clone())
            .or_else(|| l.model.clone());
        let now = Instant::now();
        let seed = Seed::of(&conn.tracker);
        let view = Arc::new(Mutex::new(View {
            state: AgentState::Idle,
            state_seq: 0,
            done: false,
            pending: None,
            lines: seed.lines.clone(),
            dropped: seed.dropped,
            partial: seed.partial.clone(),
            status: PaneStatus::Running,
            last_activity: now,
            bytes: 0,
            facts: AcpFacts::default(),
        }));
        let (tx, rx) = channel();
        let waker = conn.waker();
        let driver = Driver {
            conn,
            cmds: rx,
            view: view.clone(),
            name: l.name,
            events: l.events,
            on_exit: l.on_exit,
            synced: seed.synced(),
            awaiting: None,
            retry: None,
            no_answer: false,
            gauge: Gauge::new(&l.cwd),
            changes: None,
            measured: 0,
        };
        let pane = Self {
            agent: l.agent,
            env_keys: l.env_keys,
            stopping: AtomicBool::new(false),
            argv: l.argv,
            cwd: l.cwd,
            sandbox: l.sandbox,
            idle_ttl: l.idle_ttl,
            meta: l.meta,
            started: now,
            pid,
            session_id,
            model,
            view,
            cmds: tx,
            waker,
        };
        Ok((pane, driver))
    }

    pub(crate) fn status(&self) -> PaneStatus {
        lock(&self.view).status
    }

    pub(crate) fn quiet_for(&self) -> Duration {
        lock(&self.view).last_activity.elapsed()
    }

    pub(crate) fn state(&self) -> AgentState {
        lock(&self.view).state
    }

    pub(crate) fn info(&self, name: &str) -> PaneInfo {
        let v = lock(&self.view);
        let process_sandbox = self.sandbox.as_ref().filter(|s| s.mode == Mode::Process);
        PaneInfo {
            meta: self.meta.clone(),
            name: name.to_string(),
            argv: self.argv.clone(),
            agent: self.agent.clone(),
            resumable: false,
            agent_session_id: Some(self.session_id.clone()),
            state_seq: v.state_seq,
            done: v.done,
            title: String::new(),
            state: Some(v.state),
            rule: Some(RULE.to_string()),
            pending: v.pending.as_ref().map(|p| p.dialog.clone()),
            pending_seq: v.pending.as_ref().map(|p| p.host_seq),
            cwd: self.cwd.clone(),
            sandbox: self
                .sandbox
                .as_ref()
                .map_or(Mode::None, |s| s.mode)
                .as_str(),
            sandbox_profile: process_sandbox.map_or("", |s| s.profile.as_str()),
            pid: Some(self.pid),
            status: v.status,
            rows: 0,
            cols: 0,
            bytes_seen: v.bytes,
            quiet_for: v.last_activity.elapsed(),
            age: self.started.elapsed(),
            acp: Some(v.facts.clone()),
        }
    }

    /// The transcript as lines (oldest first), the unfinished last line, and how many older lines
    /// were dropped.
    pub(crate) fn transcript(&self) -> (Vec<String>, String, u64) {
        let v = lock(&self.view);
        (
            v.lines.iter().cloned().collect(),
            v.partial.clone(),
            v.dropped,
        )
    }

    /// Sends a prompt. A turn already running keeps going: the prompt waits its turn, because an
    /// ACP agent cannot take a second prompt until the first ends. Refused at a dialog, as for a
    /// pty agent: the dialog is answered, not talked over.
    pub(crate) fn prompt(&self, name: &str, text: &str) -> Result<(), HostError> {
        if lock(&self.view).state == AgentState::Blocked {
            return Err(HostError::Blocked(name.to_string()));
        }
        self.command(name, |ack| Cmd::Prompt(text.to_string(), ack))
    }

    pub(crate) fn cancel(&self, name: &str) -> Result<(), HostError> {
        self.command(name, Cmd::Cancel)
    }

    /// Answers the open dialog `seq` with option `id` (numbered from 1), or declines it.
    pub(crate) fn answer(&self, name: &str, seq: u64, id: Option<u32>) -> Result<(), HostError> {
        let (wire_seq, choice) = {
            let v = lock(&self.view);
            let open = v
                .pending
                .as_ref()
                .ok_or_else(|| HostError::NoDialog(name.to_string()))?;
            if open.host_seq != seq {
                return Err(HostError::StaleDialog {
                    name: name.to_string(),
                    current: open.host_seq,
                });
            }
            let choice = match id {
                None => open.decline.clone(),
                Some(n) => {
                    let at = (n as usize).checked_sub(1);
                    let option = at.and_then(|i| open.option_ids.get(i));
                    Choice::Option(option.ok_or(HostError::NoSuchOption(n))?.clone())
                }
            };
            (open.wire_seq, choice)
        };
        match self.command(name, |ack| Cmd::Answer(wire_seq, choice, ack)) {
            // The dialog moved on between our read and the driver's turn: say which one is open now.
            // Still showing `seq` means another answer to it got there first, so it is not open.
            Err(HostError::Io(_)) => match lock(&self.view).pending.as_ref() {
                Some(open) if open.host_seq != seq => Err(HostError::StaleDialog {
                    name: name.to_string(),
                    current: open.host_seq,
                }),
                _ => Err(HostError::NoDialog(name.to_string())),
            },
            other => other,
        }
    }

    /// Stops the agent and everything it started. Returns at once; the driver finishes the job.
    pub(crate) fn kill(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.cmds.send(Cmd::Stop);
        self.waker.wake();
    }

    /// Asked to stop, though the process may not have ended yet.
    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    pub(crate) fn session_id(&self) -> &str {
        &self.session_id
    }

    fn command(
        &self,
        name: &str,
        make: impl FnOnce(Sender<Result<(), String>>) -> Cmd,
    ) -> Result<(), HostError> {
        if self.status() != PaneStatus::Running {
            return Err(HostError::Exited(name.to_string()));
        }
        let (ack, done) = channel();
        self.cmds
            .send(make(ack))
            .map_err(|_| HostError::Exited(name.to_string()))?;
        self.waker.wake();
        match done.recv_timeout(COMMAND_ACK_TIMEOUT) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(why)) => Err(HostError::Io(why)),
            Err(RecvTimeoutError::Timeout) => Err(HostError::Timeout(COMMAND_ACK_TIMEOUT)),
            Err(RecvTimeoutError::Disconnected) => Err(HostError::Exited(name.to_string())),
        }
    }
}

impl Drop for AcpPane {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The error with the stderr line that explains it: the last one that names a problem, else the
/// last line. Agents log plenty of unrelated lines after the one that matters.
fn with_stderr(error: &str, conn: &Connection) -> String {
    const PROBLEM_WORDS: [&str; 5] = ["error", "denied", "not permitted", "failed", "traceback"];
    let tail = conn.stderr_tail();
    let problem = tail
        .iter()
        .rev()
        .find(|l| PROBLEM_WORDS.iter().any(|w| l.to_lowercase().contains(w)))
        .or(tail.last());
    match problem {
        Some(line) => format!("{error} ({line})"),
        None => error.to_string(),
    }
}

/// What the driver last announced, so it announces changes and nothing else.
#[derive(Default)]
struct Synced {
    wire_seq: u64,
    lines: usize,
    dropped: u64,
    partial: usize,
}

/// What the tracker already holds when the handshake ends (a restored session's note), so the first
/// read sees it without waiting for the driver's first look.
struct Seed {
    lines: VecDeque<String>,
    dropped: u64,
    partial: String,
}

impl Seed {
    fn of(t: &hq_acp::Tracker) -> Self {
        Self {
            lines: t.lines().iter().cloned().collect(),
            dropped: t.dropped(),
            partial: t.partial().to_string(),
        }
    }

    fn synced(&self) -> Synced {
        Synced {
            wire_seq: 0,
            lines: self.lines.len(),
            dropped: self.dropped,
            partial: self.partial.len(),
        }
    }
}

struct Driver {
    conn: Connection,
    cmds: Receiver<Cmd>,
    view: Arc<Mutex<View>>,
    name: String,
    events: Arc<EventLog>,
    on_exit: ExitHook,
    synced: Synced,
    /// The prompt whose turn has not ended yet, and whether it is already the retry.
    awaiting: Option<Awaited>,
    /// A prompt to send again first because its turn ended with no answer.
    retry: Option<String>,
    /// The last turn ended with no answer even after the retry.
    no_answer: bool,
    /// Pictures of the folder, so a turn's changes come from git; none outside a repository.
    gauge: Option<Gauge>,
    /// What the last finished turn changed in the folder, until the next prompt goes out.
    changes: Option<TurnChanges>,
    /// The state number of the turn end already measured.
    measured: u64,
}

struct Awaited {
    text: String,
    retried: bool,
}

impl Driver {
    fn run(mut self) {
        if let Some(gauge) = self.gauge.as_mut() {
            gauge.start();
        }
        self.measured = self.conn.tracker.state_seq();
        let mut queue: VecDeque<String> = VecDeque::new();
        let mut synced = std::mem::take(&mut self.synced);
        let mut first = true;
        let code = loop {
            // What an agent sends is not ours: one that trips the reader ends this helper, and the
            // other helpers and terminals of the host go on.
            match hq_panics::catch(|| self.pass(&mut queue, &mut synced, &mut first)) {
                Ok(None) => {}
                Ok(Some(code)) => break code,
                Err(_) => break self.conn.kill_group() as u32,
            }
        };
        self.finish(code);
    }

    /// One look at the commands and at the agent. The exit code once this helper has ended.
    fn pass(
        &mut self,
        queue: &mut VecDeque<String>,
        synced: &mut Synced,
        first: &mut bool,
    ) -> Option<u32> {
        let Some(took) = self.take_commands(queue) else {
            return Some(self.stop());
        };
        // What a command changed, and the state the agent starts in, are shown before sleeping.
        let wait = match took || std::mem::take(first) {
            true => Duration::ZERO,
            false => IDLE_WAIT,
        };
        let Ok(heard) = self.conn.pump(wait) else {
            return Some(self.conn.kill_group() as u32);
        };
        self.check_answer();
        self.send_next_prompt(queue);
        self.sync(synced, heard);
        None
    }

    /// Runs the commands waiting and says whether there were any. `None` means stop.
    fn take_commands(&mut self, queue: &mut VecDeque<String>) -> Option<bool> {
        let mut took = false;
        loop {
            let cmd = self.cmds.try_recv();
            took |= cmd.is_ok();
            match cmd {
                Ok(Cmd::Prompt(text, ack)) if queue.len() >= MAX_QUEUED_PROMPTS => {
                    let _ = ack.send(Err("too many prompts are waiting for this agent".into()));
                    drop(text);
                }
                Ok(Cmd::Prompt(text, ack)) => {
                    let _ = ack.send(Ok(()));
                    queue.push_back(text);
                }
                Ok(Cmd::Answer(seq, choice, ack)) => {
                    let result = self.conn.answer(seq, &choice).map_err(|e| e.to_string());
                    let _ = ack.send(result);
                }
                Ok(Cmd::Cancel(ack)) => {
                    queue.clear();
                    let _ = ack.send(self.conn.cancel().map_err(|e| e.to_string()));
                }
                Ok(Cmd::Stop) => return None,
                Err(std::sync::mpsc::TryRecvError::Empty) => return Some(took),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return None,
            }
        }
    }

    fn send_next_prompt(&mut self, queue: &mut VecDeque<String>) {
        if self.conn.tracker.state() != WireState::Idle {
            return;
        }
        let (text, retried) = match self.retry.take() {
            Some(text) => (text, true),
            None => match queue.pop_front() {
                Some(text) => (text, false),
                None => return,
            },
        };
        match self.conn.prompt(&text) {
            Ok(_) => {
                self.awaiting = Some(Awaited { text, retried });
                self.no_answer = false;
                self.changes = None;
            }
            Err(e) => self
                .conn
                .tracker
                .record_failure(&format!("prompt not sent: {e}")),
        }
    }

    /// A turn that ends normally with no words and no edits is an agent that dropped the prompt
    /// (a login that lapsed, a context it could not fit). It is sent once more; a second empty
    /// turn is reported as having no answer instead of as a clean finish.
    fn check_answer(&mut self) {
        let t = &self.conn.tracker;
        if self.awaiting.is_none() || t.state() != WireState::Idle || t.end().is_none() {
            return;
        }
        let clean = matches!(
            t.end(),
            Some(TurnEnd::Stopped {
                reason: StopReason::EndTurn,
                ..
            })
        );
        let empty = clean && t.text().trim().is_empty() && t.touched().is_empty();
        let Some(asked) = self.awaiting.take() else {
            return;
        };
        if !empty {
            return;
        }
        if asked.retried {
            self.no_answer = true;
        } else {
            self.retry = Some(asked.text);
        }
    }

    /// When a turn has just ended, looks at the folder and keeps what it changed. It runs before
    /// the state change is announced, so whoever hears the turn ended also finds the record.
    fn measure_turn(&mut self) {
        let t = &self.conn.tracker;
        if t.state() != WireState::Idle || t.end().is_none() || t.state_seq() == self.measured {
            return;
        }
        self.measured = t.state_seq();
        let claimed: Vec<String> = t.touched().into_iter().collect();
        if let Some(gauge) = self.gauge.as_mut() {
            self.changes = gauge.finish(&claimed);
        }
    }

    fn sync(&mut self, synced: &mut Synced, heard: bool) {
        self.measure_turn();
        let t = &self.conn.tracker;
        let wire_seq = t.state_seq();
        let mut v = lock(&self.view);
        if heard {
            v.last_activity = Instant::now();
            v.facts = facts_of(t, &self.changes);
        }
        if wire_seq != synced.wire_seq {
            synced.wire_seq = wire_seq;
            v.facts = facts_of(t, &self.changes);
            let state = host_state(t.state());
            let open = t.pending().map(|p| (p.seq, open_dialog(&p.dialog)));
            let seq = match &open {
                Some(_) => self
                    .events
                    .push_dialog(&self.name, state, Some(RULE.into())),
                None => {
                    self.events
                        .push(&self.name, EventKind::State, Some(state), Some(RULE.into()))
                }
            };
            v.state = state;
            v.state_seq = seq;
            v.done = t.done();
            v.pending = open.map(|(wire_seq, (dialog, option_ids, decline))| OpenDialog {
                host_seq: seq,
                wire_seq,
                dialog: Arc::new(dialog),
                option_ids,
                decline,
            });
        }
        if self.no_answer {
            v.facts.stop_reason = Some(NO_ANSWER.to_string());
        }
        let (n, dropped, partial) = (t.lines().len(), t.dropped(), t.partial().len());
        if (n, dropped, partial) != (synced.lines, synced.dropped, synced.partial) {
            // Lines are numbered from the start of the session; only the ones not mirrored yet
            // are copied, and the mirror is trimmed to the tracker's window.
            let mirrored_total = synced.dropped + synced.lines as u64;
            let first_new = mirrored_total.saturating_sub(dropped) as usize;
            v.lines.extend(t.lines().iter().skip(first_new).cloned());
            while v.lines.len() > n {
                v.lines.pop_front();
            }
            *synced = Synced {
                wire_seq,
                lines: n,
                dropped,
                partial,
            };
            v.bytes += 1;
            v.partial = t.partial().to_string();
            v.dropped = dropped;
        }
    }

    /// Ends the process group: asks politely, then insists.
    fn stop(&mut self) -> u32 {
        self.conn.stop_group(STOP_GRACE) as u32
    }

    /// The process is gone: nothing it started outlives it, the state no longer claims it is
    /// working or at a dialog, and the exit is announced once.
    fn finish(&mut self, code: u32) {
        {
            let mut v = lock(&self.view);
            v.status = PaneStatus::Exited { code };
            v.state = AgentState::Unknown;
            v.pending = None;
        }
        (self.on_exit)();
    }
}

/// The MCP servers to hand the agent in its session: HQ's, when it was asked for and the agent
/// says it can reach an HTTP server. Otherwise none, rather than a server it would ignore.
fn mcp_servers(
    mcp: Option<&crate::host::McpEndpoint>,
    caps: &hq_acp::Capabilities,
) -> serde_json::Value {
    match mcp {
        Some(m) if caps.mcp_http => json!([{
            "type": "http",
            "name": MCP_SERVER_NAME,
            "url": m.url,
            "headers": [{ "name": "Authorization", "value": format!("Bearer {}", m.token) }],
        }]),
        _ => json!([]),
    }
}

fn facts_of(t: &hq_acp::Tracker, changes: &Option<TurnChanges>) -> AcpFacts {
    let (context_used, context_size) = t.context_use();
    let result = t
        .end()
        .is_some()
        .then(|| tail_chars(t.text(), RESULT_MAX_CHARS));
    let (stop_reason, turn_tokens, failure) = match t.end() {
        Some(TurnEnd::Stopped { reason, usage }) => (Some(stop_label(reason)), usage.total, None),
        Some(TurnEnd::Failed { kind, error }) => (
            Some(format!("failed: {}", error.message)),
            None,
            Some(failure_label(*kind)),
        ),
        None => (None, None, None),
    };
    AcpFacts {
        touched: t.touched().into_iter().collect(),
        stop_reason,
        turn_tokens,
        context_used,
        context_size,
        result: result.filter(|r| !r.is_empty()),
        failure,
        changes: changes.clone(),
        plan: plan_of(t.plan()),
    }
}

/// How far a plan has got. `now` is the step in progress, else the first one not done.
fn plan_of(steps: &[hq_acp::PlanStep]) -> Option<crate::PlanProgress> {
    use hq_acp::StepState;
    if steps.is_empty() {
        return None;
    }
    let done = steps.iter().filter(|s| s.state == StepState::Done).count();
    let now = steps
        .iter()
        .find(|s| s.state == StepState::Doing)
        .or_else(|| steps.iter().find(|s| s.state == StepState::Pending))
        .map(|s| s.text.clone());
    Some(crate::PlanProgress {
        done: done as u32,
        total: steps.len() as u32,
        now,
    })
}

fn failure_label(kind: FailureKind) -> String {
    match kind {
        FailureKind::Auth => "auth",
        FailureKind::Billing => "billing",
        FailureKind::Other => "other",
    }
    .to_string()
}

/// The last `max` characters of `text`.
fn tail_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(max)).collect()
}

fn stop_label(reason: &StopReason) -> String {
    match reason {
        StopReason::EndTurn => "turn done".into(),
        StopReason::Cancelled => "cancelled".into(),
        StopReason::MaxTokens => "out of tokens".into(),
        StopReason::Refusal => "refused".into(),
        StopReason::Other(s) => s.clone(),
    }
}

fn host_state(state: WireState) -> AgentState {
    match state {
        WireState::Idle => AgentState::Idle,
        WireState::Working => AgentState::Working,
        WireState::Blocked => AgentState::Blocked,
    }
}

/// The dialog the way the host shows every dialog, the ids of its options (numbered from 1 for
/// callers), and what declining it sends.
fn open_dialog(d: &hq_acp::Dialog) -> (Dialog, Vec<String>, Choice) {
    let kind = match d.tool {
        ToolKind::Edit => DialogKind::Edit,
        ToolKind::Execute => DialogKind::Command,
        ToolKind::Read => DialogKind::Path,
        ToolKind::Other => DialogKind::Other,
    };
    let options: Vec<DialogOption> = d
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| DialogOption {
            id: i as u32 + 1,
            label: o.label.clone(),
            remember: o.kind.remembers(),
            typed: false,
            selected: false,
        })
        .collect();
    let reject = d.options.iter().find(|o| o.kind == OptionKind::RejectOnce);
    let decline = reject.map_or(Choice::Cancelled, |o| Choice::Option(o.id.clone()));
    // A call through a gateway tool (`hq_call`) shows the tool it forwards to, where a command
    // or a path would be.
    let command = d
        .command
        .clone()
        .or_else(|| d.paths.first().cloned())
        .or_else(|| d.mcp_tool.as_ref().map(|t| format!("tool {t}")));
    let mut text = vec![d.title.clone()];
    text.extend(options.iter().map(|o| format!("{}. {}", o.id, o.label)));
    let dialog = Dialog {
        kind,
        question: Some(d.title.clone()).filter(|t| !t.is_empty()),
        command,
        options,
        text: text.join("\n"),
        truncated: false,
        command_cut: false,
        answer: AnswerMethod::Digit,
        decline: Vec::new(),
        cwd: None,
    };
    let ids = d.options.iter().map(|o| o.id.clone()).collect();
    (dialog, ids, decline)
}

#[cfg(test)]
mod plan_tests {
    use super::plan_of;
    use hq_acp::{PlanStep, StepState};

    fn step(text: &str, state: StepState) -> PlanStep {
        PlanStep {
            text: text.into(),
            state,
        }
    }

    #[test]
    fn no_plan_is_no_progress() {
        assert!(plan_of(&[]).is_none());
    }

    #[test]
    fn progress_counts_done_steps_and_names_the_one_in_progress() {
        let p = plan_of(&[
            step("a", StepState::Done),
            step("b", StepState::Doing),
            step("c", StepState::Pending),
        ])
        .unwrap();
        assert_eq!((p.done, p.total), (1, 3));
        assert_eq!(p.now.as_deref(), Some("b"));
    }

    #[test]
    fn with_none_started_now_is_the_first_pending_step_and_when_all_done_it_is_none() {
        let p = plan_of(&[step("a", StepState::Done), step("b", StepState::Pending)]).unwrap();
        assert_eq!(p.now.as_deref(), Some("b"));
        let all = plan_of(&[step("a", StepState::Done)]).unwrap();
        assert_eq!((all.done, all.total, all.now), (1, 1, None));
    }
}
