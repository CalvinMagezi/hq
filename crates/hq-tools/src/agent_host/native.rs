use super::transport::Transport;
use super::{
    AgentHostError, AgentInfo, AgentStatus, AnswerOutcome, AwaitingAgent, ExecAsk, ExecOutcome,
    GitHead, Host, HostBackend, HostEvent, HostEvents, HostPicture, INVALID_KEYS_CODE,
    IntegrateOutcome, LaunchRequest, Launched, LogsSince, MergeAsk, MergeOutcome, PendingRead,
    PrChecks, PrChecksAsk, PromptOutcome, PublishAsk, PublishOutcome, QuotaAsk, UpdateOp,
    WorktreeBase, WorktreeInfo, WorktreeRemoved, WorktreeStatus, bad_reply, parse_quotas,
    validate_keys,
};
use hq_core::quota::LaneQuota;
use hq_host::{Client, ClientError};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod desk_terminals;
mod private_link;
mod reply;
mod start_params;
use reply::*;
use start_params::*;

const HOST_NAME: &str = "native";

/// Extra time `worktree.add` gets: a new worktree copies what `.worktreeinclude` names, and
/// where the disk cannot clone, a large `node_modules` is a plain copy that can take minutes.
const WORKTREE_COPY_MARGIN: Duration = Duration::from_secs(300);
/// How long a prompt may go without the agent reacting before Enter is retried.
const SUBMIT_CONFIRM: Duration = Duration::from_secs(10);
/// How long `submit` waits for the typed text to echo before it starts counting output.
const SUBMIT_ECHO_WITHIN: Duration = Duration::from_secs(2);
/// A state must hold this long before a wait reports it, so a flicker is ignored.
const STABLE_MS: u64 = 700;
/// The host's own deadline for `host.quota` is 15 s; this leaves room for a remote hop.
const QUOTA_CALL_TIMEOUT: Duration = Duration::from_secs(25);
/// A look asks the service manager and lists processes; stopping several waits on each in turn.
const OPS_TIMEOUT: Duration = Duration::from_secs(60);
/// A look measures for up to twelve seconds on the host before it answers.
const CLEAN_LOOK_TIMEOUT: Duration = Duration::from_secs(40);
/// Removing a large build folder can take minutes.
const CLEAN_APPLY_TIMEOUT: Duration = Duration::from_secs(900);
/// One piece of a file, also over a slow connection.
const FILE_PIECE_TIMEOUT: Duration = Duration::from_secs(60);
/// A picture of a big working tree, or an undo, reads and writes many files.
const RESTORE_TIMEOUT: Duration = Duration::from_secs(150);
/// Looking for a release is the host's own network round trips (pointer, then manifest).
const UPDATE_CHECK_TIMEOUT: Duration = Duration::from_secs(40);
/// How long `host.exec` lets a command run when the call does not say (the host's own default).
const EXEC_DEFAULT_SECS: u64 = 120;
/// Time on top of a command's own limit for the host to start it and answer.
const EXEC_SLACK: Duration = Duration::from_secs(20);
const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
/// One browser lane call: the host lets a lane take 60 s to answer.
const LANE_CALL_TIMEOUT: Duration = Duration::from_secs(70);
/// A little over the host's own 30 s wait for the extension to answer an acting browser command.
const BROWSER_CALL_TIMEOUT: Duration = Duration::from_secs(40);
/// A phone operation: the host's own limits add up to a few minutes for an install (three reads of
/// the phone, the file check, the install itself), and it answers when it is done or has failed.
/// A picture of a screen, or a list of clicks and keys, typing included.
const SCREEN_CALL_TIMEOUT: Duration = Duration::from_secs(45);
const PHONE_CALL_TIMEOUT: Duration = Duration::from_secs(300);
const PHONE_LOOK_TIMEOUT: Duration = Duration::from_secs(60);
const BROWSER_METHODS: [&str; 25] = [
    "browser.challenge",
    "browser.logins",
    "browser.describe",
    "browser.login_form",
    "browser.profiles",
    "browser.tabs",
    "browser.focus",
    "browser.open",
    "browser.close",
    "browser.look",
    "browser.changes",
    "browser.act",
    "browser.act_batch",
    "browser.screenshot",
    "browser.wait",
    "browser.lend",
    "browser.helper",
    "browser.console_errors",
    "browser.network_errors",
    "browser.grant",
    "browser.revoke",
    // The owner's stop-all. The `browser` tool's actions never name it (`browser::ACTIONS`).
    "browser.revoke_all",
    // Caption journals, read by the daemon's meeting pass. No tool action names them.
    "browser.meet_list",
    "browser.meet_read",
    "browser.meet_done",
];
const DEFAULT_LAUNCH_BOUND: Duration = Duration::from_secs(60);
/// Silence after the first output that counts as "finished drawing".
const DRAWN_QUIET_MS: u64 = 600;
const DRAWN_POLL: Duration = Duration::from_millis(100);
const SETTLED: [AgentStatus; 2] = [AgentStatus::Idle, AgentStatus::Blocked];
const REACTED: [AgentStatus; 2] = [AgentStatus::Working, AgentStatus::Blocked];
/// An answer replies once the dialog has gone, or after the host's few seconds of waiting for it.
const ANSWER_MARGIN: Duration = Duration::from_secs(10);

/// The built-in agent host, reached over its control socket. A pane's name is
/// its workspace id and its pane id, so every host-shaped call maps onto it.
#[derive(Debug, Clone)]
pub struct NativeBackend {
    link: Link,
    launch_bound: Duration,
    command_timeout: Duration,
    /// Sent with every `agent.spawn`; None leaves the host's own default (none).
    sandbox: Option<Value>,
    /// The strict plan and the folders that get it instead of `sandbox` (`strict_paths`).
    strict: Option<(Vec<String>, Value)>,
    /// The plans of a start the owner approved with the sandbox lifted: wide, then full. They win
    /// over `strict`.
    lift: Option<(Value, Value)>,
    /// Sent with every `agent.spawn`: the host stops an agent idle this long.
    idle_ttl_secs: Option<u64>,
    /// Set for the desktop app's own terminals on this host: its name (`<host>:desk`), and every
    /// call goes to the host as one `desktop.term`, which forwards it to the terminals' host.
    desk_name: Option<String>,
}

/// How HQ reaches the host.
#[derive(Debug, Clone)]
enum Link {
    /// The host's socket on this machine.
    Local(PathBuf),
    /// A host on another machine, through its `hq host gate` over ssh.
    Remote {
        name: String,
        transport: Transport,
        ssh_program: String,
    },
}

/// Where a setup command starts: a folder every machine has and no project lives in.
const SETUP_CWD: &str = "/tmp";

/// A test once started real agents on the developer's machine by leaving out a folder, so a
/// test binary never talks to a real host. The `hq` binary a test runs as a subprocess
/// (`CARGO_BIN_EXE_hq`) is not caught here.
fn is_test_binary() -> bool {
    hq_core::cargo_test::is_current_process()
}

/// The built-in host's directory when nothing overrides it.
fn real_host_dir() -> PathBuf {
    hq_core::config::HqConfig::hq_dir().join("run").join("host")
}

/// Whether `dir` is a host directory other than the machine's own. An agent in a host
/// pane inherits `HQ_HOST_DIR` naming the real one, so that variable proves nothing.
fn own_host_dir(dir: &Path, real: &Path) -> bool {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    canon(dir) != canon(real)
}

/// What a remote host runs for each request: the gate command pinned to the key.
pub const NATIVE_GATE_COMMAND: &str = "hq host gate";

