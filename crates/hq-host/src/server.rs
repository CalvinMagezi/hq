//! The control socket: a Unix socket in a private directory, JSON lines, one
//! thread per connection. A connection must say `hello` with the operator
//! token before anything else.

use crate::detect::AgentState;
use crate::error::HostError;
use crate::exe_stamp::ExeStamp;
use crate::host::{Host, McpEndpoint, PaneInfo, PaneStatus, SpawnSpec, Transport};
use crate::proto::{ErrorBody, MAX_LINE_BYTES, PROTOCOL_VERSION, Request, Response};
use crate::token;
use pane_token::confine_to_pane;
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::Cell;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod desk_arm;
mod pane_token;
mod params;
mod reload;
mod wait;
use params::*;

const SOCKET_FILE: &str = "host.sock";
/// The socket sandboxed agents get: pane tokens only, with its own connection
/// limits, so nothing an agent does can crowd out the operator on `host.sock`.
const AGENT_SOCKET_FILE: &str = "agent.sock";
const LOCK_FILE: &str = "host.lock";
const SOCKET_MODE: u32 = 0o600;
const DEFAULT_WAIT_TIMEOUT_MS: u64 = 30_000;
const DEFAULT_QUIET_MS: u64 = 1_000;
const DEFAULT_STABLE_MS: u64 = 300;
const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");
static BUILD_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static BUILD_SHA: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Names the build this host runs, such as `0.9.1-main.789`. The crate version alone says `0.9.1`
/// for every build of a release line, so an owner looking at `host_check` could not tell a host
/// started before a fix from one started after it. The `hq` binary calls this once when it serves.
pub fn set_build_version(version: &str) {
    if !version.trim().is_empty() {
        let _ = BUILD_VERSION.set(version.trim().to_string());
    }
}

/// The commit this host was built from. A version such as `0.9.1-main.789` is a release's name;
/// the commit is what tells two builds apart when a release is rebuilt.
pub fn set_build_sha(sha: &str) {
    if !sha.trim().is_empty() {
        let _ = BUILD_SHA.set(sha.trim().to_string());
    }
}

fn host_version() -> &'static str {
    BUILD_VERSION.get().map_or(CRATE_VERSION, String::as_str)
}

/// The build this process runs, as the update journal names builds.
pub fn running_build() -> crate::update::Build {
    crate::update::Build {
        version: host_version().to_string(),
        git_sha: BUILD_SHA.get().cloned().unwrap_or_default(),
    }
}
/// The longest a quiet host sleeps before it looks at its stop flag.
const ACCEPT_POLL: Duration = Duration::from_millis(250);
/// After an unexpected accept error (out of descriptors, say) wait before retrying.
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(200);
/// Most text one `agent.read` returns. JSON escaping can double newlines and
/// quotes, and the whole reply must stay under `MAX_LINE_BYTES`.
const MAX_READ_TEXT_BYTES: usize = 400 * 1024;

pub fn socket_path(dir: &Path) -> PathBuf {
    dir.join(SOCKET_FILE)
}

pub fn agent_socket_path(dir: &Path) -> PathBuf {
    dir.join(AGENT_SOCKET_FILE)
}

/// Bounds on what a client can tie up.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Connections served at once; one more is told `too_many_connections`.
    pub max_connections: usize,
    /// How long a connection may stay silent before `hello`.
    pub auth_timeout: Duration,
    /// Connections that have not said hello yet, at most. Agents can reach the
    /// socket, so they must not be able to fill every slot before the operator.
    pub max_unauthenticated: usize,
    /// Connections authenticated with a pane token, at most, and how long one
    /// may sit idle (a hook reports and leaves).
    pub max_pane_connections: usize,
    /// Connections the agent socket serves at once.
    pub max_agent_connections: usize,
    pub pane_idle_timeout: Duration,
    /// How long a reply may take to write before the connection is dropped.
    pub write_timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_connections: 64,
            auth_timeout: Duration::from_secs(5),
            max_unauthenticated: 16,
            max_pane_connections: 16,
            max_agent_connections: 32,
            pane_idle_timeout: Duration::from_secs(60),
            write_timeout: Duration::from_secs(10),
        }
    }
}

pub struct Server {
    listener: UnixListener,
    path: PathBuf,
    agent_listener: UnixListener,
    agent_path: PathBuf,
    host: Arc<Host>,
    token: String,
    stop: Arc<AtomicBool>,
    limits: Limits,
    exe: Option<ExeStamp>,
    updates: Option<Arc<crate::update::State>>,
    /// Why this host cannot update itself, when it cannot (said to HQ, not only on stderr).
    updates_off: Option<Arc<crate::update::Off>>,
    /// What HQ asked this machine to stay awake for, when this host honours such asks.
    awake: Option<Arc<crate::AwakeBook>>,
    restart: Arc<AtomicBool>,
    handoff: Arc<AtomicBool>,
    /// The file `host.reload` becomes; without it the method is refused.
    reload: Option<PathBuf>,
    /// A new build waiting to be confirmed: `serve` starts the clock on it.
    probation: bool,
    /// The highest hub term seen on an order (see `term_fence`).
    fence: Arc<hq_lease::TermFence>,
    /// Held for the life of the server: one host per directory. A handover keeps it.
    lock: File,
}

/// Lets another thread end `Server::serve`.
#[derive(Clone)]
pub struct StopHandle {
    stop: Arc<AtomicBool>,
    restart: Arc<AtomicBool>,
    handoff: Arc<AtomicBool>,
}

impl StopHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Ends `serve` and asks the caller to exit with [`crate::update::RESTART_EXIT_CODE`], so the
    /// service manager starts the host again (a new build, or the old one put back).
    pub fn restart(&self) {
        self.restart.store(true, Ordering::SeqCst);
        self.stop();
    }

    /// Ends `serve` with the terminals still running, for [`Server::with_reload`]'s file to take
    /// over (see [`crate::handoff`]).
    pub fn reload(&self) {
        self.handoff.store(true, Ordering::SeqCst);
        self.stop();
    }

    /// Whether `serve` ended because a restart was asked for.
    pub fn restart_requested(&self) -> bool {
        self.restart.load(Ordering::SeqCst)
    }
}

impl Server {
    pub fn bind(dir: &Path, host: Arc<Host>) -> std::io::Result<Self> {
        Self::bind_with_limits(dir, host, Limits::default())
    }

    /// Binds `<dir>/host.sock` (0600), creating the directory (0700) and the
    /// operator token if needed. Only one host can hold `<dir>/host.lock`, so a
    /// second one is refused, and a socket file found while holding the lock is
    /// stale and replaced.
    pub fn bind_with_limits(dir: &Path, host: Arc<Host>, limits: Limits) -> std::io::Result<Self> {
        let token = token::load_or_create(dir)?;
        let lock = take_lock(dir)?;
        Self::open(dir, host, limits, token, lock)
    }

