//! `hq host`: run or inspect the built-in agent host.

use anyhow::{Context, Result, bail};
use hq_host::handoff::Inherited;
use hq_host::{BurstLimit, Client, Detector, Host, HqPaths, Server, socket_path};
use serde_json::json;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Most agents a served host runs or holds at once. Room for a few parents
/// each running a full set of delegated children, low enough that a runaway is
/// bounded.
const DEFAULT_MAX_AGENTS: usize = 64;
/// Most agents started within `BURST_WINDOW` before the host locks itself. A
/// parent filling every child slot at once must not trip it.
const DEFAULT_MAX_STARTS: usize = 50;
const _: () = assert!(DEFAULT_MAX_AGENTS > hq_tools::a2a::MAX_LIVE_CHILDREN);
const _: () = assert!(DEFAULT_MAX_STARTS > hq_tools::a2a::MAX_LIVE_CHILDREN);
const BURST_WINDOW: Duration = Duration::from_secs(10 * 60);
/// The host directory's mode, as `hq host serve` creates it.
const PRIVATE_DIR_MODE: u32 = 0o700;

fn default_dir() -> PathBuf {
    hq_core::config::native_host_dir()
}

pub struct HostArgs {
    pub sub: String,
    pub arg: Option<String>,
    pub addr: Option<String>,
    pub dir: Option<PathBuf>,
    pub allow_unsandboxed: bool,
    pub max_agents: Option<usize>,
    pub max_starts: Option<usize>,
    pub key: Option<String>,
    pub gate_key: Option<String>,
    pub from: Option<String>,
    pub port: Option<u16>,
    pub unix: Option<PathBuf>,
    pub rest: Vec<String>,
}

pub async fn run(args: HostArgs) -> Result<()> {
    let HostArgs {
        sub,
        arg,
        addr,
        dir,
        allow_unsandboxed,
        max_agents,
        max_starts,
        key,
        gate_key,
        from,
        port,
        unix,
        rest,
    } = args;
    let sub = sub.as_str();
    let dir_arg = dir.clone();
    let dir = dir.unwrap_or_else(default_dir);
    match sub {
        "serve" => {
            let caps = Caps {
                max_agents: max_agents.unwrap_or(DEFAULT_MAX_AGENTS),
                max_starts: max_starts.unwrap_or(DEFAULT_MAX_STARTS),
            };
            serve(dir, allow_unsandboxed, caps).await
        }
        "status" => status(&dir),
        "stop" => stop(&dir),
        "reload" => reload(&dir),
        "handoff-version" => {
            println!("{}", hq_host::handoff::VERSION);
            Ok(())
        }
        "lockdown" => lockdown(&dir, arg.as_deref()),
        "unlock" => unlock(&dir),
        "screen-password" => screen_password(&dir, arg.as_deref()),
        "windows-screen" => super::host_windows_screen::run(arg.as_deref(), &dir),
        "phone-pin" => phone_pin(arg.as_deref()),
        "report" => report(dir_arg),
        "policy-check" => policy_check(arg.as_deref()),
        "gate" => gate(&dir),
        "relay" => relay(port, unix),
        "sandbox-init" => sandbox_init(port, unix, &rest),
        "install" => super::host_install::install(),
        "sign" => super::host_install::sign(arg.as_deref()),
        "join" => super::host_install::join(arg.as_deref(), addr.as_deref()),
        "add" => super::host_install::add(arg.as_deref(), from.as_deref()),
        "check" => super::host_install::check(arg.as_deref()),
        "update" => super::host_update::run(&dir, arg.as_deref()),
        "authorize" if gate_key.is_some() => super::host_install::authorize_gate(
            gate_key.as_deref(),
            from.as_deref(),
            arg.as_deref(),
        ),
        "authorize" => super::host_install::authorize(key.as_deref(), from.as_deref()),
        "gate-key" => gate_key_command(arg.as_deref()),
        other => bail!(
            "unknown subcommand '{other}': use serve, status, stop, reload, lockdown, unlock, screen-password, phone-pin, install, sign, update, authorize, gate-key, report, policy-check or gate"
        ),
    }
}

/// The built-in state rules plus the owner's overrides in `~/.hq/detect`. A file
/// that does not parse is skipped and named, so a typo never stops the host.
fn state_rules() -> Detector {
    let dir = hq_core::config::detect_overrides_dir();
    let mut detector = Detector::builtin();
    let report = detector.load_overrides(&dir);
    if !report.loaded.is_empty() {
        println!(
            "hq host state rules from {}: {}",
            dir.display(),
            report.loaded.join(", ")
        );
    }
    for problem in &report.problems {
        eprintln!("hq host skipped a state rule file: {problem}");
    }
    detector
}

struct Caps {
    max_agents: usize,
    max_starts: usize,
}

/// HQ's own paths on this machine outside `~/.hq`, resolved the way `HqConfig::load`
/// resolves them (an explicit `HQ_CONFIG_PATH`, else `~/.hq/config.yaml`, else the
/// server's `/opt/hq/config.yaml`; the configured vault, else the server's): the
/// vault's database and instruction folders, the config file in force with the
/// file writers use, and the approval key beside it. Every sandboxed agent is
/// walled off from them. Kept read-only too: what HQ and the user's own tools run
/// later, outside the sandbox (the `hq` binary, the self-update install paths, the
/// MCP client configs `hq mcp install` writes) and the web UI HQ serves.
fn hq_paths() -> HqPaths {
    use hq_core::config::HqConfig;
    let config = HqConfig::load().unwrap_or_else(|_| HqConfig::default());
    let vault = config.vault_path.clone();
    if !vault.is_dir() {
        eprintln!(
            "hq host: ERROR the vault {} does not exist, so agents are not kept out of the vault HQ really uses; set HQ_VAULT_PATH (or vault_path in the config) for the host as for HQ, and restart the host",
            vault.display()
        );
    }
    HqPaths::of_config(&config)
        .with_readonly_files(running_binary())
        .with_readonly_files(config.self_update.install_paths.iter().cloned())
        .with_readonly_files(mcp_client_configs())
        .with_served(super::start::served_static_dirs(&config))
}