impl NativeBackend {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self::with_link(Link::Local(dir.into()))
    }

    /// A host on another machine named `name`, reached with `ssh`. The remote
    /// side runs `gate_command` (normally pinned in `authorized_keys`).
    pub fn remote(
        name: &str,
        target: &str,
        port: Option<u16>,
        identity_file: Option<String>,
        gate_command: &str,
        mux_dir: Option<PathBuf>,
    ) -> Self {
        Self::remote_with_program(
            name,
            target,
            port,
            identity_file,
            gate_command,
            mux_dir,
            "ssh",
        )
    }

    /// Like `remote`, with the program that stands in for `ssh` (tests).
    pub fn remote_with_program(
        name: &str,
        target: &str,
        port: Option<u16>,
        identity_file: Option<String>,
        gate_command: &str,
        mux_dir: Option<PathBuf>,
        ssh_program: &str,
    ) -> Self {
        Self::with_link(Link::Remote {
            name: name.to_string(),
            transport: Transport::Ssh {
                target: target.to_string(),
                port,
                identity_file,
                gate_command: gate_command.to_string(),
                mux_dir,
                kex: None,
            },
            ssh_program: ssh_program.to_string(),
        })
    }

    /// A host on another machine reached through the signed TCP gate at `addr`, with this
    /// server's key for it at `key_path`.
    pub fn remote_tcp(name: &str, addr: std::net::SocketAddr, key_path: PathBuf) -> Self {
        Self::with_link(Link::Remote {
            name: name.to_string(),
            transport: Transport::Tcp { addr, key_path },
            ssh_program: "tcp".to_string(),
        })
    }

    fn with_link(link: Link) -> Self {
        Self {
            link,
            launch_bound: DEFAULT_LAUNCH_BOUND,
            command_timeout: DEFAULT_COMMAND_TIMEOUT,
            sandbox: None,
            strict: None,
            lift: None,
            idle_ttl_secs: None,
            desk_name: None,
        }
    }

    /// This host's view of the desktop app's own terminals, named `name`. Looking and typing work
    /// as on any host (`host_agents`, `host_read`, `host_send`); the host refuses what would start,
    /// stop or remove a terminal (`desk_term` in `hq-host`).
    pub fn into_desk(mut self, name: &str) -> Self {
        self.desk_name = Some(name.to_string());
        self
    }

    pub fn with_idle_ttl(mut self, secs: Option<u64>) -> Self {
        self.idle_ttl_secs = secs;
        self
    }

    /// The sandbox request sent with every launch (see `sandbox::plan`).
    pub fn with_sandbox(mut self, plan: Value) -> Self {
        self.sandbox = Some(plan);
        self
    }

    /// Launches whose working directory lies under `paths` get `plan` in place of the default one.
    pub fn with_strict_paths(mut self, paths: Vec<String>, plan: Value) -> Self {
        self.strict = Some((paths, plan));
        self
    }

    /// The plans an owner-approved start gets in place of every other, by how far it lifts.
    pub fn with_lift_plans(mut self, wide: Value, full: Value) -> Self {
        self.lift = Some((wide, full));
        self
    }

    /// The sandbox request for a launch in `cwd`. An approved unsandboxed start takes the
    /// unsandboxed plan whatever the default or `strict_paths` say.
    fn sandbox_for(&self, req: &LaunchRequest) -> Option<Value> {
        let (cwd, kind) = (req.cwd.as_str(), req.kind.as_str());
        let (force_strict, grants) = (req.strict, &req.grants);
        let plan = match (&self.lift, req.unsandboxed, &self.strict) {
            (Some((wide, _)), Some(super::Lift::Wide), _) => Some(wide.clone()),
            (Some((_, full)), Some(super::Lift::Full), _) => Some(full.clone()),
            (_, _, Some((paths, plan)))
                if force_strict || super::sandbox::is_strict_path(paths, cwd) =>
            {
                Some(plan.clone())
            }
            _ => self.sandbox.clone(),
        };
        // A verification reviewer only reads, so its folder is closed to it by the sandbox as
        // well as by its command policy, which an ACP agent never has to ask about.
        let read_only = req.policy.as_ref().is_some_and(|p| {
            p.get("name").and_then(Value::as_str) == Some(hq_core::command_policy::VERIFIER)
        });
        plan.map(|p| {
            let mut p = super::sandbox::extend_plan(p, grants, kind);
            if read_only && let Some(obj) = p.as_object_mut() {
                obj.insert("read_only_project".into(), Value::Bool(true));
            }
            // The session connection works whatever address this launch was given for it.
            match &req.mcp {
                Some(mcp) => super::sandbox::allow_endpoint(p, &mcp.url),
                None => p,
            }
        })
    }

    /// Whether this launch runs under the strict profile, which is also when the owner's own MCP
    /// servers and personal instructions are kept from the helper (`hq_host::isolation`).
    fn is_strict(&self, req: &LaunchRequest) -> bool {
        self.sandbox_for(req)
            .is_some_and(|plan| super::sandbox::is_strict(&plan))
    }

    pub fn with_launch_bound(mut self, bound: Duration) -> Self {
        self.launch_bound = bound;
        self
    }

    pub fn with_command_timeout(mut self, timeout: Duration) -> Self {
        self.command_timeout = timeout;
        self
    }

    /// The local socket directory; None for a remote host.
    pub fn dir(&self) -> Option<&Path> {
        match &self.link {
            Link::Local(dir) => Some(dir),
            Link::Remote { .. } => None,
        }
    }

    fn host_name(&self) -> &str {
        if let Some(name) = &self.desk_name {
            return name;
        }
        match &self.link {
            Link::Local(_) => HOST_NAME,
            Link::Remote { name, .. } => name,
        }
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, AgentHostError> {
        self.call_within(method, params, self.command_timeout)
    }

    fn call_within(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AgentHostError> {
        if is_test_binary() && self.is_real_host() {
            return Err(AgentHostError::Api {
                code: "test_isolation".into(),
                message: "this is a test and that host is a real machine's: give the test a host directory of its own or a scripted host".into(),
            });
        }
        if private_link::carries_a_login(method, &params) {
            return self.for_logins()?.send(method, params, timeout);
        }
        self.send(method, params, timeout)
    }

    fn send(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AgentHostError> {
        let (method, params) = if self.desk_name.is_some() {
            (
                "desktop.term",
                json!({ "method": method, "params": params }),
            )
        } else {
            (method, params)
        };
        let params = super::hub_term::stamp(method, params)?;
        let reply = match &self.link {
            Link::Local(dir) => {
                let mut client = Client::connect(dir).map_err(|e| self.error(e))?;
                client.set_timeout(Some(timeout));
                client.call(method, params).map_err(|e| self.error(e))
            }
            Link::Remote {
                name,
                transport,
                ssh_program,
            } => self.call_remote(transport, ssh_program, name, method, params, timeout),
        };
        match (&self.desk_name, reply) {
            (Some(name), Err(AgentHostError::Api { code, .. }))
                if code == "unknown_method" || code == "gate_denied" =>
            {
                Err(AgentHostError::Api {
                    code: "host_too_old".into(),
                    message: format!(
                        "the host on {} is older than looking into the desktop app's terminals; \
                         update it (host_update) and try again",
                        name.trim_end_matches(super::DESK_SUFFIX)
                    ),
                })
            }
            (_, reply) => reply,
        }
    }

    /// Whether this is the machine's own host or a remote reached with the real
    /// `ssh`, as opposed to a test's temporary directory or stand-in program.
    fn is_real_host(&self) -> bool {
        match &self.link {
            Link::Local(dir) => !own_host_dir(dir, &real_host_dir()),
            Link::Remote {
                transport: Transport::Tcp { addr, .. },
                ..
            } => !addr.ip().is_loopback(),
            Link::Remote { ssh_program, .. } => ssh_program == "ssh",
        }
    }

    /// One request through the remote gate: it prints `{"result": ...}` or
    /// `{"error": {...}}` on stdout, and exits 64 with a message on stderr when
    /// it refuses the request.
    fn call_remote(
        &self,
        transport: &Transport,
        ssh_program: &str,
        name: &str,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AgentHostError> {
        let args = vec![method.to_string(), params.to_string()];
        let out = transport.run_with_program(ssh_program, name, &args, timeout)?;
        let unreachable = |detail: String| AgentHostError::Unreachable {
            host: name.to_string(),
            detail,
        };
        if out.exit_code == hq_host::GATE_DENIED_EXIT {
            return Err(AgentHostError::Api {
                code: "gate_denied".into(),
                message: out.stderr.trim().to_string(),
            });
        }
        if out.exit_code != 0 {
            return Err(unreachable(format!(
                "gate exited {}: {}",
                out.exit_code,
                out.stderr.lines().next().unwrap_or_default()
            )));
        }
        let reply: Value = serde_json::from_str(out.stdout.trim())
            .map_err(|e| unreachable(format!("unreadable gate reply: {e}")))?;
        if let Some(error) = reply.get("error") {
            let text = |k: &str| error.get(k).and_then(Value::as_str).unwrap_or_default();
            return match text("code") {
                "unreachable" => Err(unreachable(text("message").to_string())),
                code => Err(AgentHostError::Api {
                    code: code.to_string(),
                    message: text("message").to_string(),
                }),
            };
        }
        reply
            .get("result")
            .cloned()
            .ok_or_else(|| unreachable("gate reply had no result".into()))
    }

    fn error(&self, e: ClientError) -> AgentHostError {
        match e {
            ClientError::Remote { code, message } => AgentHostError::Api { code, message },
            other => AgentHostError::Unreachable {
                host: self.host_name().into(),
                detail: other.to_string(),
            },
        }
    }

    /// Starts an agent over ACP. The host completes the handshake and opens the session before
    /// it answers, so a started agent is ready: there is no screen to wait for.
    fn launch_acp(&self, req: &LaunchRequest, argv: &[String]) -> Result<Launched, AgentHostError> {
        let params = acp_spawn_params(req, argv, &self.sandbox_for(req), self.idle_ttl_secs);
        let within = req.start_timeout + self.command_timeout;
        let first = self.call_within("agent.spawn", params.clone(), within);
        match first {
            Err(e) => match without_meta(&params, &e) {
                Some(plain) => self.call_within("agent.spawn", plain, within),
                None => Err(e),
            },
            ok => ok,
        }
        .map_err(|e| older_host_hint(e, self.name().to_string()))?;
        Ok(Launched {
            workspace_id: req.name.clone(),
            pane_id: req.name.clone(),
            agent: self.agent(&req.name)?,
            ready: true,
        })
    }

    /// The request with the agent's reporting hooks added, so the host hears
    /// its state and conversation id from the agent itself. The host writes the
    /// settings file on the machine the agent runs on.
    fn with_hooks(&self, req: &LaunchRequest) -> Result<LaunchRequest, AgentHostError> {
        let mut req = req.clone();
        if let Some(mcp) = &req.mcp
            && hq_host::supports_session_mcp(&req.kind)
            && let Err(e) = self.call(
                "agent.mcp_config",
                json!({ "name": req.name, "agent": req.kind, "url": mcp.url, "token": mcp.token }),
            )
        {
            tracing::warn!(agent = %req.name, error = %e, "could not write the MCP config");
        }
        // A strict helper is kept from the owner's own MCP servers; a lifted one is told it no
        // longer is (a resume after the owner approved a wider start).
        let isolate = match (self.is_strict(&req), req.unsandboxed.is_some()) {
            (true, _) => Some(true),
            (false, true) => Some(false),
            (false, false) => None,
        };
        let flags = self.hook_flags_checked(&req.name, &req.kind, req.policy.as_ref(), isolate)?;
        req.args.extend(flags.clone());
        if let Some(resume) = req.resume_args.as_mut() {
            resume.extend(flags);
        }
        Ok(req)
    }

    /// Empty for kinds the host cannot connect or hook, or when it cannot write the file.
    fn hook_flags(&self, name: &str, kind: &str) -> Vec<String> {
        self.hook_flags_with(name, kind, None)
    }

    /// `hook_flags`, handing the host the command policy to enforce when there is one. Without
    /// it the host keeps the policy it was given at launch, so a restart stays under it.
    fn hook_flags_with(&self, name: &str, kind: &str, policy: Option<&Value>) -> Vec<String> {
        self.hook_flags_checked(name, kind, policy, None)
            .unwrap_or_default()
    }

    /// `hook_flags_with`, saying whether the agent runs isolated (`Some(true)` for a strict
    /// helper). A kind the host can neither connect nor isolate has nothing to ask. An error is
    /// returned only when isolation was asked for and the host could not give it, which includes
    /// a host old enough not to know the question: a strict helper then must not start with the
    /// owner's own servers loaded, so the launch fails and says to update that host.
    fn hook_flags_checked(
        &self,
        name: &str,
        kind: &str,
        policy: Option<&Value>,
        isolate: Option<bool>,
    ) -> Result<Vec<String>, AgentHostError> {
        let wired = hq_host::supports_session_mcp(kind) || hq_host::isolation::has_flags(kind);
        if !wired {
            return Ok(Vec::new());
        }
        let mut params = json!({ "name": name, "agent": kind });
        if let Some(policy) = policy {
            params["policy"] = policy.clone();
        }
        // Only what is set is sent: a host that predates the field rejects the key.
        if let Some(on) = isolate {
            params["isolate"] = json!(on);
        }
        let reply = match self.call("agent.hook_flags", params) {
            Ok(v) => v,
            Err(e) if isolate == Some(true) => {
                return Err(isolation_error(kind, e));
            }
            Err(_) => return Ok(Vec::new()),
        };
        Ok(reply
            .get("flags")
            .cloned()
            .and_then(|f| serde_json::from_value(f).ok())
            .unwrap_or_default())
    }

    /// Whether the agent has drawn something and stopped for a moment. An empty
    /// screen reads as idle, so state alone cannot tell a CLI that is still
    /// starting from one that is ready (or waiting on a dialog).
    fn drawn(&self, name: &str, within: Duration) -> Result<bool, AgentHostError> {
        let deadline = Instant::now() + within;
        loop {
            let info = self.call("agent.get", json!({ "name": name }))?;
            let seen = info.get("bytes_seen").and_then(Value::as_u64).unwrap_or(0);
            let quiet = info.get("quiet_ms").and_then(Value::as_u64).unwrap_or(0);
            if seen > 0 && quiet >= DRAWN_QUIET_MS {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(DRAWN_POLL);
        }
    }

    /// Waits for typed text to land: the pane goes quiet, or the agent has already taken it. One
    /// that shows a spinner is never quiet, so waiting only for quiet would cost the whole bound
    /// on every message to a helper that starts at once.
    fn echoed(&self, name: &str) -> Result<(), AgentHostError> {
        let deadline = Instant::now() + SUBMIT_ECHO_WITHIN;
        while Instant::now() < deadline {
            let info = self.call("agent.get", json!({ "name": name }))?;
            let quiet = info.get("quiet_ms").and_then(Value::as_u64).unwrap_or(0);
            let took_it = parse_info(&info).is_some_and(|a| REACTED.contains(&a.status));
            if took_it || quiet >= DRAWN_QUIET_MS {
                break;
            }
            std::thread::sleep(DRAWN_POLL);
        }
        Ok(())
    }

    /// Bytes the pane has printed since it started.
    fn bytes_seen(&self, name: &str) -> Result<u64, AgentHostError> {
        let info = self.call("agent.get", json!({ "name": name }))?;
        Ok(info.get("bytes_seen").and_then(Value::as_u64).unwrap_or(0))
    }

    /// Waits for one of `until`; a wait that times out is an `Ok(None)`.
    fn wait_for(
        &self,
        target: &str,
        until: &[AgentStatus],
        timeout: Duration,
    ) -> Result<Option<AgentInfo>, AgentHostError> {
        let states: Vec<&str> = until.iter().map(status_name).collect();
        let params = json!({
            "name": target, "until": "state", "states": states,
            "stable_ms": STABLE_MS, "timeout_ms": timeout.as_millis() as u64,
        });
        match self.call_within("agent.wait", params, timeout + self.command_timeout) {
            Ok(v) => Ok(parse_info(&v)),
            Err(AgentHostError::Api { code, .. }) if code == "timeout" => Ok(None),
            Err(e) => Err(e),
        }
    }
}

impl NativeBackend {
    /// The sandbox a command pane starts under.
    fn command_sandbox(
        &self,
        run: &super::backend::CommandRun,
    ) -> Result<Option<Value>, AgentHostError> {
        if let Some(extra) = &run.confine {
            let Some((_, strict)) = &self.strict else {
                return Err(AgentHostError::Api {
                    code: "unsupported".into(),
                    message: format!("host '{}' has no strict sandbox to run in", self.name()),
                });
            };
            let mut plan = super::sandbox::extend_plan(strict.clone(), extra, "");
            plan["hide_credentials"] = json!(true);
            return Ok(Some(plan));
        }
        Ok(match &self.lift {
            Some((wide, _)) if run.logins => Some(wide.clone()),
            _ => self.sandbox.clone(),
        })
    }
}

impl HostBackend for NativeBackend {
    fn name(&self) -> &str {
        self.host_name()
    }
    fn checks_binaries(&self) -> bool {
        // HQ can only look at its own PATH. On a remote host a missing agent
        // binary shows up as the host's own `spawn_failed` error.
        matches!(self.link, Link::Local(_))
    }
    fn launch_bound(&self) -> Duration {
        self.launch_bound
    }

    fn version(&self) -> Result<String, AgentHostError> {
        let status = self.call("host.status", json!({}))?;
        Ok(status
            .get("host_version")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string())
    }

    fn takes_logins(&self) -> Result<(), AgentHostError> {
        self.for_logins().map(drop)
    }

    fn dir_exists(&self, path: &Path) -> Option<bool> {
        self.dir().map(|_| path.is_dir())
    }

    fn run_command(&self, run: &super::backend::CommandRun) -> Result<(), AgentHostError> {
        let env: serde_json::Map<String, Value> = run
            .env
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        let meta: serde_json::Map<String, Value> = run
            .meta
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        // No agent kind, so the host reads no state from it; the sandbox is the one every
        // agent on this host starts under. `meta` is left out when empty, for older hosts.
        let sandbox = self.command_sandbox(run)?;
        let mut params = json!({
            "name": run.name, "argv": run.argv,
            "cwd": run.cwd.as_deref().unwrap_or(SETUP_CWD), "agent": null,
            "env": env, "sandbox": sandbox,
        });
        if !meta.is_empty() {
            params["meta"] = Value::Object(meta);
        }
        let Some(life) = run.max_life else {
            return self.call("agent.spawn", params).map(|_| ());
        };
        params["max_life_secs"] = json!(life);
        match self.call("agent.spawn", params.clone()) {
            // An older host refuses a field it does not know. HQ still ends the command itself.
            Err(AgentHostError::Api { message, .. }) if message.contains("max_life_secs") => {
                if let Some(map) = params.as_object_mut() {
                    map.remove("max_life_secs");
                }
                self.call("agent.spawn", params).map(|_| ())
            }
            other => other.map(|_| ()),
        }
    }

    fn realpaths(&self, paths: &[String]) -> Option<super::backend::RealPaths> {
        // A host too old to know this method fails the call, which reads as "cannot say".
        let reply = self.call("host.realpath", json!({ "paths": paths })).ok()?;
        let found: super::backend::RealPaths = serde_json::from_value(reply).ok()?;
        (found.resolved.len() == paths.len()).then_some(found)
    }

    fn egress_decisions(&self, name: &str) -> Option<Vec<super::backend::EgressDecision>> {
        // A host too old to know this method fails the call, which reads as "cannot say".
        let reply = self.call("agent.egress", json!({ "name": name })).ok()?;
        serde_json::from_value(reply.get("decisions")?.clone()).ok()
    }

    fn installed_programs(&self, names: &[String]) -> Option<Vec<String>> {
        // A host too old to know this method fails the call, which reads as "cannot say".
        let reply = self.call("host.programs", json!({ "names": names })).ok()?;
        serde_json::from_value(reply.get("found")?.clone()).ok()
    }

    fn quota(&self, ask: &QuotaAsk) -> Result<Vec<LaneQuota>, AgentHostError> {
        let params = serde_json::to_value(ask).map_err(|e| bad_reply("host.quota", e))?;
        let reply = self.call_within("host.quota", params, QUOTA_CALL_TIMEOUT)?;
        parse_quotas(&reply)
    }

    fn usage_deltas(
        &self,
        cursors: &std::collections::BTreeMap<String, hq_host::UsageCursor>,
        limit: usize,
    ) -> Result<hq_host::UsageDeltasReply, AgentHostError> {
        let reply = self.call("host.usage", json!({ "cursors": cursors, "limit": limit }))?;
        serde_json::from_value(reply).map_err(|e| bad_reply("host.usage", e))
    }

    fn workspace(&self) -> Result<Value, AgentHostError> {
        self.call("host.workspace", json!({}))
    }

    fn desk(&self) -> Result<Value, AgentHostError> {
        self.call("desktop.look", json!({}))
    }

    fn facts(&self) -> Result<Value, AgentHostError> {
        self.call("host.facts", json!({}))
    }

    fn clean_look(&self) -> Result<Value, AgentHostError> {
        self.call_within("host.clean_look", json!({}), CLEAN_LOOK_TIMEOUT)
    }

    fn clean_apply(&self, ids: &[String]) -> Result<Value, AgentHostError> {
        self.call_within(
            "host.clean_apply",
            json!({ "ids": ids }),
            CLEAN_APPLY_TIMEOUT,
        )
    }

    fn ops_look(&self) -> Result<Value, AgentHostError> {
        self.call_within("host.ops_look", json!({}), OPS_TIMEOUT)
    }

    fn ops_apply(&self, op: &Value) -> Result<Value, AgentHostError> {
        self.call_within("host.ops_apply", op.clone(), OPS_TIMEOUT)
    }

    fn restore(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        // Only the four restore methods: this is not a way to call any other host method by name.
        if !matches!(
            method,
            "host.restore_begin" | "host.restore_seal" | "host.restore_undo" | "host.restore_list"
        ) {
            return Err(AgentHostError::Api {
                code: "unsupported".into(),
                message: format!("{method} is not a restore point method"),
            });
        }
        self.call_within(method, params.clone(), RESTORE_TIMEOUT)
    }

    fn desk_mod(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        // Only the mod methods: this is not a way to call any other host method by name.
        if !matches!(
            method,
            "desktop.mod_list"
                | "desktop.mod_put"
                | "desktop.mod_set"
                | "desktop.mod_undo"
                | "desktop.mod_remove"
        ) {
            return Err(AgentHostError::Api {
                code: "unsupported".into(),
                message: format!("{method} is not a desktop mod method"),
            });
        }
        self.call(method, params.clone())
    }

    fn phone(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        // Only the phone methods: this is not a way to call any other host method by name.
        if !matches!(
            method,
            "phone.status" | "phone.start" | "phone.stop" | "phone.run"
        ) {
            return Err(AgentHostError::Api {
                code: "unsupported".into(),
                message: format!("{method} is not a phone method"),
            });
        }
        let within = match method {
            "phone.start" | "phone.run" => PHONE_CALL_TIMEOUT,
            _ => PHONE_LOOK_TIMEOUT,
        };
        self.call_within(method, params.clone(), within)
    }

    fn screen(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        // Only the screen methods, and never through a desktop-terminal name.
        if self.desk_name.is_some()
            || !matches!(
                method,
                "screen.status"
                    | "screen.look"
                    | "screen.ui"
                    | "screen.act"
                    | "screen.app_look"
                    | "screen.app_ui"
                    | "screen.app_act"
                    | "screen.clipboard"
                    | "screen.unlock"
                    | "screen.phone_look"
                    | "screen.phone_ui"
                    | "screen.phone_act"
                    | "screen.phone_unlock"
                    | "screen.phone_pair"
                    | "screen.phone_restore"
                    | "screen.phone_keep_out"
            )
        {
            return Err(AgentHostError::Api {
                code: "unsupported".into(),
                message: format!("{method} is not something that host can do"),
            });
        }
        self.call_within(method, params.clone(), SCREEN_CALL_TIMEOUT)
    }

    fn browser(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        // Only the browser methods: this is not a way to call any other host method by name.
        if !BROWSER_METHODS.contains(&method) {
            return Err(AgentHostError::Api {
                code: "unsupported".into(),
                message: format!("{method} is not a browser method"),
            });
        }
        self.call_within(method, params.clone(), BROWSER_CALL_TIMEOUT)
    }

    fn lane(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        // Only the four lane methods: this is not a way to call any other host method by name.
        if !matches!(method, "e2e.open" | "e2e.call" | "e2e.close" | "e2e.list") {
            return Err(AgentHostError::Api {
                code: "unsupported".into(),
                message: format!("{method} is not a browser lane method"),
            });
        }
        // A page can be slow: the host gives a lane 60 s to answer, so wait a little longer.
        let within = if method == "e2e.list" {
            self.command_timeout
        } else {
            LANE_CALL_TIMEOUT
        };
        self.call_within(method, params.clone(), within)
    }

    fn lockdown(&self, reason: &str) -> Result<Value, AgentHostError> {
        let v = self.call("host.lockdown", json!({ "reason": reason }))?;
        Ok(v.get("lockdown").cloned().unwrap_or(Value::Null))
    }

    fn load(&self) -> Option<crate::agent_host::HostLoad> {
        let status = self.call("host.status", json!({})).ok()?;
        serde_json::from_value(status.get("load")?.clone()).ok()
    }

    fn binary_stale(&self) -> Option<bool> {
        let status = self.call("host.status", json!({})).ok()?;
        status.get("binary_stale").and_then(Value::as_bool)
    }

    fn update_call(&self, op: UpdateOp, params: &Value) -> Result<Value, AgentHostError> {
        let (method, within) = match op {
            UpdateOp::Check => ("host.update_check", UPDATE_CHECK_TIMEOUT),
            UpdateOp::Apply => ("host.update_apply", self.command_timeout),
            UpdateOp::Status => ("host.status", self.command_timeout),
            UpdateOp::Confirm => ("host.update_confirm", self.command_timeout),
        };
        self.call_within(method, params.clone(), within)
    }

    fn lockdown_status(&self) -> Result<Value, AgentHostError> {
        let status = self.call("host.status", json!({}))?;
        Ok(status.get("lockdown").cloned().unwrap_or(Value::Null))
    }

    fn hold_awake(&self, until: i64, reason: &str) -> Result<super::AwakeAnswer, AgentHostError> {
        let v = self.call(
            "host.hold_awake",
            json!({ "until": until, "reason": reason }),
        )?;
        Ok(super::AwakeAnswer {
            honoured: v.get("honoured").and_then(Value::as_bool).unwrap_or(false),
            why: v.get("why").and_then(Value::as_str).map(str::to_string),
        })
    }

    fn list_dirs(&self, path: Option<&str>) -> Result<Value, AgentHostError> {
        self.call("host.dirs", json!({ "path": path }))
    }

    fn make_dir(&self, parent: Option<&str>, name: &str) -> Result<Value, AgentHostError> {
        self.call("host.mkdir", json!({ "parent": parent, "name": name }))
    }

    fn agents(&self) -> Result<Vec<AgentInfo>, AgentHostError> {
        let list = self.call("agent.list", json!({}))?;
        let agents = list.get("agents").and_then(Value::as_array);
        Ok(agents
            .map(|a| a.iter().filter_map(parse_info).collect())
            .unwrap_or_default())
    }

    fn agent(&self, target: &str) -> Result<Option<AgentInfo>, AgentHostError> {
        match self.call("agent.get", json!({ "name": target })) {
            Ok(v) => Ok(parse_info(&v)),
            Err(AgentHostError::Api { code, .. }) if code == "agent_not_found" => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn launch(&self, req: &LaunchRequest) -> Result<Launched, AgentHostError> {
        if let Some(argv) = &req.acp_argv {
            return self.launch_acp(req, argv);
        }
        // First, so the restart command below carries the same hooks and isolation as the start.
        let req = &self.with_hooks(req)?;
        let env: serde_json::Map<String, Value> = req
            .env
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        let resume = req.resume_args.as_ref().map(|args| {
            std::iter::once(binary_for(&req.kind))
                .chain(args.clone())
                .collect::<Vec<_>>()
        });
        let mut params = json!({
            "name": req.name, "argv": argv_for(req), "cwd": req.cwd,
            "agent": req.kind, "resume_argv": resume, "env": env,
            "sandbox": self.sandbox_for(req),
            "idle_ttl_secs": self.idle_ttl_secs,
        });
        add_meta(&mut params, req);
        let spawned = match self.call("agent.spawn", params.clone()) {
            Err(e) => match without_meta(&params, &e) {
                Some(plain) => self.call("agent.spawn", plain)?,
                None => return Err(e),
            },
            Ok(spawned) => spawned,
        };
        // A kind without a rule file has no state to wait for, but it still needs a
        // drawn screen: a prompt typed before its interface is up is lost.
        let detected = spawned.get("state").is_some_and(|s| !s.is_null());
        let began = Instant::now();
        let ready = match detected {
            false => self.drawn(&req.name, req.start_timeout)?,
            true if !self.drawn(&req.name, req.start_timeout)? => false,
            true => match self.wait_for(
                &req.name,
                &SETTLED,
                req.start_timeout.saturating_sub(began.elapsed()),
            ) {
                Ok(Some(info)) => matches!(info.status, AgentStatus::Idle | AgentStatus::Done),
                Ok(None) => false,
                Err(e) => {
                    let _ = self.close_workspace(&req.name);
                    return Err(e);
                }
            },
        };
        Ok(Launched {
            workspace_id: req.name.clone(),
            pane_id: req.name.clone(),
            agent: self.agent(&req.name)?,
            ready,
        })
    }

    fn await_started(
        &self,
        name: &str,
        within: Duration,
    ) -> Result<Option<AgentInfo>, AgentHostError> {
        match self.wait_for(name, &SETTLED, within)? {
            Some(info) => Ok(Some(info)),
            None => self.agent(name),
        }
    }

    fn prompt(
        &self,
        target: &str,
        text: &str,
        wait: Option<Duration>,
    ) -> Result<PromptOutcome, AgentHostError> {
        self.call("agent.prompt", json!({ "name": target, "text": text }))?;
        let Some(limit) = wait else {
            return Ok(PromptOutcome::Submitted);
        };
        match self.wait_for(target, &SETTLED, limit)? {
            Some(info) => Ok(PromptOutcome::Settled(Box::new(info))),
            None => Ok(PromptOutcome::TimedOut(format!(
                "{target} did not settle within {}s",
                limit.as_secs()
            ))),
        }
    }

    fn submit(&self, target: &str, text: &str) -> Result<PromptOutcome, AgentHostError> {
        let reply = self.call("agent.prompt", json!({ "name": target, "text": text }))?;
        // Over the protocol the prompt is delivered, not typed: there is no echo to wait for and no
        // Enter to press again, and a turn that is queued behind another is still accepted.
        if reply.get("acp").and_then(Value::as_bool) == Some(true) {
            return Ok(PromptOutcome::Submitted);
        }
        // Let the echo of the typed text land, so only output after it counts as a reaction.
        self.echoed(target)?;
        let echoed = self.bytes_seen(target)?;
        if self.wait_for(target, &REACTED, SUBMIT_CONFIRM)?.is_some() {
            return Ok(PromptOutcome::Submitted);
        }
        // An agent HQ has no state rules for never reports working, so output after the echo
        // means it took the prompt; another Enter there can send it twice (Copilot does).
        if self.bytes_seen(target)? > echoed {
            return Ok(PromptOutcome::Stalled(format!(
                "{target} showed output but no working state within {}s",
                SUBMIT_CONFIRM.as_secs()
            )));
        }
        // A still screen: the agent was not listening yet and swallowed the Enter.
        self.send_keys(target, &["enter".to_string()])?;
        Ok(PromptOutcome::Resubmitted)
    }

    fn send_keys(&self, target: &str, keys: &[String]) -> Result<(), AgentHostError> {
        validate_keys(keys).map_err(|message| AgentHostError::Api {
            code: INVALID_KEYS_CODE.to_string(),
            message,
        })?;
        self.call("agent.send_keys", json!({ "name": target, "keys": keys }))
            .map(|_| ())
    }

    fn send_text(&self, pane_id: &str, text: &str) -> Result<(), AgentHostError> {
        self.call("agent.send_text", json!({ "name": pane_id, "text": text }))
            .map(|_| ())
    }

    fn read(&self, target: &str, lines: usize) -> Result<String, AgentHostError> {
        self.read_sourced(target, lines).map(|(text, _)| text)
    }

    fn read_sourced(
        &self,
        target: &str,
        lines: usize,
    ) -> Result<(String, &'static str), AgentHostError> {
        let v = self.call(
            "agent.read",
            json!({ "name": target, "source": "recent_unwrapped", "lines": lines }),
        )?;
        let text = v.get("text").and_then(Value::as_str).unwrap_or_default();
        Ok((text.to_string(), "recent-unwrapped"))
    }

    fn read_styled(&self, target: &str, lines: usize) -> Result<String, AgentHostError> {
        let v = self.call(
            "agent.read",
            json!({ "name": target, "source": "styled", "lines": lines }),
        )?;
        Ok(v.get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string())
    }

    fn wait(
        &self,
        target: &str,
        until: &[AgentStatus],
        timeout: Duration,
    ) -> Result<AgentInfo, AgentHostError> {
        self.wait_for(target, until, timeout)?
            .ok_or_else(|| AgentHostError::Api {
                code: "timeout".into(),
                message: format!(
                    "{target} did not reach the state within {}s",
                    timeout.as_secs()
                ),
            })
    }

    fn read_since(
        &self,
        target: &str,
        cursor: Option<&str>,
        lines: usize,
    ) -> Result<LogsSince, AgentHostError> {
        let v = self.call(
            "agent.read_since",
            json!({ "name": target, "cursor": cursor, "lines": lines }),
        )?;
        let strings = |k: &str| -> Vec<String> {
            v.get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|l| l.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        Ok(LogsSince {
            lines: strings("lines"),
            skipped: v.get("skipped").and_then(Value::as_u64).unwrap_or(0) as usize,
            screen: strings("screen"),
            next: v
                .get("next")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            reset: v.get("reset").and_then(Value::as_bool).unwrap_or(false),
        })
    }

    fn close_workspace(&self, workspace_id: &str) -> Result<(), AgentHostError> {
        match self.call("agent.remove", json!({ "name": workspace_id })) {
            Err(AgentHostError::Api { code, .. }) if code == "agent_not_found" => Ok(()),
            other => other.map(|_| ()),
        }
    }

    fn shell_pid(&self, pane_id: &str) -> Option<u32> {
        let v = self.call("agent.get", json!({ "name": pane_id })).ok()?;
        v.get("pid")?.as_u64().map(|p| p as u32)
    }

    fn accepts_mcp(&self) -> bool {
        true
    }

    fn poll_events(
        &self,
        after: Option<u64>,
        wait: Duration,
    ) -> Result<HostEvents, AgentHostError> {
        let params = json!({ "after": after, "timeout_ms": wait.as_millis() as u64 });
        let v = self.call_within("events.poll", params, wait + self.command_timeout)?;
        let text = |e: &Value, k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
        let events = v.get("events").and_then(Value::as_array);
        Ok(HostEvents {
            events: events
                .map(|list| {
                    list.iter()
                        .filter_map(|e| {
                            Some(HostEvent {
                                seq: e.get("seq")?.as_u64()?,
                                name: text(e, "name")?,
                                kind: text(e, "kind")?,
                                state: text(e, "state"),
                                rule: text(e, "rule"),
                                pending_seq: e.get("pending_seq").and_then(Value::as_u64),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            last_seq: v.get("last_seq").and_then(Value::as_u64).unwrap_or(0),
            lost: v.get("lost").and_then(Value::as_bool).unwrap_or(false),
        })
    }

    fn pending(&self, target: &str) -> Result<Option<PendingRead>, AgentHostError> {
        let v = self.call("agent.pending", json!({ "name": target }))?;
        Ok(super::parse_pending(&v))
    }

    fn answer(
        &self,
        target: &str,
        seq: u64,
        option: Option<u32>,
    ) -> Result<AnswerOutcome, AgentHostError> {
        let params = match option {
            Some(id) => json!({ "name": target, "seq": seq, "option": id }),
            None => json!({ "name": target, "seq": seq, "decline": true }),
        };
        // The host waits a few seconds for the dialog to go away before it replies.
        let v = self.call_within("agent.answer", params, self.command_timeout + ANSWER_MARGIN)?;
        Ok(AnswerOutcome {
            registered: v
                .get("registered")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            agent: v.get("agent").and_then(parse_info),
        })
    }

    fn update_resume(
        &self,
        name: &str,
        kind: &str,
        args: Vec<String>,
    ) -> Result<(), AgentHostError> {
        let mut argv = vec![binary_for(kind)];
        argv.extend(args);
        argv.extend(self.hook_flags(name, kind));
        self.call("agent.set_resume", json!({ "name": name, "argv": argv }))
            .map(|_| ())
    }

    fn worktree_add(
        &self,
        repo: &str,
        session: &str,
        base: &WorktreeBase,
    ) -> Result<WorktreeInfo, AgentHostError> {
        self.worktree_add_with(repo, session, base, true)
    }

    fn worktree_add_with(
        &self,
        repo: &str,
        session: &str,
        base: &WorktreeBase,
        copy_ignored: bool,
    ) -> Result<WorktreeInfo, AgentHostError> {
        let mut params = json!({ "repo": repo, "session": session });
        if !copy_ignored {
            params["no_copy"] = json!(true);
        }
        match base {
            WorktreeBase::Branch { name, from } => {
                params["branch"] = json!(name);
                if let Some(from) = from {
                    params["from"] = json!(from);
                }
            }
            WorktreeBase::Detached(r) => params["detached"] = json!(r),
        }
        let v = self.call_within(
            "worktree.add",
            params,
            self.command_timeout + WORKTREE_COPY_MARGIN,
        )?;
        serde_json::from_value(v).map_err(|e| bad_reply("worktree.add", e))
    }

    fn worktree_remove(&self, path: &str) -> Result<WorktreeRemoved, AgentHostError> {
        let v = self.call("worktree.remove", json!({ "path": path }))?;
        serde_json::from_value(v).map_err(|e| bad_reply("worktree.remove", e))
    }

    fn worktree_status(
        &self,
        path: &str,
        against: Option<&str>,
    ) -> Result<WorktreeStatus, AgentHostError> {
        let mut params = json!({ "path": path });
        if let Some(against) = against {
            params["against"] = json!(against);
        }
        let v = self.call("worktree.status", params)?;
        serde_json::from_value(v).map_err(|e| bad_reply("worktree.status", e))
    }

    fn worktree_integrate(
        &self,
        path: &str,
        from: &str,
    ) -> Result<IntegrateOutcome, AgentHostError> {
        let v = self.call("worktree.integrate", json!({ "path": path, "from": from }))?;
        serde_json::from_value(v).map_err(|e| bad_reply("worktree.integrate", e))
    }

    fn worktree_publish(&self, ask: &PublishAsk) -> Result<PublishOutcome, AgentHostError> {
        let params = serde_json::to_value(ask).map_err(|e| bad_reply("worktree.publish", e))?;
        // A push and a pull request go over the network, so they get the launch bound.
        let v = self.call_within("worktree.publish", params, self.launch_bound)?;
        serde_json::from_value(v).map_err(|e| bad_reply("worktree.publish", e))
    }

    fn pr_checks(&self, ask: &PrChecksAsk) -> Result<PrChecks, AgentHostError> {
        let params = serde_json::to_value(ask).map_err(|e| bad_reply("pr.checks", e))?;
        let v = self.call_within("pr.checks", params, self.launch_bound)?;
        serde_json::from_value(v).map_err(|e| bad_reply("pr.checks", e))
    }

    fn pr_merge(&self, ask: &MergeAsk) -> Result<MergeOutcome, AgentHostError> {
        let params = serde_json::to_value(ask).map_err(|e| bad_reply("pr.merge", e))?;
        let v = self.call_within("pr.merge", params, self.launch_bound)?;
        serde_json::from_value(v).map_err(|e| bad_reply("pr.merge", e))
    }

    fn exec(&self, ask: &ExecAsk) -> Result<ExecOutcome, AgentHostError> {
        let params = serde_json::to_value(ask).map_err(|e| bad_reply("host.exec", e))?;
        // The command may run as long as it was allowed to, plus the time to start and to answer.
        let within = Duration::from_secs(ask.timeout_secs.unwrap_or(EXEC_DEFAULT_SECS).min(600))
            + EXEC_SLACK;
        let v = match self.call_within("host.exec", params, within) {
            // A host from before the wall runs the command as it always did, until it is updated.
            // A sealed one is not run without its wall: nobody has said yes to it.
            Err(e)
                if e.unknown_field() == Some("wall")
                    && !matches!(
                        ask.wall,
                        Some(super::ExecWall::Sealed | super::ExecWall::Project)
                    ) =>
            {
                let plain = ExecAsk {
                    wall: None,
                    ..ask.clone()
                };
                let params = serde_json::to_value(plain).map_err(|e| bad_reply("host.exec", e))?;
                self.call_within("host.exec", params, within)?
            }
            other => other?,
        };
        serde_json::from_value(v).map_err(|e| bad_reply("host.exec", e))
    }

    fn terminal_open(&self, name: &str, cwd: Option<&str>) -> Result<String, AgentHostError> {
        let v = self.call("host.terminal_open", json!({ "name": name, "cwd": cwd }))?;
        Ok(v["cwd"].as_str().unwrap_or_default().to_string())
    }

    fn paste_enter(&self, target: &str, text: &str) -> Result<(), AgentHostError> {
        self.paste_then_enter(target, text)
    }

    fn desk_open(
        &self,
        name: &str,
        cwd: Option<&str>,
        check: bool,
    ) -> Result<String, AgentHostError> {
        self.open_desk_terminal(name, cwd, check)
    }

    fn credential(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        // Only these: this is not a way to call any other host method by name.
        if !matches!(
            method,
            "host.credential_look"
                | "host.credential_take"
                | "host.credential_clean"
                | "host.credential_sweep"
                | "host.google_client_look"
                | "host.google_client_take"
        ) {
            return Err(AgentHostError::Api {
                code: "unsupported".into(),
                message: format!("{method} is not a credential method"),
            });
        }
        self.call_within(method, params.clone(), FILE_PIECE_TIMEOUT)
    }

    fn owner_file(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        // Only the three file methods: this is not a way to call any other host method by name.
        if !matches!(
            method,
            "host.file_look" | "host.file_read" | "host.file_write"
        ) {
            return Err(AgentHostError::Api {
                code: "unsupported".into(),
                message: format!("{method} is not a file method"),
            });
        }
        self.call_within(method, params.clone(), FILE_PIECE_TIMEOUT)
    }

    fn tool_run(&self, ask: &super::ToolRunAsk) -> Result<ExecOutcome, AgentHostError> {
        let params = serde_json::to_value(ask).map_err(|e| bad_reply("host.tool_run", e))?;
        let within = Duration::from_secs(ask.timeout_secs.unwrap_or(EXEC_DEFAULT_SECS).min(120))
            + EXEC_SLACK;
        let v = self.call_within("host.tool_run", params, within)?;
        serde_json::from_value(v).map_err(|e| bad_reply("host.tool_run", e))
    }

    fn tool_clear(&self, name: &str) -> Result<(), AgentHostError> {
        self.call("host.tool_clear", json!({ "name": name }))
            .map(|_| ())
    }

    fn deliver_secrets(
        &self,
        ask: &super::SecretDeliverAsk,
    ) -> Result<super::SecretDeliverOutcome, AgentHostError> {
        let params = serde_json::to_value(ask).map_err(|e| bad_reply("secret.deliver", e))?;
        let v = self.call("secret.deliver", params)?;
        serde_json::from_value(v).map_err(|e| bad_reply("secret.deliver", e))
    }

    fn head(&self, target: &str) -> Result<Option<GitHead>, AgentHostError> {
        let v = self.call("agent.head", json!({ "name": target }))?;
        serde_json::from_value(v.get("head").cloned().unwrap_or(Value::Null))
            .map_err(|e| bad_reply("agent.head", e))
    }

    fn files(
        &self,
        target: &str,
        paths: &[String],
    ) -> Result<Vec<hq_host::FileFact>, AgentHostError> {
        let v = self.call("agent.files", json!({ "name": target, "paths": paths }))?;
        serde_json::from_value(v.get("files").cloned().unwrap_or(Value::Null))
            .map_err(|e| bad_reply("agent.files", e))
    }

    fn image(&self, target: &str, path: &str) -> Result<HostPicture, AgentHostError> {
        use base64::Engine as _;
        let v = self.call("agent.image", json!({ "name": target, "path": path }))?;
        let mime = v
            .get("mime")
            .and_then(Value::as_str)
            .ok_or_else(|| bad_reply("agent.image", "no type"))?
            .to_string();
        let data = v
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| bad_reply("agent.image", "no data"))?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| bad_reply("agent.image", e))?;
        Ok(HostPicture { mime, bytes })
    }

    fn awaiting(&self) -> Result<Vec<AwaitingAgent>, AgentHostError> {
        let v = self.call("agent.awaiting", json!({}))?;
        let list = v.get("agents").and_then(Value::as_array);
        Ok(list
            .map(|a| a.iter().filter_map(parse_awaiting).collect())
            .unwrap_or_default())
    }

    fn resume_awaiting(
        &self,
        name: &str,
        env: Vec<(String, String)>,
        mcp: Option<crate::agent_host::McpAccess>,
    ) -> Result<(), AgentHostError> {
        let env: serde_json::Map<String, Value> = env
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        let mut params = json!({ "name": name, "env": env });
        if let Some(m) = mcp {
            params["mcp"] = json!({ "url": m.url, "token": m.token });
        }
        self.call("agent.resume", params).map(|_| ())
    }

    fn with_launch_bound_dyn(&self, bound: Duration) -> Host {
        Arc::new(Self {
            launch_bound: bound,
            ..self.clone()
        })
    }
    fn with_command_timeout_dyn(&self, timeout: Duration) -> Host {
        Arc::new(Self {
            command_timeout: timeout,
            ..self.clone()
        })
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn every_browser_method_the_hub_can_send_passes_the_hosts_gate() {
        // A method the gate does not list is refused before the host sees it, so acting or even
        // reading on another computer would fail with `gate_denied`.
        for method in super::BROWSER_METHODS {
            let request = serde_json::to_string(&[method, "{}"]).unwrap();
            assert!(
                hq_host::gate_parse_request(&request).is_ok(),
                "{method} is not on the host gate's allow list"
            );
        }
    }

    #[test]
    fn a_host_that_predates_isolation_is_named_and_the_launch_says_to_update_it() {
        let old = AgentHostError::Api {
            code: "invalid_params".into(),
            message: "unknown field `isolate`, expected one of `name`, `agent`, `policy`".into(),
        };
        let AgentHostError::Api { code, message } = isolation_error("claude", old) else {
            panic!("an Api error");
        };
        assert_eq!(code, "isolation_failed");
        assert!(
            message.contains("host_update") && message.contains("was not started"),
            "{message}"
        );
        let other = AgentHostError::Api {
            code: "isolation_failed".into(),
            message: "no run directory".into(),
        };
        let AgentHostError::Api { message, .. } = isolation_error("codex", other) else {
            panic!("an Api error");
        };
        assert!(message.contains("'codex'") && !message.contains("host_update"));
    }

    use super::*;

    #[test]
    fn a_test_cannot_talk_to_the_machines_own_host_or_a_remote_one() {
        assert!(is_test_binary());
        let own = NativeBackend::new(real_host_dir());
        let remote = NativeBackend::remote(
            "laptop",
            "me@100.64.0.1",
            None,
            None,
            NATIVE_GATE_COMMAND,
            None,
        );
        for host in [own, remote] {
            let err = host.version().unwrap_err().to_string();
            assert!(err.contains("this is a test"), "{err}");
        }
    }

    #[test]
    fn only_a_host_directory_other_than_the_real_one_counts_as_the_tests_own() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        assert!(!own_host_dir(&real, &real));
        assert!(!own_host_dir(&real.join("."), &real));
        assert!(own_host_dir(&tmp.path().join("mine"), &real));
    }

    #[test]
    fn a_starters_note_goes_with_the_spawn_only_when_there_is_one() {
        let mut r = req("claude", None);
        let mut params = json!({"name": "x"});
        add_meta(&mut params, &r);
        assert!(params.get("meta").is_none());
        r.meta = vec![("spawned_by_kind".into(), "ask".into())];
        add_meta(&mut params, &r);
        assert_eq!(params["meta"]["spawned_by_kind"], "ask");
    }

    #[test]
    fn a_host_that_refuses_the_note_gets_the_spawn_again_without_it() {
        let params = json!({"name": "x", "meta": {"purpose": "p"}});
        let refused = AgentHostError::Api {
            code: "invalid_params".into(),
            message: "unknown field".into(),
        };
        let plain = without_meta(&params, &refused).unwrap();
        assert!(plain.get("meta").is_none());
        assert_eq!(plain["name"], "x");
        let other = AgentHostError::Api {
            code: "name_taken".into(),
            message: "x".into(),
        };
        assert!(without_meta(&params, &other).is_none());
        assert!(without_meta(&json!({"name": "x"}), &refused).is_none());
    }

    fn req(kind: &str, command: Option<&str>) -> LaunchRequest {
        LaunchRequest {
            name: "a".into(),
            kind: kind.into(),
            cwd: "/tmp".into(),
            label: String::new(),
            env: vec![],
            args: vec!["--flag".into(), "two words".into()],
            command: command.map(str::to_string),
            resume_args: None,
            mcp: None,
            start_timeout: Duration::from_secs(1),
            policy: None,
            acp_argv: None,
            acp_model: None,
            strict: false,
            unsandboxed: None,
            grants: Default::default(),
            meta: Vec::new(),
        }
    }

    #[test]
    fn a_verification_reviewer_gets_its_folder_read_only_and_no_one_else_does() {
        use serde_json::json;
        let backend = NativeBackend::new(std::env::temp_dir())
            .with_sandbox(json!({ "mode": "process", "profile": "open" }));
        let under = |name: Option<&str>| {
            let mut r = req("claude", None);
            r.policy = name.map(|n| json!({ "name": n }));
            backend.sandbox_for(&r).unwrap()
        };
        let verifier = under(Some(hq_core::command_policy::VERIFIER));
        assert_eq!(verifier["read_only_project"], true);
        for other in [None, Some("reviewer"), Some("builder")] {
            assert!(under(other).get("read_only_project").is_none(), "{other:?}");
        }
    }

    #[test]
    fn a_confined_command_is_strict_with_logins_hidden_whatever_the_host_allows() {
        use crate::agent_host::CommandRun;
        use serde_json::json;
        let confined = CommandRun {
            logins: true,
            confine: Some(hq_core::grants::SandboxDelta {
                allow: vec![("registry.example.com".into(), 443)],
                ..Default::default()
            }),
            ..Default::default()
        };
        let backend = NativeBackend::new(std::env::temp_dir())
            .with_sandbox(json!({ "mode": "none" }))
            .with_strict_paths(
                Vec::new(),
                json!({ "mode": "process", "profile": "strict", "hide_credentials": false }),
            )
            .with_lift_plans(json!({ "profile": "open" }), json!({ "mode": "none" }));
        let plan = backend.command_sandbox(&confined).unwrap().unwrap();
        assert_eq!(plan["mode"], "process");
        assert_eq!(plan["profile"], "strict");
        assert_eq!(plan["hide_credentials"], true);
        assert!(plan["allow"].to_string().contains("registry.example.com"));
        // No strict plan, no run: never the host's ordinary one instead.
        let bare = NativeBackend::new(std::env::temp_dir()).with_sandbox(json!({ "mode": "none" }));
        assert!(bare.command_sandbox(&confined).is_err());
    }

    #[test]
    fn an_approved_lift_picks_its_plan_over_strict_and_default_and_nothing_else_does() {
        use serde_json::json;
        let backend = NativeBackend::new(std::env::temp_dir())
            .with_sandbox(json!({ "profile": "open" }))
            .with_strict_paths(vec!["/work/*".into()], json!({ "profile": "strict" }))
            .with_lift_plans(
                json!({ "profile": "open", "hide_credentials": false }),
                json!({ "mode": "none" }),
            );
        let at = |cwd: &str, strict: bool, lift: Option<crate::agent_host::Lift>| {
            let mut r = req("claude", None);
            r.cwd = cwd.into();
            r.strict = strict;
            r.unsandboxed = lift;
            backend.sandbox_for(&r).unwrap()
        };
        use crate::agent_host::Lift;
        assert_eq!(at("/tmp/a", false, None)["profile"], "open");
        assert_eq!(at("/work/a", false, None)["profile"], "strict");
        assert_eq!(at("/tmp/a", true, None)["profile"], "strict");
        // The approval beats a narrowed session and a strict folder, and only for this level.
        for strict in [false, true] {
            let wide = at("/work/a", strict, Some(Lift::Wide));
            assert_eq!(wide["hide_credentials"], false);
            assert_eq!(wide["profile"], "open");
            assert_eq!(
                at("/work/a", strict, Some(Lift::Full)),
                json!({ "mode": "none" })
            );
        }
    }

    #[test]
    fn an_acp_spawn_names_the_transport_and_drops_the_terminal_options() {
        let argv = vec!["opencode".to_string(), "acp".to_string()];
        let p = acp_spawn_params(&req("opencode", None), &argv, &None, Some(60));
        assert_eq!(p["transport"], "acp");
        assert_eq!(p["argv"], json!(["opencode", "acp"]));
        assert_eq!(p["agent"], "opencode");
        assert!(p.get("resume_argv").is_none() && p.get("rows").is_none());
        assert_eq!(p["idle_ttl_secs"], 60);
        assert!(p.get("mcp").is_none() && p.get("model").is_none());
        let mut with_model = req("opencode", None);
        with_model.acp_model = Some("m".into());
        let p = acp_spawn_params(&with_model, &["opencode".to_string()], &None, None);
        assert_eq!(p["model"], "m");
    }

    #[test]
    fn an_acp_spawn_carries_the_session_mcp_access_when_it_has_any() {
        let mut r = req("opencode", None);
        r.mcp = Some(crate::agent_host::McpAccess {
            url: "http://127.0.0.1:1/mcp".into(),
            token: "tok".into(),
        });
        let p = acp_spawn_params(&r, &["opencode".to_string()], &None, None);
        assert_eq!(p["mcp"]["url"], "http://127.0.0.1:1/mcp");
        assert_eq!(p["mcp"]["token"], "tok");
    }

    #[test]
    fn a_kind_runs_its_own_binary_with_the_args() {
        assert_eq!(
            argv_for(&req("claude", None)),
            ["claude", "--flag", "two words"]
        );
        assert_eq!(argv_for(&req("cursor", None))[0], "cursor-agent");
    }

    #[test]
    fn a_wrapper_command_runs_through_a_shell_with_quoted_args() {
        let argv = argv_for(&req("claude", Some("my-wrapper")));
        assert_eq!(argv[..2], ["sh", "-c"]);
        assert_eq!(argv[2], "my-wrapper --flag 'two words'");
    }

    #[test]
    fn states_map_and_an_exited_agent_is_unknown() {
        assert_eq!(parse_status(Some("blocked")), AgentStatus::Blocked);
        assert_eq!(parse_status(None), AgentStatus::Unknown);
        let exited = json!({"name": "a", "status": "exited", "state": "idle"});
        let info = parse_info(&exited).unwrap();
        assert_eq!(info.status, AgentStatus::Unknown);
        assert!(
            info.exited,
            "an exited pane says so, so the supervisor can treat it as gone"
        );
        assert_eq!(info.exit_code, None, "no code in the record means unknown");
        let crashed = json!({"name": "a", "status": "exited", "state": "idle", "exit_code": 1});
        assert_eq!(parse_info(&crashed).unwrap().exit_code, Some(1));
    }
}