    /// `bind` for an image that took over from an earlier one, which still holds the lock.
    pub fn bind_inherited(
        dir: &Path,
        host: Arc<Host>,
        inherited: &crate::handoff::Inherited,
    ) -> std::io::Result<Self> {
        let token = token::load_or_create(dir)?;
        let lock = inherited.lock.try_clone()?;
        Self::open(dir, host, Limits::default(), token, lock)
    }

    fn open(
        dir: &Path,
        host: Arc<Host>,
        limits: Limits,
        token: String,
        lock: File,
    ) -> std::io::Result<Self> {
        let path = socket_path(dir);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        host.set_run_dir(&std::path::absolute(dir)?);
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(SOCKET_MODE))?;
        listener.set_nonblocking(true)?;
        let agent_path = agent_socket_path(dir);
        let _ = std::fs::remove_file(&agent_path);
        let agent_listener = UnixListener::bind(&agent_path)?;
        std::fs::set_permissions(&agent_path, std::fs::Permissions::from_mode(SOCKET_MODE))?;
        agent_listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            path,
            agent_listener,
            agent_path,
            host,
            token,
            stop: Arc::new(AtomicBool::new(false)),
            limits,
            exe: ExeStamp::current(),
            updates: None,
            updates_off: None,
            awake: None,
            restart: Arc::new(AtomicBool::new(false)),
            probation: false,
            handoff: Arc::new(AtomicBool::new(false)),
            reload: None,
            fence: Arc::new(hq_lease::TermFence::open(
                dir.join(crate::term_fence::TERM_FILE),
            )?),
            lock,
        })
    }

    pub fn stop_handle(&self) -> StopHandle {
        StopHandle {
            stop: self.stop.clone(),
            restart: self.restart.clone(),
            handoff: self.handoff.clone(),
        }
    }

    /// Opens the Chrome bridge socket so the Agent HQ extension can connect and `browser.*` works.
    /// Only the machine's own `hq host serve` calls it, never the desktop app's terminal host: Chrome
    /// has one bridge, and it belongs to the host HQ asks. A failure is reported and the host carries
    /// on without it.
    pub fn with_chrome_bridge(self) -> Self {
        if let Err(e) = crate::browser::start() {
            eprintln!("hq host: Chrome bridge not started: {e}");
        }
        self
    }

    /// Lets HQ ask this host to update itself (`host.update_check`, `host.update_apply`,
    /// `host.update_confirm`). Without it those methods answer `update_unavailable`.
    /// `probation` is true when the build now running was just swapped in and is waiting for
    /// HQ's confirmation (see [`crate::update::on_boot`]).
    pub fn with_updates(mut self, support: crate::update::Support, probation: bool) -> Self {
        self.updates = Some(Arc::new(crate::update::State::new(support)));
        self.probation = probation;
        self
    }

    /// Records why this host cannot update itself, so `host.update_*` and `host.status` say why
    /// and what would fix it, instead of a bare refusal.
    pub fn with_updates_off(mut self, off: crate::update::Off) -> Self {
        self.updates_off = Some(Arc::new(off));
        self
    }

    /// Makes `host.hold_awake` count: HQ's asks to stay awake for a job go into `book`, which the
    /// host's assertion thread reads. Without it the method answers that it is not honoured.
    pub fn with_awake(mut self, book: Arc<crate::AwakeBook>) -> Self {
        self.awake = Some(book);
        self
    }

    /// Lets `host.reload` move the running terminals to `exe`, the file this host was started
    /// from. Only for a caller of [`Server::serve_until_replaced`].
    pub fn with_reload(mut self, exe: PathBuf) -> Self {
        self.reload = Some(exe);
        self
    }

    /// Accepts connections until stopped, then stops the agents.
    pub fn serve(self) {
        drop(self.serve_until_replaced());
    }

    /// `serve`, but when a restart or a reload was asked for the agents are still running and
    /// are the caller's to hand over (or to drop, which stops them).
    pub fn serve_until_replaced(self) -> Option<crate::handoff::Handover> {
        self.host.watch_states(self.stop.clone());
        if let Some(updates) = &self.updates {
            if self.probation {
                let handle = self.stop_handle();
                updates.watch(move || handle.restart());
            }
            updates.bring_along(&self.host);
        }
        let operator = Door::new(self.limits.max_connections, false);
        let agents = Door::new(self.limits.max_agent_connections, true);
        while !self.stop.load(Ordering::SeqCst) {
            let mut idle = true;
            for (listener, door) in [(&self.listener, &operator), (&self.agent_listener, &agents)] {
                match listener.accept() {
                    Ok((stream, _)) => {
                        idle = false;
                        self.admit(stream, door);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::Interrupted | std::io::ErrorKind::ConnectionAborted
                        ) => {}
                    Err(_) => std::thread::sleep(ACCEPT_ERROR_BACKOFF),
                }
            }
            if idle {
                wait::for_callers(&self.listener, &self.agent_listener, ACCEPT_POLL);
            }
        }
        crate::browser::stop();
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(&self.agent_path);
        if self.handoff.load(Ordering::SeqCst) || self.restart.load(Ordering::SeqCst) {
            let dir = self
                .path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            return Some(crate::handoff::Handover::new(self.host, self.lock, dir));
        }
        // Stopped on purpose: a guard left by an unconfirmed update must not start it again.
        if let Some(updates) = &self.updates {
            crate::update::stood_down(&updates.support.dir);
        }
        // Stop the agents but leave them listed for the next start.
        self.host.shutdown();
        None
    }

    fn admit(&self, stream: UnixStream, door: &Door) {
        let (open, counters) = (&door.open, &door.counters);
        // Some systems hand out sockets that inherit the listener's non-blocking mode.
        if stream.set_nonblocking(false).is_err() {
            return;
        }
        if open.fetch_add(1, Ordering::SeqCst) >= door.max_open {
            open.fetch_sub(1, Ordering::SeqCst);
            let mut stream = stream;
            let _ = stream.set_write_timeout(Some(self.limits.write_timeout));
            let _ = send(
                &mut stream,
                &Response::err(
                    Value::Null,
                    "too_many_connections",
                    "the host is serving as many connections as it allows",
                ),
            );
            return;
        }
        let Some(pending) = take(&counters.pending, self.limits.max_unauthenticated) else {
            open.fetch_sub(1, Ordering::SeqCst);
            return;
        };
        let conn = Conn {
            pane_only: door.pane_only,
            panes: counters.panes.clone(),
            host: self.host.clone(),
            token: self.token.clone(),
            stop: self.stop_handle(),
            limits: self.limits.clone(),
            exe: self.exe.clone(),
            updates: self.updates.clone(),
            updates_off: self.updates_off.clone(),
            awake: self.awake.clone(),
            fence: self.fence.clone(),
            stop_after_reply: Cell::new(false),
            reload: self.reload.clone(),
            reload_after_reply: Cell::new(false),
            restart_after_reply: Cell::new(false),
        };
        let slot = Slot(open.clone());
        // A failed spawn drops the closure, and with it the slot, so the count
        // stays right and the accept loop keeps running.
        let _ = std::thread::Builder::new().spawn(move || {
            let _slot = slot;
            // A panic while one request is answered ends that connection, not the host.
            hq_panics::guarded(|| conn.run(stream, pending));
        });
    }
}