/// Puts the git this process runs in repositories an agent can write behind the agents' wall.
pub fn guard_git() {
    hq_host::guard_git(|| {
        Some(hq_host::Guarded {
            run_dir: default_dir(),
            hq: hq_paths(),
        })
    });
}

/// The binary this host runs from: where it really is, and the path it was started
/// as (a link such as `/usr/local/bin/hq` to `~/bin/hq`, or a bare `hq` found on
/// `PATH`).
fn running_binary() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::current_exe().into_iter().collect();
    let Some(started) = std::env::args_os().next().map(PathBuf::from) else {
        return out;
    };
    if started.components().count() > 1 {
        out.extend(std::path::absolute(&started).ok());
    } else if let Some(path) = std::env::var_os("PATH") {
        out.extend(
            std::env::split_paths(&path)
                .filter(|d| d.is_absolute())
                .map(|d| d.join(&started))
                .find(|p| p.is_file()),
        );
    }
    out
}

/// The per-user MCP client configs: every file `hq mcp install` writes, old
/// locations included, and Codex's `config.toml`. Each names commands its client
/// runs later, outside any sandbox. Claude Code's own files are left to the host,
/// which protects them per account.
fn mcp_client_configs() -> Vec<PathBuf> {
    use super::cursor_mcp_config::{GLOBAL_CLIENTS, global_targets};
    let mut out: Vec<PathBuf> = GLOBAL_CLIENTS
        .iter()
        .filter(|c| **c != "claude-code")
        .filter_map(|c| global_targets(c).ok())
        .flatten()
        .map(|t| t.path)
        .collect();
    let codex_homes = dirs::home_dir()
        .map(|h| h.join(".codex"))
        .into_iter()
        .chain(
            std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
        );
    out.extend(codex_homes.map(|d| d.join("config.toml")));
    out
}

async fn serve(dir: PathBuf, allow_unsandboxed: bool, caps: Caps) -> Result<()> {
    if caps.max_agents == 0 || caps.max_starts == 0 {
        bail!("--max-agents and --max-starts must be at least 1");
    }
    // Started as the guard of an update on a host run by hand: it only waits, and comes back
    // here as the old build if that host is lost.
    if let Some(job) = hq_host::update::guard::from_env() {
        guard(&dir, job)?;
    }
    // Before anything is started, so no program inherits the terminals handed over.
    let inherited = match Inherited::from_env() {
        None => None,
        Some(Ok(inherited)) => Some(inherited),
        Some(Err(e)) => {
            // Exiting closes them; the service manager starts afresh and resumes what it can.
            eprintln!("hq host: could not take over the running terminals: {e}");
            std::process::exit(hq_host::update::RESTART_EXIT_CODE);
        }
    };
    // The path as it is now: after an update the file there is the new build.
    let exe = super::host_update::host_exe()?;
    hq_host::set_build_version(super::update::VERSION);
    hq_host::set_build_sha(super::update::GIT_SHA);
    let updates = update_support(&dir)?;
    std::thread::spawn(hq_host::browser_logins::seal_this_computers);
    let host = Arc::new(
        Host::with_detector(state_rules())
            .with_hq_paths(hq_paths())
            .with_state_dir(&dir)
            .with_require_sandbox(!allow_unsandboxed)
            .with_max_agents(caps.max_agents)
            .with_burst_limit(BurstLimit {
                max: caps.max_starts,
                window: BURST_WINDOW,
            }),
    );
    if let Some(held) = host.lockdown_status() {
        eprintln!(
            "hq host is LOCKED DOWN ({}); no agent will start until `hq host unlock`",
            held.reason
        );
    }
    // A Mac that can be unlocked from afar has to be awake to be reached.
    hq_host::hold_screen_reachable();
    // On a Windows PC (WSL2) the desktop is reached through a program on the Windows side.
    hq_host::serve_windows_link(super::host_windows_screen::link_file());
    let gate_config = plan_gate()?;
    refresh_chrome_extension();
    let mut server = match &inherited {
        Some(inherited) => Server::bind_inherited(&dir, host.clone(), inherited),
        None => Server::bind(&dir, host.clone()),
    }
    .with_context(|| format!("starting the host in {}", dir.display()))?
    .with_reload(exe.clone())
    .with_mcp_url_fix(super::host_hello::local_hub_url);
    if serves_chrome(
        std::env::var(hq_host::NO_GATE_ENV).ok().as_deref(),
        std::env::var_os(hq_host::chrome_bridge::SOCKET_ENV).is_some(),
    ) {
        server = server.with_chrome_bridge();
    }
    match updates {
        UpdateSetup::On(support, probation) => server = server.with_updates(support, probation),
        UpdateSetup::Off(off) => server = server.with_updates_off(off),
    }
    let gate = start_gate(gate_config, &dir)?;
    match hq_host::ensure_workspace() {
        Ok(root) => println!("hq host workspace {}", root.display()),
        Err(e) => eprintln!("hq host could not prepare the HQ folder: {e}"),
    }
    if let Some(inherited) = inherited {
        let taken = host.adopt(inherited);
        println!("hq host kept {} running terminals", taken.adopted.len());
        for (name, why) in &taken.failed {
            eprintln!("hq host could not keep {name}: {why}");
        }
    }
    let report = host.restore();
    for name in &report.restored {
        println!("hq host restored {name}");
    }
    for (name, why) in &report.skipped {
        eprintln!("hq host could not restore {name}: {why}");
    }
    let stop = server.stop_handle();
    let (awake, awake_book) = keep_awake(host.clone());
    if let Some(book) = awake_book {
        server = server.with_awake(book);
    }
    super::host_hello::spawn();
    println!("hq host serving {}", socket_path(&dir).display());
    let serving = tokio::task::spawn_blocking(move || server.serve_until_replaced());

    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut serving = serving;
    let result = tokio::select! {
        _ = tokio::signal::ctrl_c() => { stop.stop(); serving.await },
        _ = term.recv() => { stop.stop(); serving.await },
        done = &mut serving => done,
    };
    if let Some(gate) = gate {
        gate.shutdown();
    }
    if let Some(awake) = awake {
        awake.stop();
    }
    if let Some(handover) = result? {
        // Becomes the build now on disk (new, or the old one put back) with the terminals still
        // running. Only returns when it could not.
        println!("hq host reloading");
        let why = handover.exec(&exe);
        // The agents are stopped and listed for the next start; the service manager starts the
        // host again.
        eprintln!("hq host restarting: {why}");
        std::process::exit(hq_host::update::RESTART_EXIT_CODE);
    }
    Ok(())
}

/// Waits for an update to be settled ([`hq_host::update::guard`]). Returns only on an error;
/// otherwise this process exits, or becomes the old build as the host.
fn guard(dir: &std::path::Path, job: hq_host::update::guard::Job) -> Result<()> {
    use hq_host::update::guard::{self, Verdict};
    if job.detach()? {
        std::process::exit(0);
    }
    match job.wait(dir) {
        Verdict::StandDown => std::process::exit(0),
        Verdict::TakeOver(why) => {
            let exe = guard::take_over(dir, &why)?;
            eprintln!("hq host: {why}; the previous build is back and starting");
            Err(become_build(&exe).into())
        }
    }
}

/// Replaces this program with `exe`, run with the same arguments. Returns only when it cannot.
fn become_build(exe: &std::path::Path) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env_remove(hq_host::update::guard::GUARD_ENV)
        .exec()
}

/// Whether this host can update itself when HQ asks, and if not, why (HQ is told, not only stderr).
enum UpdateSetup {
    On(hq_host::update::Support, bool),
    Off(hq_host::update::Off),
}

/// What lets this host update itself when HQ asks, and what an update already swapped in has to
/// do first. When it is off, or this build or machine cannot do it, says why (on stderr and to
/// HQ through the host). Exits at once when a new build has been unconfirmed through too many
/// starts: the old build is put back and the service manager starts it, before anything else of
/// this host runs.
fn update_support(dir: &std::path::Path) -> Result<UpdateSetup> {
    use hq_host::update::{self, Boot};
    let managed = update::service_managed(
        &|k| std::env::var(k).ok(),
        super::host_install::LAUNCHD_LABEL,
    );
    let off = |why: String| {
        eprintln!("hq host: not able to update itself when asked: {why}");
        let exe = super::host_update::host_exe()
            .or_else(|_| std::env::current_exe().map_err(anyhow::Error::from))
            .unwrap_or_default();
        UpdateSetup::Off(update::Off {
            why,
            exe,
            service_managed: managed,
        })
    };
    let cfg = hq_core::config::HqConfig::load()
        .map(|c| c.agent_host.update)
        .unwrap_or_default();
    if !cfg.enabled {
        return Ok(off(
            "updates are turned off in this host's config (agent_host.update.enabled)".into(),
        ));
    }
    let running = hq_host::running_build();
    let probation = match update::on_boot(dir, &running, update::MAX_UNCONFIRMED_BOOTS) {
        Boot::Normal => false,
        Boot::Probation => true,
        Boot::Rollback(why) => {
            match update::guard::take_over(dir, &why) {
                Ok(exe) => {
                    eprintln!("hq host: putting the previous build back: {why}");
                    // With no service manager, exiting would leave this computer with no host.
                    if !managed {
                        let e = become_build(&exe);
                        eprintln!("hq host: could not start the previous build: {e}");
                    }
                }
                Err(e) => eprintln!("hq host: could not put the previous build back ({why}): {e}"),
            }
            std::process::exit(update::RESTART_EXIT_CODE);
        }
    };
    let exe = super::host_update::host_exe()?;
    let updater =
        match super::host_update::updater(dir, &exe, &cfg, tokio::runtime::Handle::current()) {
            Ok(u) => u,
            Err(why) => return Ok(off(why)),
        };
    let support = update::Support {
        updater: std::sync::Arc::new(updater),
        dir: dir.to_path_buf(),
        exe,
        running,
        service_managed: managed,
        confirm_window: Duration::from_secs(cfg.confirm_window_secs()),
        bring_others: true,
    };
    Ok(UpdateSetup::On(support, probation))
}

/// How often the host checks whether any agent is still running, for `keep_awake`.
const AWAKE_CHECK: Duration = Duration::from_secs(15);