/// One listener's connection accounting.
struct Door {
    open: Arc<AtomicUsize>,
    counters: Counters,
    max_open: usize,
    /// Only pane tokens are accepted here.
    pane_only: bool,
}

impl Door {
    fn new(max_open: usize, pane_only: bool) -> Self {
        Self {
            open: Arc::new(AtomicUsize::new(0)),
            counters: Counters::default(),
            max_open,
            pane_only,
        }
    }
}

/// Connections in each phase, shared by the accept loop and every connection.
#[derive(Default)]
struct Counters {
    pending: Arc<AtomicUsize>,
    panes: Arc<AtomicUsize>,
}

/// A slot in `counter` if fewer than `max` are taken.
fn take(counter: &Arc<AtomicUsize>, max: usize) -> Option<Slot> {
    if counter.fetch_add(1, Ordering::SeqCst) >= max {
        counter.fetch_sub(1, Ordering::SeqCst);
        return None;
    }
    Some(Slot(counter.clone()))
}

/// One of the host's connection slots, given back when this is dropped: when a
/// connection ends, panics, or never got a thread.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What a connection may do, decided by the token it said hello with.
#[derive(Clone)]
enum Scope {
    Operator,
    /// A pane's own hooks: report on that one agent, nothing else.
    Pane(String),
}

/// Seconds since 1970 by this machine's clock.
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

struct Conn {
    pane_only: bool,
    panes: Arc<AtomicUsize>,
    host: Arc<Host>,
    token: String,
    stop: StopHandle,
    limits: Limits,
    exe: Option<ExeStamp>,
    updates: Option<Arc<crate::update::State>>,
    updates_off: Option<Arc<crate::update::Off>>,
    awake: Option<Arc<crate::AwakeBook>>,
    fence: Arc<hq_lease::TermFence>,
    stop_after_reply: Cell<bool>,
    reload: Option<PathBuf>,
    reload_after_reply: Cell<bool>,
    restart_after_reply: Cell<bool>,
}