/// The thread that keeps the machine awake while agents run, when `agent_host.keep_awake`
/// asks for it and this platform has a way.
struct AwakeThread {
    stop: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

impl AwakeThread {
    fn stop(self) {
        drop(self.stop);
        let _ = self.thread.join();
    }
}

/// What keeps this machine awake right now: an agent process, when `keep_awake` asks for that,
/// or a hold HQ asked for (a live job card or waiting pipeline work), when `hold_for_jobs` is on.
fn awake_wanted(
    setting: hq_core::config::KeepAwake,
    agent_running: bool,
    hold: Option<&hq_host::Hold>,
) -> bool {
    (agent_running && setting == hq_core::config::KeepAwake::WhileSessions) || hold.is_some()
}

/// The thread that keeps the machine awake while agents run or HQ holds it for a job, when
/// `agent_host.keep_awake` or `agent_host.hold_for_jobs` asks for it and this platform has a way.
/// The book is what the server writes HQ's asks into (`host.hold_awake`).
fn keep_awake(host: Arc<Host>) -> (Option<AwakeThread>, Option<Arc<hq_host::AwakeBook>>) {
    use hq_core::config::KeepAwake as Setting;
    let config = hq_core::config::HqConfig::load().map(|c| c.agent_host);
    let setting = config.as_ref().map(|c| c.keep_awake).unwrap_or_default();
    let for_jobs = config.as_ref().map_or(true, |c| c.hold_for_jobs);
    if setting == Setting::Off && !for_jobs {
        return (None, None);
    }
    let Some(argv) = hq_host::assertion_command(std::process::id()) else {
        eprintln!(
            "hq host: agent_host.keep_awake is set, but this platform has no way to stay awake"
        );
        return (None, None);
    };
    if setting == Setting::WhileSessions {
        println!("hq host keeps this machine awake while agents run");
    }
    if for_jobs {
        println!("hq host stays awake while HQ holds it for a job (agent_host.hold_for_jobs)");
    }
    let book = for_jobs.then(|| Arc::new(hq_host::AwakeBook::default()));
    let thread_book = book.clone();
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        let mut awake = hq_host::KeepAwake::new(argv);
        let mut told: Option<String> = None;
        loop {
            let now = chrono::Utc::now().timestamp();
            let hold = thread_book.as_ref().and_then(|b| b.current(now));
            let running = host
                .list()
                .iter()
                .any(|p| matches!(p.status, hq_host::PaneStatus::Running));
            let held = awake.update(awake_wanted(setting, running, hold.as_ref()));
            if let Some(book) = &thread_book {
                book.note_assertion(held, awake.failed());
            }
            // Said once when a hold starts or ends, so the host's own log shows why it stayed up.
            match (&hold, &told) {
                (Some(h), None) => println!("hq host holding awake: {}", h.reason),
                (None, Some(why)) => println!("hq host let go of the hold: {why}"),
                _ => {}
            }
            told = hold.map(|h| h.reason);
            if !matches!(
                stopped.recv_timeout(AWAKE_CHECK),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                break;
            }
        }
    });
    (Some(AwakeThread { stop, thread }), book)
}

/// Whether the environment asks this host to leave the TCP gate alone (the desktop app's own terminal host).
fn gate_off(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Whether this host opens the bridge to Chrome. The desktop app's terminal host does not: started
/// first (at login, say) it held the one socket, and HQ's own host then could not reach the
/// browser. A host given a socket of its own always does.
fn serves_chrome(no_gate: Option<&str>, own_socket: bool) -> bool {
    own_socket || !gate_off(no_gate)
}

/// What `agent_host` asks of the TCP gate, checked before the host starts anything. A gate that
/// is configured but invalid stops the host from starting: a typo must not leave the owner
/// thinking the gate is closed or open when it is not. No `gate_listen` means no listener and no
/// gate code runs. A config that cannot be read at all leaves the gate off, with a warning.
fn plan_gate() -> Result<Option<hq_gate::ServerConfig>> {
    if gate_off(std::env::var(hq_host::NO_GATE_ENV).ok().as_deref()) {
        return Ok(None);
    }
    let cfg = match hq_core::config::HqConfig::load() {
        Ok(config) => config.agent_host,
        Err(e) => {
            eprintln!("hq host: not starting the TCP gate, the config could not be read: {e}");
            return Ok(None);
        }
    };
    let Some(listen) = cfg.gate_listen.as_deref() else {
        return Ok(None);
    };
    let listen: std::net::SocketAddr = listen
        .parse()
        .with_context(|| format!("agent_host.gate_listen {listen:?} is not an address:port"))?;
    let allowed_sources = cfg
        .gate_allowed_sources
        .iter()
        .map(|a| {
            a.parse::<std::net::IpAddr>().with_context(|| {
                format!("agent_host.gate_allowed_sources: {a:?} is not an address")
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let config = hq_gate::ServerConfig {
        listen,
        allowed_sources,
        authorized_keys: hq_tools::agent_host::gate_authorized_keys_path(&cfg),
        limits: hq_gate::Limits::default(),
    };
    config.validate().context("agent_host gate settings")?;
    // The keys that may call the gate may also sign the owner's browser approvals from that
    // computer. With no gate there are none, so no remote approval is ever accepted.
    hq_host::browser_approval::trust_gate_keys_in(config.authorized_keys.clone());
    Ok(Some(config))
}

/// How long the gate waits before trying again to bind an address its interface does not have yet.
const GATE_BIND_RETRY: Duration = Duration::from_secs(5);

/// The running gate, or the wait for its interface to come up. `shutdown` ends either.
struct Gate {
    stop: Arc<std::sync::atomic::AtomicBool>,
    listener: Arc<std::sync::Mutex<Option<hq_gate::ShutdownHandle>>>,
}

impl Gate {
    fn shutdown(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let handle = self
            .listener
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(handle) = handle {
            handle.shutdown();
        }
    }
}

/// Binds the gate. Any bind failure stops the host, except an address the machine does not have
/// yet (the tunnel comes up after login): that is retried in the background so the host and its
/// local agents still start.
fn start_gate(
    config: Option<hq_gate::ServerConfig>,
    dir: &std::path::Path,
) -> Result<Option<Gate>> {
    let Some(config) = config else {
        return Ok(None);
    };
    let gate = Gate {
        stop: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        listener: Arc::new(std::sync::Mutex::new(None)),
    };
    match hq_gate::Listener::bind(config.clone()) {
        Ok(listener) => gate.run(listener, dir),
        Err(hq_gate::GateError::Io(e)) if e.kind() == std::io::ErrorKind::AddrNotAvailable => {
            eprintln!(
                "hq host: {} is not an address of this machine yet; the gate will start when it is",
                config.listen
            );
            gate.retry(config, dir);
        }
        Err(e) => return Err(e).context("starting the TCP gate"),
    }
    Ok(Some(gate))
}

impl Gate {
    fn run(&self, listener: hq_gate::Listener, dir: &std::path::Path) {
        println!("hq host gate listening on {}", listener.local_addr());
        *self.listener.lock().unwrap_or_else(|e| e.into_inner()) = Some(listener.shutdown_handle());
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            listener.serve(Arc::new(move |request: &str| gate_reply(&dir, request)));
        });
    }

    fn retry(&self, config: hq_gate::ServerConfig, dir: &std::path::Path) {
        let (stop, dir) = (self.stop.clone(), dir.to_path_buf());
        let slot = self.listener.clone();
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(GATE_BIND_RETRY);
                match hq_gate::Listener::bind(config.clone()) {
                    Ok(listener) => {
                        println!("hq host gate listening on {}", listener.local_addr());
                        *slot.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(listener.shutdown_handle());
                        if stop.load(std::sync::atomic::Ordering::SeqCst) {
                            return;
                        }
                        let dir = dir.clone();
                        listener.serve(Arc::new(move |request: &str| gate_reply(&dir, request)));
                        return;
                    }
                    Err(hq_gate::GateError::Io(e))
                        if e.kind() == std::io::ErrorKind::AddrNotAvailable => {}
                    Err(e) => {
                        eprintln!("hq host: the TCP gate could not start: {e}");
                        return;
                    }
                }
            }
        });
    }
}

/// What the gate answers for one verified request: the same allow-list and forwarding as
/// `hq host gate`, with a refusal as a JSON error line.
fn gate_reply(dir: &std::path::Path, request: &str) -> String {
    match hq_host::gate_parse_request(request) {
        Ok((method, params)) => hq_host::gate_forward(dir, &method, params),
        Err(hq_host::Denied(message)) => {
            json!({ "error": { "code": "gate_denied", "message": message } }).to_string()
        }
    }
}

/// `hq host gate-key <host>`: this server's key for a host's TCP gate. Made once, kept private.
fn gate_key_command(name: Option<&str>) -> Result<()> {
    let name = name.context("usage: hq host gate-key <host name>")?;
    if !hq_tools::agent_host::pairing::valid_host_name(name) {
        bail!("host name {name:?} is not allowed: use a lowercase name (letters, digits, - or _)");
    }
    let path = hq_tools::agent_host::configured_gate_key_path(name);
    let existed = path.exists();
    let key = hq_gate::ClientKey::load_or_create(&path)?;
    let state = if existed { "existing" } else { "new" };
    println!("{state} gate key for host {name}: {}", path.display());
    println!("public key: {}", key.public_key());
    println!();
    println!("On the machine that runs the host, once:");
    println!(
        "  hq host authorize --gate-key {} --from <this server's address on the tunnel> {name}",
        key.public_key()
    );
    println!("and set agent_host.gate_listen and agent_host.gate_allowed_sources there.");
    println!("Then on this server:");
    println!(
        "  agent_host:\n    hosts:\n      {name}:\n        transport: tcp\n        addr: <that machine's tunnel address>:<gate port>"
    );
    Ok(())
}

/// A host started a moment ago (`hq host install`) writes its token and socket shortly after
/// launch, so status keeps trying for this long before calling it not running.
const STATUS_CONNECT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
const STATUS_CONNECT_POLL: std::time::Duration = std::time::Duration::from_millis(250);

fn connect_with_grace(dir: &std::path::Path) -> Result<Client> {
    let deadline = std::time::Instant::now() + STATUS_CONNECT_WAIT;
    let mut said = false;
    loop {
        match Client::connect(dir) {
            Ok(client) => return Ok(client),
            Err(e) if std::time::Instant::now() >= deadline => {
                anyhow::bail!(
                    "{e}\nThe terminal host is not answering in {}. `hq host install` starts it and keeps it running.",
                    dir.display()
                )
            }
            Err(_) => {
                if !std::mem::replace(&mut said, true) {
                    eprintln!(
                        "No answer yet. Trying for {} seconds, in case it is just starting.",
                        STATUS_CONNECT_WAIT.as_secs()
                    );
                }
                std::thread::sleep(STATUS_CONNECT_POLL)
            }
        }
    }
}

fn status(dir: &std::path::Path) -> Result<()> {
    let mut client = connect_with_grace(dir)?;
    let status = client.call("host.status", json!({}))?;
    println!("{}", serde_json::to_string_pretty(&status)?);
    let agents = client.call("agent.list", json!({}))?;
    for a in agents["agents"].as_array().into_iter().flatten() {
        let text = |k: &str| a[k].as_str().unwrap_or("-").to_string();
        // `process/open`, `process/strict` or `none`; an older host sends no profile.
        let sandbox = match a["sandbox_profile"].as_str() {
            Some(profile) if !profile.is_empty() => format!("{}/{profile}", text("sandbox")),
            _ => text("sandbox"),
        };
        println!(
            "{:<28} {:<8} {:<9} sandbox={:<14} idle {}s, up {}s",
            text("name"),
            text("agent"),
            text("state"),
            sandbox,
            a["quiet_ms"].as_u64().unwrap_or(0) / 1000,
            a["age_ms"].as_u64().unwrap_or(0) / 1000,
        );
    }
    Ok(())
}

/// `hq host lockdown`: the kill switch. The lockdown file goes down first, so new
/// starts are refused even when the host is wedged or not running; then the host
/// is asked to stop every agent it runs.
fn lockdown(dir: &std::path::Path, reason: Option<&str>) -> Result<()> {
    let wanted = hq_host::Lockdown::new(reason.unwrap_or("locked from the command line"), "cli");
    // A host that has never run here still comes up locked later.
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(PRIVATE_DIR_MODE)
        .create(dir)
        .with_context(|| format!("creating {}", dir.display()))?;
    let held = hq_host::engage_lockdown(dir, &wanted)
        .with_context(|| format!("writing {}", hq_host::lockdown_path(dir).display()))?;
    println!("hq host locked down: {}", held.reason);
    let stopped = Client::connect(dir)
        .and_then(|mut c| c.call("host.lockdown", json!({ "reason": held.reason })));
    match stopped {
        Ok(_) => println!(
            "every agent the host ran has been stopped; nothing starts until `hq host unlock`"
        ),
        Err(e) => {
            println!(
                "the host could not be asked to stop its agents ({e}); no new agent will start, but check for running ones"
            );
            std::process::exit(1);
        }
    }
    Ok(())
}