impl Conn {
    fn run(self, stream: UnixStream, pending: Slot) {
        let Ok(write_half) = stream.try_clone() else {
            return;
        };
        let mut writer = write_half;
        let _ = writer.set_write_timeout(Some(self.limits.write_timeout));
        let mut reader = BufReader::new(stream);
        let mut scope: Option<Scope> = None;
        let mut pending = Some(pending);
        let mut pane_slot: Option<Slot>;
        let started = Instant::now();
        loop {
            if scope.is_none() {
                // The whole wait for hello has one deadline, so a line every few
                // seconds cannot keep a connection open without authenticating.
                let left = self.limits.auth_timeout.saturating_sub(started.elapsed());
                if left.is_zero() {
                    return;
                }
                let _ = reader.get_ref().set_read_timeout(Some(left));
            }
            let mut line = Vec::new();
            let read = reader
                .by_ref()
                .take(MAX_LINE_BYTES as u64 + 1)
                .read_until(b'\n', &mut line);
            match read {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            if line.len() > MAX_LINE_BYTES {
                let _ = send(
                    &mut writer,
                    &Response::err(Value::Null, "line_too_long", "request line too long"),
                );
                return;
            }
            let parsed = match serde_json::from_slice::<Request>(&line) {
                // Attaching turns the connection into a stream, so it leaves this loop for good.
                Ok(req)
                    if req.method == "agent.attach" && matches!(scope, Some(Scope::Operator)) =>
                {
                    return self.attach(req, reader, writer);
                }
                other => other,
            };
            let response = match parsed {
                Ok(req) => self.dispatch(req, &mut scope),
                Err(e) => Response::err(Value::Null, "bad_request", e.to_string()),
            };
            if send(&mut writer, &response).is_err() {
                return;
            }
            if self.restart_after_reply.get() {
                self.stop.restart();
                return;
            }
            if self.stop_after_reply.get() {
                self.stop.stop();
                return;
            }
            if self.reload_after_reply.get() {
                self.stop.reload();
                return;
            }
            if let (Some(granted), true) = (scope.as_ref(), pending.is_some()) {
                pending = None;
                // Idle operator connections are normal; a pane's hooks report and leave.
                let idle = match granted {
                    Scope::Operator => None,
                    Scope::Pane(_) => {
                        pane_slot = take(&self.panes, self.limits.max_pane_connections);
                        if pane_slot.is_none() {
                            return;
                        }
                        Some(self.limits.pane_idle_timeout)
                    }
                };
                let _ = reader.get_ref().set_read_timeout(idle);
            }
        }
    }

    /// `agent.attach`: answers once, then serves a live view of the pane (see `attach.rs`).
    fn attach(&self, req: Request, reader: BufReader<UnixStream>, mut writer: UnixStream) {
        match crate::attach::open(&self.host, &req.params) {
            Ok(opened) => {
                let reply = Response::ok(req.id, opened.reply());
                if send(&mut writer, &reply).is_ok() {
                    opened.serve(reader, writer);
                }
            }
            Err(e) => {
                let _ = send(&mut writer, &Response::err(req.id, &e.code, e.message));
            }
        }
    }

    fn dispatch(&self, req: Request, scope: &mut Option<Scope>) -> Response {
        let id = req.id.clone();
        if req.method == "hello" {
            return match self.hello(&req.params) {
                Ok((granted, v)) => {
                    *scope = Some(granted);
                    Response::ok(id, v)
                }
                Err(e) => Response::err(id, &e.code, e.message),
            };
        }
        let Some(scope) = scope.as_ref() else {
            return Response::err(
                id,
                "unauthenticated",
                "say hello with the operator token first",
            );
        };
        let mut params = req.params;
        if let Scope::Pane(name) = scope
            && let Err(e) = confine_to_pane(name, &req.method, &mut params)
        {
            return Response::err(id, &e.code, e.message);
        }
        if matches!(scope, Scope::Operator)
            && let Err(e) = crate::term_fence::check(&self.fence, &req.method, &mut params)
        {
            return Response::err(id, &e.code, e.message);
        }
        match self.call(&req.method, params) {
            Ok(v) => Response::ok(id, v),
            Err(e) => Response::err(id, &e.code, e.message),
        }
    }

    fn hello(&self, params: &Value) -> Result<(Scope, Value), ErrorBody> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Hello {
            protocol_version: u32,
            token: String,
        }
        let hello: Hello = parse(params)?;
        let scope = if !self.pane_only && token::matches(&self.token, &hello.token) {
            Scope::Operator
        } else if let Some(name) = self.host.agent_for_token(&hello.token) {
            Scope::Pane(name)
        } else {
            return Err(body("unauthorized", "wrong token for this socket"));
        };
        if hello.protocol_version != PROTOCOL_VERSION {
            return Err(body(
                "protocol_mismatch",
                format!(
                    "host speaks protocol {PROTOCOL_VERSION}, client sent {}",
                    hello.protocol_version
                ),
            ));
        }
        let reply = json!({ "protocol_version": PROTOCOL_VERSION, "host_version": host_version() });
        Ok((scope, reply))
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, ErrorBody> {
        match method {
            "host.status" => {
                let agents = self.host.list();
                let count = |state| agents.iter().filter(|a| a.state == Some(state)).count();
                Ok(json!({
                    "protocol_version": PROTOCOL_VERSION,
                    "host_version": host_version(),
                    "pid": std::process::id(),
                    "agents": agents.len(),
                    "agents_working": count(AgentState::Working),
                    "agents_blocked": count(AgentState::Blocked),
                    "agents_unsandboxed": agents.iter().filter(|a| a.sandbox == "none").count(),
                    "binary_stale": self.exe.as_ref().is_some_and(ExeStamp::is_stale),
                    "load": crate::load::read(),
                    "lockdown": self.host.lockdown_status(),
                    "build_sha": running_build().git_sha,
                    "update": self.updates.as_ref().map(|u| u.status()),
                    "update_off": self.updates_off.as_ref().map(|o| o.report()),
                    // Can take a new build without stopping its terminals (`host.reload`).
                    "reload": self.reload.is_some(),
                    "awake": self.awake.as_ref().map(|a| a.report(unix_now())),
                }))
            }
            // Like a stop, the reply goes out first.
            "host.reload" => {
                let answer = reload::plan(self.reload.as_deref(), &self.host)?;
                self.reload_after_reply.set(true);
                Ok(answer)
            }
            // Typed readings of this machine (disk, power, heat, memory, network, uptime), run with
            // fixed argument lists and no caller text, so it needs no card.
            "host.facts" => {
                let agents = self.host.list();
                let working = agents
                    .iter()
                    .filter(|a| a.state == Some(AgentState::Working))
                    .count();
                let hq = hq_core::machine_facts::HqHost {
                    version: host_version().to_string(),
                    build_sha: running_build().git_sha,
                    agents: agents.len() as u32,
                    agents_working: working as u32,
                    service: self
                        .updates
                        .as_ref()
                        .map(|u| u.service_managed())
                        .or_else(|| self.updates_off.as_ref().map(|o| o.service_managed)),
                    updates_itself: Some(self.updates.is_some()),
                };
                serde_json::to_value(crate::facts::read(Some(hq)))
                    .map_err(|e| body("internal", format!("encoding facts: {e}")))
            }
            // Giving disk back, by id from a fixed list of places (`crate::clean`). A look measures;
            // a clean removes what a look listed and the host still finds finished.
            m if m.starts_with("host.clean_") => crate::clean::call(&self.host, m, &params),
            // HQ's own services, the processes HQ started, sleep and restart (`crate::ops`).
            m if m.starts_with("host.ops_") => {
                let busy = self.busy();
                let busy =
                    u32::try_from(busy.working + busy.blocked + busy.commands).unwrap_or(u32::MAX);
                let reload = self.reload.as_deref();
                crate::ops::call(&self.host, m, &params, busy, reload, &|| {
                    self.restart_after_reply.set(true)
                })
            }
            // The way back from a command that changed files (`crate::restore`).
            m if m.starts_with("host.restore_") => crate::restore::call(m, &params, || {
                self.host.lockdown_status().map(|l| l.reason.to_string())
            }),
            // HQ asks the machine to stay awake while a job it knows about is live. A lease:
            // it ends with the reason (`until`) or a few minutes after the last ask.
            "host.hold_awake" => {
                let until = params.get("until").and_then(Value::as_i64).unwrap_or(0);
                let reason = params
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let Some(book) = &self.awake else {
                    return Ok(json!({
                        "honoured": false,
                        "why": "this host is not set to stay awake for jobs (agent_host.hold_for_jobs)",
                    }));
                };
                let hold = book.hold(until, reason, unix_now());
                Ok(json!({ "honoured": true, "hold": hold, "lease_secs": crate::HOLD_LEASE_SECS }))
            }
            "host.update_check" => self.updates()?.check(self.busy()),
            "host.update_apply" => {
                let updates = self.updates()?;
                let host = self.host.clone();
                let handle = self.stop.clone();
                updates.apply(&params, move || busy_of(&host), move || handle.restart())
            }
            "host.update_confirm" => self.updates()?.confirm(&params),
            // Locking is open to every operator caller; there is deliberately no
            // method that unlocks.
            "host.lockdown" => {
                let reason = params
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                // A phone session is permission to act: a locked-down host holds none.
                crate::phone_adb::end_session();
                Ok(json!({ "lockdown": self.host.lockdown(reason, "operator") }))
            }
            // Paths as this machine sees them, for a grant decided by an HQ that runs elsewhere.
            "host.realpath" => {
                let paths: Vec<String> = params
                    .get("paths")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let resolved: Vec<String> = paths
                    .iter()
                    .take(MAX_REALPATHS)
                    .map(|p| hq_core::grants::canonical_lenient(p))
                    .collect();
                Ok(json!({ "home": hq_core::grants::home(), "resolved": resolved }))
            }
            "host.programs" => {
                let names: Vec<String> = params
                    .get("names")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                Ok(json!({ "found": crate::programs::installed(&names) }))
            }
            // Readings of each lane's remaining allowance, taken here because the agent's login
            // lives on this machine and never crosses the gate.
            "host.quota" => {
                let req: crate::quota::Request = parse(&params)?;
                Ok(json!({ "quotas": crate::quota::collect(&req) }))
            }
            "host.usage" => {
                let p: crate::usage::UsageRequest = parse(&params)?;
                let reply = crate::sandbox::home()
                    .map(|h| {
                        crate::usage::scan_deltas(
                            &h,
                            &p.cursors,
                            p.limit.unwrap_or(crate::usage::DEFAULT_USAGE_LIMIT),
                        )
                    })
                    .unwrap_or_default();
                serde_json::to_value(reply)
                    .map_err(|e| body("internal", format!("encoding usage reply: {e}")))
            }
            "host.workspace" => self.workspace_call(|root| Ok(crate::workspace::describe(root))),
            "host.dirs" => {
                let path = params.get("path").and_then(Value::as_str);
                self.workspace_call(|root| crate::workspace::list_dirs(root, path))
            }
            "host.mkdir" => {
                let parent = params.get("parent").and_then(Value::as_str);
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.workspace_call(|root| {
                    crate::workspace::make_dir(root, parent, name).map(|p| json!({ "path": p }))
                })
            }
            "worktree.add" => {
                let p: WorktreeAddParams = parse(&params)?;
                let base = match (p.branch, p.detached, p.from) {
                    (Some(name), None, from) => crate::worktree::Base::Branch { name, from },
                    (None, Some(r), None) => crate::worktree::Base::Detached(r),
                    (None, Some(_), Some(_)) => {
                        return Err(body(
                            "invalid_params",
                            "from goes with a branch; a detached checkout is already at its commit",
                        ));
                    }
                    _ => {
                        return Err(body(
                            "invalid_params",
                            "worktree.add takes a branch or a detached commit, not both",
                        ));
                    }
                };
                let root = self.workspace_root()?;
                let repo = std::path::Path::new(&p.repo);
                let wt = crate::worktree::add_with(&root, repo, &p.session, &base, !p.no_copy)
                    .map_err(|e| body(e.code(), e.message()))?;
                Ok(json!(wt))
            }
            "worktree.status" => {
                let p: WorktreeStatusParams = parse(&params)?;
                let root = self.workspace_root()?;
                let status = crate::worktree::status(
                    &root,
                    std::path::Path::new(&p.path),
                    p.against.as_deref(),
                )
                .map_err(|e| body(e.code(), e.message()))?;
                Ok(json!(status))
            }
            // A team's finished member branch, squashed onto its integration branch.
            "worktree.integrate" => {
                let p: WorktreeIntegrateParams = parse(&params)?;
                let root = self.workspace_root()?;
                let outcome =
                    crate::integrate::integrate(&root, std::path::Path::new(&p.path), &p.from)
                        .map_err(|e| body(e.code(), e.message()))?;
                Ok(json!(outcome))
            }
            "worktree.publish" => {
                let p: WorktreePublishParams = parse(&params)?;
                let root = self.workspace_root()?;
                let req = crate::publish::Request {
                    path: std::path::Path::new(&p.path),
                    branch: &p.branch,
                    title: &p.title,
                    body: &p.body,
                    repo_slug: p.repo_slug.as_deref(),
                    check_only: p.check_only,
                    max_files: p.max_files,
                    max_bytes: p.max_bytes,
                    replace: p.replace.as_deref(),
                    expect_head: p.expect_head.as_deref(),
                    expect_merge_base: p.expect_merge_base.as_deref(),
                    review: p.review,
                };
                let report = crate::publish::publish(&root, &req)
                    .map_err(|e| body(e.code(), e.message()))?;
                Ok(json!(report))
            }
            "pr.checks" => {
                let p: PrChecksParams = parse(&params)?;
                let root = self.workspace_root()?;
                let report = crate::merge::checks(&root, &p.repo, p.number)
                    .map_err(|e| body(e.code(), e.message()))?;
                Ok(json!(report))
            }
            // Runs one command the owner approved, with this computer's own logins. HQ's chat asks
            // for it only after the owner approved the exact command, folder and computer.
            "host.exec" => {
                let p: ExecParams = parse(&params)?;
                if let Some(lock) = self.host.lockdown_status() {
                    return Err(body(
                        "locked_down",
                        format!(
                            "this host is locked down ({}); nothing runs until it is unlocked there",
                            lock.reason
                        ),
                    ));
                }
                let req = crate::exec::Request {
                    argv: &p.argv,
                    cwd: &p.cwd,
                    timeout_secs: p.timeout_secs,
                };
                let report = match p.wall {
                    Some(wall) => self.host.run_walled(&req, wall),
                    None => crate::exec::run(&req),
                };
                Ok(json!(report.map_err(|e| body(e.code(), e.message()))?))
            }
            // Files the owner's chat moves to or from this computer (`owner_files`).
            "host.file_look" | "host.file_read" | "host.file_write" => {
                if let Some(lock) = self.host.lockdown_status() {
                    return Err(body(
                        "locked_down",
                        format!(
                            "this host is locked down ({}); no file is moved until it is unlocked there",
                            lock.reason
                        ),
                    ));
                }
                crate::owner_files::call(method, &params)
            }
            // A login or key in a file of the owner's, on its way to the Lockbox, and out of the
            // file once it is there.
            "host.credential_look"
            | "host.credential_take"
            | "host.credential_clean"
            | "host.credential_sweep"
            | "host.google_client_look"
            | "host.google_client_take" => {
                if let Some(lock) = self.host.lockdown_status() {
                    return Err(body(
                        "locked_down",
                        format!(
                            "this host is locked down ({}); nothing is read until it is unlocked there",
                            lock.reason
                        ),
                    ));
                }
                crate::credential_intake::call(method, &params)
            }
            // A shell for HQ's chat that stays open. `spawn` refuses it on a locked-down host.
            "host.terminal_open" => {
                let p: TerminalParams = parse(&params)?;
                let opened = crate::terminal::open(&self.host, &p.name, p.cwd.as_deref())
                    .map_err(host_err)?;
                Ok(json!(opened))
            }
            // Self-made tools the owner approved by digest, run in a sandbox (`tool_run`).
            "host.tool_run" | "host.tool_clear" => {
                crate::tool_run::call(&self.host, method, &params)
                    .map_err(|(code, message)| body(code, message))
            }
            // Zero-knowledge secret delivery: writes to a git-ignored env file and registers in the output redactor.
            "secret.deliver" => {
                if let Some(lock) = self.host.lockdown_status() {
                    return Err(body(
                        "locked_down",
                        format!(
                            "this host is locked down ({}); nothing runs until it is unlocked there",
                            lock.reason
                        ),
                    ));
                }
                let mut p: crate::secrets::DeliverRepoEnvRequest = parse(&params)?;
                let root = self.workspace_root()?;
                // A helper's secrets travel in its spawn environment, so a live one cannot take them.
                let running = p
                    .session_id
                    .as_deref()
                    .is_some_and(|s| self.host.list().iter().any(|a| a.name == s.trim()));
                if p.target_kind == crate::secret_targets::TARGET_HELPER_ENV && running {
                    return Err(body(
                        "helper_running",
                        "that helper session is already running; secrets reach it only when it starts",
                    ));
                }
                let outcome = crate::secret_targets::deliver(
                    &root,
                    &mut p,
                    crate::secrets::global_redactor(),
                )
                .map_err(|e| body(e.code, e.message))?;
                Ok(json!(outcome))
            }
            "pr.merge" => {
                let p: PrMergeParams = parse(&params)?;
                let root = self.workspace_root()?;
                let waive = hq_core::merge_check::parse_waivers(&p.waive)
                    .map_err(|e| body("refused", e))?;
                let req = crate::merge::Request {
                    repo: &p.repo,
                    number: p.number,
                    approved_sha: p.approved_sha.as_deref(),
                    credit: p.credit.as_deref(),
                    any_branch: p.any_branch,
                    approved_base: p.approved_base.as_deref(),
                    waive: &waive,
                };
                let report =
                    crate::merge::merge(&root, &req).map_err(|e| body(e.code(), e.message()))?;
                Ok(json!(report))
            }
            "worktree.remove" => {
                let p: WorktreeRemoveParams = parse(&params)?;
                let root = self.workspace_root()?;
                let removed = crate::worktree::remove(&root, std::path::Path::new(&p.path))
                    .map_err(|e| body(e.code(), e.message()))?;
                Ok(json!(removed))
            }
            // The reply goes out first; the connection loop stops the host after it.
            "host.stop" => {
                self.stop_after_reply.set(true);
                Ok(json!({}))
            }
            "events.poll" => self.poll_events(&params),
            m if m.starts_with("desktop.")
                || m.starts_with("e2e.")
                || m.starts_with("browser.")
                || m.starts_with("screen.") =>
            {
                self.desk_arm(m, &params)
            }
            // The owner's phone through adb (`phone_adb`). Ending a session is always allowed, even
            // on a locked-down host; nothing else is.
            m if m.starts_with("phone.") => {
                if m != "phone.stop"
                    && let Some(lock) = self.host.lockdown_status()
                {
                    crate::phone_adb::end_session();
                    return Err(body(
                        "locked_down",
                        format!(
                            "this host is locked down ({}); nothing runs until it is unlocked there",
                            lock.reason
                        ),
                    ));
                }
                crate::phone_adb::call(m, &params).map_err(|(code, message)| body(code, message))
            }
            m if m.starts_with("agent.") => self.agent_call(m, &params),
            other => Err(body("unknown_method", format!("no method {other:?}"))),
        }
    }

    fn updates(&self) -> Result<&Arc<crate::update::State>, ErrorBody> {
        let off = self.updates_off.as_deref();
        self.updates
            .as_ref()
            .ok_or_else(|| crate::update::unavailable(off))
    }

    fn busy(&self) -> crate::update::Busy {
        busy_of(&self.host)
    }

    /// Runs `f` against the workspace folder, creating it first. A bad path or name is the
    /// caller's mistake (`invalid`); anything else is the machine's (`workspace_unavailable`).
    fn workspace_root(&self) -> Result<std::path::PathBuf, ErrorBody> {
        crate::workspace::ensure_workspace().map_err(|e| {
            body(
                "workspace_unavailable",
                format!("cannot prepare the HQ folder: {e}"),
            )
        })
    }

    fn workspace_call(
        &self,
        f: impl FnOnce(&std::path::Path) -> std::io::Result<Value>,
    ) -> Result<Value, ErrorBody> {
        let root = self.workspace_root()?;
        f(&root).map_err(|e| match e.kind() {
            std::io::ErrorKind::InvalidInput | std::io::ErrorKind::NotFound => {
                body("invalid", e.to_string())
            }
            _ => body("workspace_unavailable", e.to_string()),
        })
    }

    fn poll_events(&self, params: &Value) -> Result<Value, ErrorBody> {
        let p: PollParams = parse(params)?;
        let log = self.host.events();
        let Some(after) = p.after else {
            return Ok(json!({ "events": [], "last_seq": log.last_seq(), "lost": false }));
        };
        let wait = Duration::from_millis(p.timeout_ms.unwrap_or(DEFAULT_POLL_MS).min(MAX_POLL_MS));
        let poll = log.poll(after, wait);
        let events: Vec<Value> = poll
            .events
            .iter()
            .map(|e| {
                json!({ "seq": e.seq, "name": e.name, "kind": e.kind.as_str(),
                        "state": e.state.map(AgentState::as_str), "rule": e.rule,
                        "pending_seq": e.pending_seq })
            })
            .collect();
        Ok(json!({ "events": events, "last_seq": poll.last_seq, "lost": poll.lost }))
    }

    fn agent_call(&self, method: &str, params: &Value) -> Result<Value, ErrorBody> {
        let host = &self.host;
        match method {
            "agent.spawn" => {
                let p: SpawnParams = parse(params)?;
                let mut spec = SpawnSpec::new(p.name, p.argv, p.cwd);
                spec.agent = p.agent;
                spec.resume_argv = p.resume_argv;
                spec.env = p.env.into_iter().collect();
                crate::secret_targets::apply_staged_env(&spec.name, &mut spec.env);
                spec.rows = p.rows.unwrap_or(spec.rows);
                spec.cols = p.cols.unwrap_or(spec.cols);
                spec.scrollback_rows = p.scrollback_rows.unwrap_or(spec.scrollback_rows);
                spec.sandbox = p.sandbox;
                spec.idle_ttl = p.idle_ttl_secs.map(Duration::from_secs);
                spec.transport = Transport::parse(p.transport.as_deref()).map_err(host_err)?;
                spec.model = p.model;
                spec.meta = crate::spawn_params::clean_meta(p.meta).map_err(host_err)?;
                spec.mcp = p.mcp.map(|m| McpEndpoint {
                    url: m.url,
                    token: m.token,
                });
                Ok(info_json(&host.spawn(spec).map_err(host_err)?))
            }
            "agent.egress" => {
                let p: Named = parse(params)?;
                let decisions: Vec<Value> = host
                    .egress_decisions(&p.name)
                    .iter()
                    .map(|d| json!({ "host": d.host, "port": d.port, "allowed": d.allowed, "reason": d.reason }))
                    .collect();
                Ok(json!({ "decisions": decisions }))
            }
            "agent.list" => {
                Ok(json!({ "agents": host.list().iter().map(info_json).collect::<Vec<_>>() }))
            }
            "agent.mcp_config" => {
                let p: McpConfigParams = parse(params)?;
                done(host.write_mcp_config(&p.name, &p.agent, &p.url, &p.token))
            }
            "agent.hook_flags" => {
                let p: HookFlagsParams = parse(params)?;
                if let Some(policy) = &p.policy {
                    // Only stored and handed back to `hq host policy-check`; never read here.
                    let ok = policy.is_object()
                        && serde_json::to_vec(policy).is_ok_and(|b| b.len() <= MAX_POLICY_BYTES);
                    if !ok {
                        return Err(body(
                            "invalid_params",
                            "agent.hook_flags policy must be a JSON object of at most 64 KiB",
                        ));
                    }
                }
                let flags = host.hook_flags_for(&p.name, &p.agent, p.policy.as_ref(), p.isolate);
                if p.isolate == Some(true) && !host.is_isolated(&p.name) {
                    return Err(body(
                        "isolation_failed",
                        "the host could not record that this agent runs without the owner's own MCP servers, so it must not start",
                    ));
                }
                Ok(json!({
                    "flags": flags,
                    "isolation": crate::isolation::level(&p.agent).as_str(),
                }))
            }
            "agent.set_detect" => {
                let p: SetDetectParams = parse(params)?;
                done(host.set_detect_as(&p.name, p.agent))
            }
            "agent.set_resume" => {
                let p: SetResumeParams = parse(params)?;
                done(host.set_resume(&p.name, p.argv))
            }
            "agent.report" => {
                let p: ReportParams = parse(params)?;
                let name = p
                    .name
                    .ok_or_else(|| body("invalid_params", "agent.report needs a name"))?;
                done(host.report(
                    &name,
                    &p.event,
                    p.notification_type.as_deref(),
                    p.session_id,
                ))
            }
            "agent.session_credentials" => {
                let p: CredentialsParams = parse(params)?;
                let name = p.name.ok_or_else(|| {
                    body("invalid_params", "agent.session_credentials needs a name")
                })?;
                match host.session_credentials(&name) {
                    Some((url, token)) => Ok(json!({ "url": url, "token": token })),
                    None => Err(body(
                        "not_found",
                        "HQ has not given this pane an identity yet",
                    )),
                }
            }
            "agent.awaiting" => {
                let list: Vec<Value> = host
                    .awaiting()
                    .iter()
                    .map(|a| {
                        json!({
                            "name": a.name, "agent": a.agent,
                            "cwd": a.cwd.to_string_lossy(), "env_keys": a.env_keys,
                        })
                    })
                    .collect();
                Ok(json!({ "agents": list }))
            }
            "agent.resume" => {
                let p: ResumeParams = parse(params)?;
                let env = p.env.into_iter().collect();
                let mcp = p.mcp.map(|m| McpEndpoint {
                    url: m.url,
                    token: m.token,
                });
                let resumed = host.resume_with(&p.name, env, mcp);
                Ok(info_json(&resumed.map_err(host_err)?))
            }
            "agent.get" => {
                let p: Named = parse(params)?;
                Ok(info_json(&host.info(&p.name).map_err(host_err)?))
            }
            "agent.pending" => {
                let p: Named = parse(params)?;
                let info = host.info(&p.name).map_err(host_err)?;
                Ok(json!({
                    "state": info.state.map(AgentState::as_str),
                    "rule": info.rule,
                    "pending_seq": info.pending_seq,
                    "pending": info.pending.as_deref().map(|d| dialog_json(d, true)),
                }))
            }
            "agent.head" => crate::files::serve_head(params, |n| host.info(n).map(|i| i.cwd)),
            "agent.files" => crate::files::serve(params, |n| host.info(n).map(|i| i.cwd)),
            "agent.image" => crate::files::serve_image(params, |n| host.info(n).map(|i| i.cwd)),
            "agent.answer" => {
                let p: AnswerParams = parse(params)?;
                let choice = match (p.option, p.decline) {
                    (Some(id), false) => Some(id),
                    (None, true) => None,
                    _ => {
                        return Err(body(
                            "invalid_params",
                            "agent.answer takes an option or decline: true, not both",
                        ));
                    }
                };
                let answered = host.answer(&p.name, p.seq, choice).map_err(host_err)?;
                Ok(json!({ "registered": answered.registered, "agent": info_json(&answered.info) }))
            }
            "agent.read" => {
                let p: ReadParams = parse(params)?;
                let text = host
                    .read(&p.name, p.source.into(), p.lines.unwrap_or(0))
                    .map_err(host_err)?;
                let text = crate::secrets::redact_delivered(&text);
                let (text, truncated) = tail_that_fits(text);
                Ok(json!({ "text": text, "truncated": truncated }))
            }
            "agent.read_since" => {
                let p: ReadSinceParams = parse(params)?;
                let max = p.lines.unwrap_or(DEFAULT_SINCE_LINES).min(MAX_SINCE_LINES);
                let read = host
                    .read_since(&p.name, p.cursor.as_deref(), max)
                    .map_err(host_err)?;
                // The reply must fit one line: drop the oldest new lines first, then screen rows.
                let (mut lines, mut skipped, mut screen) = (
                    crate::secrets::redact_lines(read.lines),
                    read.skipped,
                    crate::secrets::redact_lines(read.screen),
                );
                let size = |l: &[String], s: &[String]| {
                    l.iter().chain(s).map(|x| x.len() + 8).sum::<usize>()
                };
                while size(&lines, &screen) > MAX_READ_TEXT_BYTES && !lines.is_empty() {
                    lines.remove(0);
                    skipped += 1;
                }
                while size(&lines, &screen) > MAX_READ_TEXT_BYTES && !screen.is_empty() {
                    screen.remove(0);
                }
                Ok(json!({
                    "lines": lines, "skipped": skipped, "screen": screen,
                    "next": read.next, "reset": read.reset,
                }))
            }
            "agent.send_text" => {
                let p: TextParams = parse(params)?;
                done(host.send_text(&p.name, &p.text))
            }
            "agent.paste" => {
                let p: TextParams = parse(params)?;
                done(host.paste(&p.name, &p.text))
            }
            "agent.prompt" => {
                let p: TextParams = parse(params)?;
                host.prompt(&p.name, &p.text).map_err(host_err)?;
                // Tells the caller no Enter is to be pressed again: the prompt was delivered.
                Ok(json!({ "acp": host.is_acp(&p.name) }))
            }
            "agent.send_keys" => {
                let p: KeysParams = parse(params)?;
                done(host.send_keys(&p.name, &p.keys))
            }
            "agent.resize" => {
                let p: ResizeParams = parse(params)?;
                done(host.resize(&p.name, p.rows, p.cols))
            }
            "agent.wait" => self.wait(parse(params)?),
            "agent.kill" => {
                let p: Named = parse(params)?;
                done(host.kill(&p.name))
            }
            "agent.remove" => {
                let p: Named = parse(params)?;
                done(host.remove(&p.name))
            }
            other => Err(body("unknown_method", format!("no method {other:?}"))),
        }
    }

    fn wait(&self, p: WaitParams) -> Result<Value, ErrorBody> {
        let timeout = clamp_wait(p.timeout_ms);
        match p.until.as_str() {
            "exit" => {
                let code = self.host.wait_exit(&p.name, timeout).map_err(host_err)?;
                Ok(json!({ "exit_code": code }))
            }
            "quiet" => {
                let quiet = Duration::from_millis(p.quiet_ms.unwrap_or(DEFAULT_QUIET_MS));
                self.host
                    .wait_quiet(&p.name, quiet, timeout)
                    .map_err(host_err)?;
                Ok(info_json(&self.host.info(&p.name).map_err(host_err)?))
            }
            "state" => {
                if p.states.is_empty() {
                    return Err(body(
                        "invalid_params",
                        "until state needs a non-empty states list",
                    ));
                }
                let stable = Duration::from_millis(p.stable_ms.unwrap_or(DEFAULT_STABLE_MS));
                let info = self
                    .host
                    .wait_state(&p.name, &p.states, stable, timeout)
                    .map_err(host_err)?;
                Ok(info_json(&info))
            }
            other => Err(body(
                "invalid_params",
                format!("until must be exit, quiet or state, got {other:?}"),
            )),
        }
    }
}

/// The last part of `text` that fits in one reply, cut at a line start.
fn tail_that_fits(text: String) -> (String, bool) {
    if text.len() <= MAX_READ_TEXT_BYTES {
        return (text, false);
    }
    let mut start = text.len() - MAX_READ_TEXT_BYTES;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    if let Some(newline) = text[start..].find('\n') {
        start += newline + 1;
    }
    (text[start..].to_string(), true)
}

fn take_lock(dir: &Path) -> std::io::Result<File> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(SOCKET_MODE)
        .open(dir.join(LOCK_FILE))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(TryLockError::WouldBlock) => Err(std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            format!("a host is already serving {}", dir.display()),
        )),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Whether no host holds `dir` right now.