/// `hq host unlock`: lifts a lockdown by deleting the file, which only someone on
/// this machine can do. Nothing restarts by itself: HQ resumes what it needs.
fn unlock(dir: &std::path::Path) -> Result<()> {
    let previous = hq_host::read_lockdown(dir);
    let cleared = hq_host::clear_lockdown(dir)
        .with_context(|| format!("removing {}", hq_host::lockdown_path(dir).display()))?;
    match (cleared, previous) {
        (true, Some(held)) => println!(
            "hq host unlocked (it was locked by {}: {})",
            held.source, held.reason
        ),
        (true, None) => println!("hq host unlocked"),
        (false, _) => println!("hq host was not locked down"),
    }
    Ok(())
}

/// Stores (or with `forget`, drops) the password HQ types into this Mac's lock screen. It is read
/// here without being shown, goes to the running host over its local socket, and the host puts it
/// in the Keychain. No remote caller can do this: the gate does not pass these methods on.
fn screen_password(dir: &std::path::Path, arg: Option<&str>) -> Result<()> {
    let mut client = Client::connect(dir)
        .map_err(|e| anyhow::anyhow!("host not running in {}: {e}", dir.display()))?;
    match arg {
        Some("forget") => {
            client.call("screen.unlock_forget", json!({}))?;
            println!("The password is forgotten. HQ can no longer unlock this Mac.");
        }
        Some(other) => bail!(
            "say `hq host screen-password` or `hq host screen-password forget`, not {other:?}"
        ),
        None => {
            eprint!("The password you unlock this Mac with (not shown): ");
            let first = rpassword::read_password()?;
            eprint!("Once more: ");
            if rpassword::read_password()? != first {
                bail!("the two did not match, so nothing was stored");
            }
            client.call("screen.unlock_set", json!({ "password": first }))?;
            println!(
                "Stored in this Mac's Keychain. You can unlock it from the Screen page, and while it is plugged in it will not sleep by itself."
            );
        }
    }
    Ok(())
}

/// Stores (or with `forget`, drops) the PIN the host types to unlock the Android phone it runs on.
/// Read here without being shown and written to this user's own files: nothing sends it anywhere.
fn phone_pin(arg: Option<&str>) -> Result<()> {
    match arg {
        Some("forget") => {
            hq_host::forget_phone_pin()?;
            println!("The PIN is forgotten. HQ can no longer unlock this phone.");
        }
        Some(other) => {
            bail!("say `hq host phone-pin` or `hq host phone-pin forget`, not {other:?}")
        }
        None => {
            eprint!("This phone's PIN (not shown): ");
            let first = rpassword::read_password()?;
            eprint!("Once more: ");
            if rpassword::read_password()? != first {
                bail!("the two did not match, so nothing was stored");
            }
            hq_host::store_phone_pin(first.trim())?;
            println!(
                "Stored for this user on this phone. HQ can now unlock it, and so can anything else running as this user."
            );
        }
    }
    Ok(())
}

fn stop(dir: &std::path::Path) -> Result<()> {
    let mut client = Client::connect(dir)
        .map_err(|e| anyhow::anyhow!("host not running in {}: {e}", dir.display()))?;
    client.call("host.stop", json!({}))?;
    println!("hq host stopping");
    Ok(())
}

/// `hq host reload`: the running host becomes the build now on disk, keeping its terminals.
fn reload(dir: &std::path::Path) -> Result<()> {
    let mut client = Client::connect(dir)
        .map_err(|e| anyhow::anyhow!("host not running in {}: {e}", dir.display()))?;
    let answer = match client.call("host.reload", json!({})) {
        Err(e) if e.code() == Some("unknown_method") => {
            let status = client.call("host.status", json!({})).unwrap_or_default();
            bail!(too_old_to_reload(&status));
        }
        answer => answer?,
    };
    let count = |key: &str| answer[key].as_array().map_or(0, Vec::len);
    println!(
        "hq host reloading: {} terminals keep running, {} are stopped and resumed",
        count("kept"),
        count("restarted")
    );
    Ok(())
}

/// What to do about a host started by a build from before `hq host reload`: it can only be
/// restarted, which stops its agents, so it says how many are working now.
fn too_old_to_reload(status: &serde_json::Value) -> String {
    let now = match status["agents_working"].as_u64() {
        Some(0) => "None of them is working right now.",
        Some(1) => "One of them is working right now, so wait for it first.",
        Some(_) => "Some of them are working right now, so wait for them first.",
        None => "Wait until none of them is working.",
    };
    format!(
        "this host was started by an older hq that cannot reload, so nothing was changed. Restart it once: {}\nThat stops the agents it runs, and HQ can resume them. {now} From then on `hq host reload` keeps them running.",
        super::host_update::restart_hint()
    )
}

/// Longest hook payload read from stdin.
const MAX_HOOK_INPUT: u64 = 64 * 1024;
/// A hook must not hold up the agent, so the host gets this long to answer.
const REPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// `hq host report`: forwards a Claude Code hook event to the host. It runs
/// inside an agent's pane with the pane's own token, and it never fails or
/// prints, so a missing host cannot disturb the agent.
fn report(dir: Option<PathBuf>) -> Result<()> {
    use std::io::Read;
    let token = std::env::var(hq_host::PANE_TOKEN_ENV).ok();
    let dir = dir.or_else(|| std::env::var_os(hq_host::RUN_DIR_ENV).map(PathBuf::from));
    let (Some(token), Some(dir)) = (token, dir) else {
        return Ok(());
    };
    let mut input = String::new();
    let _ = std::io::stdin()
        .take(MAX_HOOK_INPUT)
        .read_to_string(&mut input);
    let Some(params) = hq_host::report_params(&input) else {
        return Ok(());
    };
    let sent = Client::connect_pane(&dir, &token).and_then(|mut c| {
        c.set_timeout(Some(REPORT_TIMEOUT));
        c.call("agent.report", params)
    });
    drop(sent);
    Ok(())
}

/// A shell command as long as this is refused by the policy hook rather than read half.
const MAX_POLICY_INPUT: u64 = 256 * 1024;

/// `hq host policy-check <file>`: the Claude Code `PreToolUse` hook on the shell tool of an
/// agent that runs under a command policy (the host writes `<file>` at launch). It reads the
/// tool call on stdin and prints a deny decision when the policy denies the command, nothing
/// otherwise. It fails closed: a policy it cannot read, or a call it cannot read whole, is
/// refused, so a broken file never turns the denies off.
fn policy_check(file: Option<&str>) -> Result<()> {
    use std::io::Read;
    let mut input = String::new();
    let read = std::io::stdin()
        .take(MAX_POLICY_INPUT + 1)
        .read_to_string(&mut input);
    let input = match read {
        Ok(_) if input.len() as u64 <= MAX_POLICY_INPUT => Some(input.as_str()),
        _ => None,
    };
    let policy = file
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if let Some(verdict) = policy_verdict(policy.as_ref(), input) {
        println!("{verdict}");
    }
    Ok(())
}

/// The hook's answer for one tool call: a deny, or `None` to let it run.
fn policy_verdict(
    policy: Option<&hq_core::command_policy::Policy>,
    input: Option<&str>,
) -> Option<serde_json::Value> {
    use hq_core::command_policy::Decision;
    let call: Option<serde_json::Value> = input.and_then(|i| serde_json::from_str(i).ok());
    let tool = call.as_ref().and_then(|c| c["tool_name"].as_str());
    let is_edit = matches!(tool, Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit"));
    let reason = match (policy, &call) {
        // A policy that allows no file edit refuses Claude Code's edit tools outright.
        (Some(p), Some(_)) if is_edit && p.edits == hq_core::command_policy::Edits::Deny => format!(
            "HQ declined that: the '{}' command policy this session runs under allows no file write or edit. Put what you found in your reply or in `report_review`.",
            p.name
        ),
        (_, Some(c)) if c["tool_name"] != "Bash" => return None,
        (None, _) => "HQ could not read the command policy this session runs under, so it runs no shell command. Tell the owner.".to_string(),
        (Some(_), None) => "HQ could not read this command whole, so its command policy refuses it. Run it in smaller steps.".to_string(),
        (Some(policy), Some(c)) => {
            let command = c["tool_input"]["command"].as_str().unwrap_or_default();
            match policy.decide(command) {
                Decision::Deny { rule } => {
                    hq_tools::harness_session::policy::denial_message(policy, &rule)
                }
                _ => return None,
            }
        }
    };
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    }))
}

/// `hq host gate`: the command a remote machine's `authorized_keys` pins an ssh
/// key to. It reads one request from stdin, refuses anything outside the
/// allowlist, and prints the host's reply as one JSON line.
fn gate(dir: &std::path::Path) -> Result<()> {
    use std::io::Read;
    let mut input = String::new();
    std::io::stdin()
        .take(hq_host::MAX_GATE_INPUT as u64 + 1)
        .read_to_string(&mut input)
        .context("reading the request from stdin")?;
    match hq_host::gate_parse_request(&input) {
        Ok((method, params)) => {
            println!("{}", hq_host::gate_forward(dir, &method, params));
            Ok(())
        }
        Err(hq_host::Denied(message)) => {
            eprintln!(
                "{}",
                json!({ "error": { "code": "gate_denied", "message": message } })
            );
            std::process::exit(hq_host::GATE_DENIED_EXIT);
        }
    }
}

/// Runs inside a Linux sandbox: forwards loopback `--port` to the unix socket.
fn relay(port: Option<u16>, unix: Option<PathBuf>) -> Result<()> {
    let (Some(port), Some(unix)) = (port, unix) else {
        bail!("usage: hq host relay --port <port> --unix <socket>");
    };
    hq_host::run_relay(port, &unix).context("running the egress relay")
}