pub(crate) fn folder_is_free(dir: &Path) -> bool {
    take_lock(dir).is_ok()
}

/// What a restart would cut off: agents that are working or waiting, and plain commands.
/// Idle and finished agents are resumed afterwards and cost nothing.
pub(crate) fn busy_of(host: &Host) -> crate::update::Busy {
    let mut busy = crate::update::Busy::default();
    for pane in host.list() {
        if !matches!(pane.status, PaneStatus::Running) {
            continue;
        }
        match pane.state {
            Some(AgentState::Working) => busy.working += 1,
            Some(AgentState::Blocked) => busy.blocked += 1,
            Some(_) => {}
            None if pane.agent.is_none() => busy.commands += 1,
            None => {}
        }
    }
    busy
}

fn body(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

fn host_err(e: HostError) -> ErrorBody {
    body(e.code(), e.to_string())
}

fn done(result: Result<(), HostError>) -> Result<Value, ErrorBody> {
    result.map(|()| json!({})).map_err(host_err)
}

fn parse<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, ErrorBody> {
    serde_json::from_value(params.clone()).map_err(|e| body("invalid_params", e.to_string()))
}

fn send(w: &mut UnixStream, resp: &Response) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(resp).map_err(std::io::Error::other)?;
    if line.len() >= MAX_LINE_BYTES {
        // A client refuses a line this long and gives up on the connection, so
        // say what happened in a short reply instead.
        line = serde_json::to_vec(&Response::err(
            resp.id.clone(),
            "reply_too_large",
            "the reply is bigger than one protocol line; ask for less (a shorter read, one agent)",
        ))
        .map_err(std::io::Error::other)?;
    }
    line.push(b'\n');
    w.write_all(&line)
}

use crate::report::dialog_json;

fn info_json(i: &PaneInfo) -> Value {
    let (status, exit_code) = match i.status {
        PaneStatus::Running => ("running", None),
        PaneStatus::Exited { code } => ("exited", Some(code)),
    };
    json!({
        "name": i.name,
        "meta": i.meta,
        "argv": i.argv,
        "agent": i.agent,
        "resumable": i.resumable,
        "agent_session_id": i.agent_session_id,
        "state_seq": i.state_seq,
        "done": i.done,
        "title": i.title,
        "state": i.state.map(AgentState::as_str),
        "rule": i.rule,
        "pending": i.pending.as_deref().map(|d| dialog_json(d, false)),
        "pending_seq": i.pending_seq,
        "cwd": i.cwd.to_string_lossy(),
        "sandbox": i.sandbox,
        "sandbox_profile": i.sandbox_profile,
        "pid": i.pid,
        "status": status,
        "exit_code": exit_code,
        "rows": i.rows,
        "cols": i.cols,
        "bytes_seen": i.bytes_seen,
        "quiet_ms": i.quiet_for.as_millis() as u64,
        "age_ms": i.age.as_millis() as u64,
        "acp": i.acp.as_ref().map(|a| json!({
            "touched": a.touched,
            "stop_reason": a.stop_reason,
            "turn_tokens": a.turn_tokens,
            "context_used": a.context_used,
            "context_size": a.context_size,
            "result": a.result,
            "failure": a.failure,
            "changes": a.changes,
            "plan": a.plan,
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_or_removed_executable_makes_the_host_stale() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("hq");
        std::fs::write(&exe, "old build").unwrap();
        let stamp = ExeStamp::at(exe.clone()).unwrap();
        assert!(!stamp.is_stale());

        // An install replaces the file by renaming a new one over it.
        let new = dir.path().join("hq.new");
        std::fs::write(&new, "new build, different size").unwrap();
        std::fs::rename(&new, &exe).unwrap();
        assert!(stamp.is_stale());

        let fresh = ExeStamp::at(exe.clone()).unwrap();
        assert!(!fresh.is_stale());
        std::fs::remove_file(&exe).unwrap();
        assert!(fresh.is_stale());
    }

    #[test]
    fn a_wait_is_clamped_to_the_longest_the_host_allows() {
        assert_eq!(
            clamp_wait(Some(u64::MAX)),
            Duration::from_millis(MAX_WAIT_TIMEOUT_MS)
        );
        assert_eq!(clamp_wait(Some(1500)), Duration::from_millis(1500));
        assert_eq!(
            clamp_wait(None),
            Duration::from_millis(DEFAULT_WAIT_TIMEOUT_MS)
        );
    }

    #[test]
    fn a_connection_slot_comes_back_when_it_is_dropped_even_by_a_panic() {
        let open = Arc::new(AtomicUsize::new(0));
        open.fetch_add(1, Ordering::SeqCst);
        let slot = Slot(open.clone());
        let result = std::thread::spawn(move || {
            let _held = slot;
            panic!("a connection thread died");
        })
        .join();
        assert!(result.is_err());
        assert_eq!(
            open.load(Ordering::SeqCst),
            0,
            "a panicking connection must not leak its slot"
        );
    }

    #[test]
    fn a_reply_too_big_for_one_line_becomes_a_short_error() {
        let (mut a, b) = UnixStream::pair().unwrap();
        let huge = Response::ok(json!(7), json!({ "text": "x".repeat(MAX_LINE_BYTES + 10) }));
        let writer = std::thread::spawn(move || send(&mut a, &huge));
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(b), &mut line).unwrap();
        writer.join().unwrap().unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], 7);
        assert_eq!(reply["error"]["code"], "reply_too_large");
        assert!(line.len() < 1024);
    }
}