/// Runs inside a Linux sandbox: starts the relay, then replaces itself with the agent.
fn sandbox_init(port: Option<u16>, unix: Option<PathBuf>, rest: &[String]) -> Result<()> {
    let (Some(port), Some(unix)) = (port, unix) else {
        bail!("usage: hq host sandbox-init --port <port> --unix <socket> -- <command>");
    };
    Err(hq_host::sandbox_init(port, &unix, rest)).context("starting the agent")
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_policy_hook_denies_what_the_policy_denies_and_fails_closed() {
        let builder = hq_core::command_policy::resolve("builder", &Default::default())
            .unwrap()
            .unwrap();
        let call = |cmd: &str| {
            json!({ "tool_name": "Bash", "tool_input": { "command": cmd } }).to_string()
        };
        let denied = policy_verdict(Some(&builder), Some(&call("git push origin main"))).unwrap();
        let out = &denied["hookSpecificOutput"];
        assert_eq!(out["permissionDecision"], "deny");
        assert!(
            out["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .contains("`git push`"),
            "{denied}"
        );
        assert!(policy_verdict(Some(&builder), Some(&call("cargo test"))).is_none());
        assert!(
            policy_verdict(Some(&builder), Some(&call("curl https://example.com"))).is_none(),
            "an escalation runs: Claude Code starts with its tools allowed"
        );
        let edit = json!({ "tool_name": "Edit", "tool_input": {} }).to_string();
        assert!(
            policy_verdict(None, Some(&edit)).is_none(),
            "only the shell tool"
        );
        assert!(
            policy_verdict(None, Some(&call("ls"))).is_some(),
            "no policy file: closed"
        );
        assert!(
            policy_verdict(Some(&builder), None).is_some(),
            "an unread call: closed"
        );
        assert!(policy_verdict(Some(&builder), Some("not json")).is_some());
        // A verifier refuses every shell command and every edit tool, and nothing else (the
        // `report_review` HQ tool is an MCP call the hook never matches).
        let verifier = hq_core::command_policy::resolve("verifier", &Default::default())
            .unwrap()
            .unwrap();
        for cmd in [
            "ls",
            "git -c core.pager=x log",
            "rg --pre x y",
            "echo a > b",
        ] {
            assert!(
                policy_verdict(Some(&verifier), Some(&call(cmd))).is_some(),
                "{cmd}"
            );
        }
        for tool in ["Edit", "Write", "MultiEdit", "NotebookEdit"] {
            let c = json!({ "tool_name": tool, "tool_input": {} }).to_string();
            assert!(
                policy_verdict(Some(&verifier), Some(&c)).is_some(),
                "{tool}"
            );
            assert!(policy_verdict(Some(&builder), Some(&c)).is_none(), "{tool}");
        }
        let report = json!({ "tool_name": "mcp__hq__report_review", "tool_input": {} }).to_string();
        assert!(policy_verdict(Some(&verifier), Some(&report)).is_none());
    }

    use super::*;

    #[test]
    fn the_gate_refuses_what_the_ssh_gate_refuses_with_a_denied_error_line() {
        let dir = std::env::temp_dir();
        for request in [
            "not json",
            r#"["host.stop","{}"]"#,
            r#"["host.unlock","{}"]"#,
            r#"["agent.report","{}"]"#,
        ] {
            let reply: serde_json::Value =
                serde_json::from_str(&gate_reply(&dir, request)).unwrap();
            assert_eq!(reply["error"]["code"], "gate_denied", "{request}");
        }
    }

    #[test]
    fn an_allowed_method_with_no_host_running_is_an_unreachable_error_not_a_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let reply: serde_json::Value =
            serde_json::from_str(&gate_reply(dir.path(), r#"["host.status","{}"]"#)).unwrap();
        assert_eq!(reply["error"]["code"], "unreachable");
    }
}

#[cfg(test)]
mod wall_tests {
    use super::*;

    #[test]
    fn a_host_too_old_to_reload_is_answered_with_the_one_restart_it_needs() {
        let said = too_old_to_reload(&json!({ "agents": 3, "agents_working": 2 }));
        assert!(said.contains("Restart it once: "), "{said}");
        assert!(
            said.contains("Some of them are working right now"),
            "{said}"
        );
        assert!(!said.contains("unknown_method"), "{said}");
        let idle = too_old_to_reload(&json!({ "agents_working": 0 }));
        assert!(idle.contains("None of them is working"), "{idle}");
        let silent = too_old_to_reload(&json!(null));
        assert!(silent.contains("Wait until none of them"), "{silent}");
    }

    #[test]
    fn a_hold_keeps_the_machine_up_with_no_agent_and_an_agent_needs_the_setting() {
        use hq_core::config::KeepAwake::{Off, WhileSessions};
        let book = hq_host::AwakeBook::default();
        let hold = book.hold(9_999, "job card", 1_000);
        assert!(awake_wanted(Off, false, hold.as_ref()), "a live job card");
        assert!(awake_wanted(WhileSessions, false, hold.as_ref()));
        assert!(
            !awake_wanted(Off, true, None),
            "an agent alone needs the setting"
        );
        assert!(awake_wanted(WhileSessions, true, None));
        assert!(
            !awake_wanted(WhileSessions, false, None),
            "nothing live: let go"
        );
    }

    #[test]
    fn only_one_in_the_environment_turns_the_gate_off() {
        assert!(gate_off(Some("1")));
        assert!(!gate_off(None));
        assert!(!gate_off(Some("0")));
        assert!(!gate_off(Some("")));
    }

    #[test]
    fn the_terminal_host_leaves_chrome_to_the_machines_own_host() {
        assert!(serves_chrome(None, false));
        assert!(!serves_chrome(Some("1"), false));
        assert!(serves_chrome(Some("1"), true));
    }

    #[test]
    fn the_mcp_client_configs_hq_writes_are_kept_from_agents() {
        let home = dirs::home_dir().unwrap();
        let files = mcp_client_configs();
        for file in [
            ".cursor/mcp.json",
            ".codex/config.toml",
            ".copilot/mcp.json",
        ] {
            assert!(files.contains(&home.join(file)), "{file}: {files:?}");
        }
        if let Some(desktop) = hq_core::paths::claude_desktop_config_path() {
            assert!(files.contains(&desktop), "{files:?}");
        }
        assert!(
            files.iter().any(|f| f.ends_with("Code/User/mcp.json")),
            "{files:?}"
        );
        // Claude Code's are the host's to protect, per account.
        assert!(!files.contains(&home.join(".claude.json")));
    }

    #[test]
    fn the_running_binary_is_named_where_it_really_is() {
        let exe = std::env::current_exe().unwrap();
        assert!(running_binary().contains(&exe));
        let paths = hq_paths();
        assert!(paths.readonly_files.contains(&exe));
        assert!(paths.vault.is_some());
    }
}

/// An updated `hq` re-unpacks the Chrome extension it carries, if the person installed it, so the
/// extension can reload itself to match. A failure only means the extension stays as it was.
fn refresh_chrome_extension() {
    match hq_host::refresh_chrome_extension(&hq_core::config::HqConfig::hq_dir()) {
        Ok(true) => println!("hq host refreshed the Chrome extension files"),
        Ok(false) => {}
        Err(e) => eprintln!("hq host could not refresh the Chrome extension: {e}"),
    }
}
