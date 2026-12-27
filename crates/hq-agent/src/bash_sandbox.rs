//! OS sandbox for the `bash` tool: bubblewrap on Linux, sandbox-exec on
//! macOS. The policy checks in `bash_policy` and governance stay as defense
//! in depth; this is the layer that holds when a command slips past them.
//! Behaviour and failure modes: docs/security/BASH_SANDBOX.md.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use hq_core::config::{BashConfig, BashSandboxMode};
use tracing::warn;

/// Files under `~/.ssh` that clients need and that hold no private key.
const SSH_PUBLIC_FILES: &[&str] = &["known_hosts", "config", "authorized_keys"];

/// HQ key files and the default config location, masked even when
/// `HQ_CONFIG_PATH` points the daemon somewhere else.
const HQ_KEY_FILES: &[&str] = &[
    ".hq/config.yaml",
    // The sign-in `hq web` mints for an open bind: a bearer token for the owner's web app.
    ".hq/web.token",
    ".hq/wallet.enc",
    ".hq/seed.enc",
    ".hq/secret.key",
    ".hq/hq-signing.keychain-db",
    ".hq/signing.keychain",
    // The private plane's secrets: the hub's key and the devices' preshared keys, and the userspace
    // tunnel's key and join text (a preshared key).
    ".hq/net/hub.key",
    ".hq/net/peers.toml",
    ".hq/tunnel/key",
    ".hq/tunnel/join.conf",
];

/// Directories a command may not see into at all, because what they hold acts as HQ: the built-in
/// host's `operator.token`, `host.sock` and `agent.sock` (`run/host`; a connection there starts any
/// process outside this sandbox), the ssh multiplex sockets to other machines (`run/ssh`, each an
/// open login), this device's pairing identity (`bridge`) and a standby's copy of the hub's vault
/// (`standby-copy`). Bubblewrap mounts an empty tmpfs over each; Seatbelt denies reading them and connecting to the sockets inside.
const HQ_HIDDEN_DIRS: &[&str] = &[
    ".hq/run",
    ".hq/bridge",
    ".hq/desktop/terminals",
    ".hq/standby-copy",
];

/// Directories whose contents decide who the machine trusts on the private plane (the hub's
/// devices, the tunnel's hub and its serve and reach maps). A command may read them but not change
/// them: a write through bash would move the trust root without the owner.
const HQ_READONLY_DIRS: &[&str] = &[".hq/net", ".hq/tunnel"];

/// Where this machine keeps the signing keys it uses to call a host's TCP gate, and the file that
/// lists which keys may call this machine's gate.
const HQ_GATE_KEY_DIR: &str = ".hq/gate";

/// Where `scripts/install-hq.sh` and the default self-update config put `hq`, relative to
/// HOME. `/usr/local/bin/hq` is often a symlink to it, and HOME is writable.
const DEFAULT_INSTALL_PATH: &str = "bin/hq";
const HQ_GATE_AUTHORIZED_KEYS: &str = ".hq/gate_authorized_keys";

const DOCKER_SOCKETS: &[&str] = &["/var/run/docker.sock", "/run/docker.sock"];

/// Relative to `XDG_RUNTIME_DIR`.
const RUNTIME_SOCKETS: &[&str] = &["systemd/private", "bus", "docker.sock"];

/// Always-writable scratch roots, besides HOME, the cwd and TMPDIR.
const SCRATCH_ROOTS: &[&str] = &["/tmp", "/var/tmp"];

/// macOS per-user temp and cache roots that toolchains write to.
const MACOS_SCRATCH_ROOTS: &[&str] = &["/private/tmp", "/private/var/folders", "/dev"];

/// Where macOS ships sandbox-exec.
const SANDBOX_EXEC_PATH: &str = "/usr/bin/sandbox-exec";

/// Resolved `governance.bash` settings plus the session's writable roots.
#[derive(Debug, Clone)]
pub struct BashSettings {
    pub env_passthrough: Vec<String>,
    pub sandbox: BashSandboxMode,
    pub network: bool,
    /// Extra writable roots (vault, working dir) on top of HOME, cwd and tmp.
    pub writable_paths: Vec<PathBuf>,
    /// Leave only scratch space writable: no HOME, cwd or extra roots. Used by
    /// sessions that may look at the machine but never change it.
    pub read_only: bool,
    /// The session's vault: its `_data` is hidden and the folders HQ loads are read-only.
    pub vault: Option<PathBuf>,
    /// A folder allow for this one command: the shell may write only here (and to scratch space),
    /// not to HOME, and always runs sandboxed whatever `sandbox` says. See [`Self::confined_to`].
    pub confined_to: Option<Vec<PathBuf>>,
    /// The owner's Skip permissions switch covers this one command. See [`Self::free`].
    pub free: bool,
}

impl Default for BashSettings {
    fn default() -> Self {
        Self::from_config(&BashConfig::default(), Vec::new())
    }
}

impl BashSettings {
    pub fn from_config(config: &BashConfig, writable_paths: Vec<PathBuf>) -> Self {
        Self {
            env_passthrough: config.env_passthrough.clone(),
            sandbox: config.sandbox,
            network: config.network,
            writable_paths,
            read_only: false,
            vault: None,
            confined_to: None,
            free: false,
        }
    }

    /// These settings for one command run while Skip permissions is on: it may write anywhere, use
    /// the owner's own logins and the devices plugged in. HQ's own keys, sockets, database and
    /// binary stay shut, and a look-only or folder-bound shell stays as it is.
    pub fn free(&self) -> Self {
        Self {
            free: !self.read_only && self.confined_to.is_none(),
            ..self.clone()
        }
    }

    /// These settings for one command the owner allowed inside `roots` (a folder allow): the
    /// sandbox is required, the first folder is the working directory, and nothing but the folders
    /// and scratch space is writable. Narrower than the session's own settings in every respect.
    pub fn confined_to(&self, roots: Vec<PathBuf>) -> Self {
        Self {
            sandbox: BashSandboxMode::Required,
            confined_to: Some(roots),
            free: false,
            ..self.clone()
        }
    }

    /// The vault whose machinery this shell must not reach (see [`VaultLayout`]).
    pub fn with_vault(mut self, vault: &Path) -> Self {
        self.vault = Some(vault.to_path_buf());
        self
    }

    /// Investigation-only shell: always sandboxed (a missing backend refuses
    /// the command), no network, nothing durable writable.
    pub fn read_only(config: &BashConfig) -> Self {
        Self {
            sandbox: BashSandboxMode::Required,
            network: false,
            read_only: true,
            ..Self::from_config(config, Vec::new())
        }
    }
}

/// Everything a sandbox backend needs, gathered once per command.
#[derive(Debug, Clone)]
pub struct SandboxContext {
    /// Investigation-only: also closes local IPC and the programs that start other apps.
    pub read_only: bool,
    pub cwd: PathBuf,
    pub writable: Vec<PathBuf>,
    pub masked_files: Vec<PathBuf>,
    /// Files inside a writable root that must stay read-only (persistence
    /// targets such as `~/.ssh/authorized_keys`).
    pub readonly_files: Vec<PathBuf>,
    /// Directories inside a writable root that must stay read-only, with everything in them.
    pub readonly_dirs: Vec<PathBuf>,
    /// Directories hidden whole (see [`HQ_HIDDEN_DIRS`]).
    pub hidden_dirs: Vec<PathBuf>,
    /// Unix sockets inside `hidden_dirs`. Seatbelt checks a socket connect as network, not as a file
    /// read, so each needs its own rule there.
    pub hidden_sockets: Vec<PathBuf>,
    pub network: bool,
}

impl SandboxContext {
    /// Context for this process: HOME, cwd and tmp are writable, credential
    /// files are masked.
    pub fn for_process(settings: &BashSettings) -> Self {
        let home = dirs::home_dir();
        let mut cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        let mut writable: Vec<PathBuf> = Vec::new();
        if let Some(roots) = &settings.confined_to {
            writable.extend(roots.iter().cloned());
            if let Some(first) = roots.first() {
                cwd = first.clone();
            }
        } else if settings.free {
            writable.push(PathBuf::from("/"));
        } else if !settings.read_only {
            writable.extend(home.iter().cloned());
            writable.push(cwd.clone());
            writable.extend(settings.writable_paths.iter().cloned());
        }
        writable.push(std::env::temp_dir());
        writable.extend(SCRATCH_ROOTS.iter().map(PathBuf::from));
        let vault = settings.vault.as_deref().map(VaultLayout::prepare);
        let mut hidden = hidden_dirs(home.as_deref());
        let mut readonly = readonly_dirs(home.as_deref());
        if let Some(vault) = &vault {
            hidden.push(vault.data.clone());
            readonly.extend(vault.loaded.iter().cloned());
        }
        readonly.extend(web_ui_dirs(home.as_deref()));
        let hidden = outermost(existing_canonical(hidden));
        let (mut masked, mut kept) = (
            masked_files(home.as_deref()),
            readonly_files(home.as_deref()),
        );
        if settings.free {
            let ssh = home.as_deref().map(|h| h.join(".ssh"));
            let owners = |p: &PathBuf| ssh.as_ref().is_some_and(|dir| p.starts_with(dir));
            let sockets = control_sockets();
            masked.retain(|p| !owners(p) && !sockets.contains(p));
            kept.retain(|p| !owners(p));
        }
        Self {
            read_only: settings.read_only,
            cwd,
            writable: existing_canonical(writable),
            masked_files: existing_canonical(masked),
            readonly_files: existing_canonical(kept),
            readonly_dirs: existing_canonical(readonly),
            hidden_dirs: hidden.clone(),
            hidden_sockets: sockets_under(&hidden),
            network: settings.network,
        }
    }
}

/// Files a sandboxed command must never read. Deliberately short: masking
/// something a CLI depends on (gh's hosts.yml, gws config, here.now
/// credentials) would break that CLI, and governance already denies those
/// paths to the agent's own tools.
fn masked_files(home: Option<&Path>) -> Vec<PathBuf> {
    let mut files = hq_config_files();
    // The backup key file named in the config: it opens every backup, and a backup may
    // hold config.yaml (`hq restore --config-out` would hand back what is masked above).
    files.extend(hq_core::config::protected::registered().secret);
    files.extend(control_sockets());
    if let Some(home) = home {
        files.extend(HQ_KEY_FILES.iter().map(|rel| home.join(rel)));
        files.extend(ssh_private_keys(&home.join(".ssh")));
        files.extend(gate_key_files(&home.join(HQ_GATE_KEY_DIR)));
    }
    files
}

/// Files that stay readable but must not be written, since a write would give
/// the agent a foothold that outlives the sandbox.
fn readonly_files(home: Option<&Path>) -> Vec<PathBuf> {
    // The self-update install paths: `hq self-apply` checks the binary it installs,
    // but a write here would replace the binary the daemon runs without it.
    let mut files = hq_core::config::protected::registered().readonly;
    let Some(home) = home else {
        return files;
    };
    files.push(home.join(HQ_GATE_AUTHORIZED_KEYS));
    files.push(home.join(DEFAULT_INSTALL_PATH));
    // Where the installers put `hq`, and the binary this process is: HQ runs it again outside
    // every sandbox, so a write here is code that outlives this one.
    files.push(home.join(LOCAL_INSTALL_PATH));
    files.extend(std::env::current_exe().ok());
    if let Ok(entries) = std::fs::read_dir(home.join(".ssh")) {
        files.extend(
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && is_authorized_keys(p)),
        );
    }
    files
}

/// Where the installers put `hq` besides `~/bin/hq` (install.sh and npx default to this).
const LOCAL_INSTALL_PATH: &str = ".local/bin/hq";

/// The vault folders a shell must leave alone. `_data` (the database every credential is checked
/// against, and keys) is hidden; the folders HQ loads into its own sessions are read-only.
pub struct VaultLayout {
    pub data: PathBuf,
    pub loaded: Vec<PathBuf>,
}

/// Every spelling HQ loads from, existing or not (the comparison in governance folds case).
const VAULT_LOADED_DIRS: &[&str] = &[
    "_system",
    "_threads",
    "skills",
    "Skills",
    "_skills",
    "_commands",
    "Agents",
    "agents",
    "_agents",
    "_mailboxes",
];

impl VaultLayout {
    /// The layout for `vault`, creating the loaded folders a shell could otherwise create and
    /// fill (a read-only bind needs something to bind). `skills` is made only when no spelling of
    /// it exists, since `hq_core::skills_dir` prefers `skills` over a legacy `Skills`.
    pub fn prepare(vault: &Path) -> Self {
        if vault.join("_system").is_dir() {
            for dir in ["_commands", "_mailboxes", "Agents"] {
                let _ = std::fs::create_dir_all(vault.join(dir));
            }
            if !["skills", "Skills", "_skills"]
                .iter()
                .any(|d| vault.join(d).is_dir())
            {
                let _ = std::fs::create_dir_all(vault.join("skills"));
            }
        }
        Self {
            data: vault.join(hq_vault::rel_path::DATA_FOLDER),
            loaded: VAULT_LOADED_DIRS.iter().map(|d| vault.join(d)).collect(),
        }
    }
}

/// The web UI HQ serves from disk: its script runs at HQ's origin with the owner's sign-in.
fn web_ui_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
        dirs.push(PathBuf::from(data).join("agent-hq").join("web"));
    }
    if let Some(home) = home {
        dirs.push(home.join(".local/share/agent-hq/web"));
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        dirs.push(exe_dir.join("web"));
    }
    dirs
}

/// [`HQ_HIDDEN_DIRS`] under HOME, plus the host's directory wherever `HQ_HOST_DIR` moved it.
fn hidden_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = home
        .map(|home| HQ_HIDDEN_DIRS.iter().map(|rel| home.join(rel)).collect())
        .unwrap_or_default();
    // A misconfigured value that holds HOME would hide the whole home directory.
    let host_dir = hq_core::config::native_host_dir();
    if !home.is_some_and(|h| h.starts_with(&host_dir)) {
        dirs.push(host_dir);
    }
    // Beside the config, which is not under `~/.hq` when `HQ_CONFIG_PATH` moved it.
    dirs.push(hq_core::config::HqConfig::standby_copy_dir());
    dirs
}

/// Drops every directory that sits inside another one in the list: hiding the outer one hides it.
fn outermost(dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        if !out.iter().any(|kept| dir.starts_with(kept)) {
            out.retain(|kept| !kept.starts_with(&dir));
            out.push(dir);
        }
    }
    out
}

/// How deep [`sockets_under`] looks: `run/host/<sock>` and `run/ssh/<sock>` sit two levels down.
const HIDDEN_SOCKET_DEPTH: usize = 3;

/// Unix sockets under `dirs`, a few levels deep, without following links.
fn sockets_under(dirs: &[PathBuf]) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if is_socket(&kind) {
                out.push(entry.path());
            } else if kind.is_dir() && depth > 1 {
                walk(&entry.path(), depth - 1, out);
            }
        }
    }
    let mut out = Vec::new();
    for dir in dirs {
        walk(dir, HIDDEN_SOCKET_DEPTH, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(unix)]
fn is_socket(kind: &std::fs::FileType) -> bool {
    std::os::unix::fs::FileTypeExt::is_socket(kind)
}

#[cfg(not(unix))]
fn is_socket(_kind: &std::fs::FileType) -> bool {
    false
}

fn readonly_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    home.map(|home| HQ_READONLY_DIRS.iter().map(|rel| home.join(rel)).collect())
        .unwrap_or_default()
}

fn is_authorized_keys(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("authorized_keys"))
}

/// The HQ config, its backups, `*.env` files and sign-in files beside it.
fn hq_config_files() -> Vec<PathBuf> {
    let config = hq_core::config::HqConfig::config_read_path();
    let mut files = vec![config.clone(), hq_core::approval_key::key_path()];
    let (Some(dir), Some(name)) = (config.parent(), config.file_name()) else {
        return files;
    };
    let name = name.to_string_lossy().into_owned();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return files;
    };
    for entry in entries.flatten() {
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        let is_backup = entry_name.starts_with(&name);
        let is_secret = hq_core::config::holds_secrets_beside_config(&entry_name);
        if (is_backup || is_secret) && entry.path().is_file() {
            files.push(entry.path());
        }
    }
    files
}

/// Sockets that hand out control of the host: the container runtime and the
/// systemd user manager. A masked path reads as an empty file, so connecting fails.
fn control_sockets() -> Vec<PathBuf> {
    let mut sockets: Vec<PathBuf> = DOCKER_SOCKETS.iter().map(PathBuf::from).collect();
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        let runtime = PathBuf::from(runtime);
        sockets.extend(RUNTIME_SOCKETS.iter().map(|rel| runtime.join(rel)));
    }
    sockets
}

fn ssh_private_keys(ssh_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(ssh_dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let public =
                name.ends_with(".pub") || SSH_PUBLIC_FILES.iter().any(|f| name.starts_with(f));
            !public
        })
        .collect()
}

/// Every file in the gate key directory: each is a private signing key.
fn gate_key_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect()
}

fn existing_canonical(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = paths
        .into_iter()
        .filter_map(|p| p.canonicalize().ok())
        .collect();
    out.sort();
    out.dedup();
    // Parents first, so a bind of a nested root is not shadowed by its parent.
    out.sort_by_key(|p| p.components().count());
    out
}

/// A sandbox program available on this host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Backend {
    Bwrap(PathBuf),
    SandboxExec(PathBuf),
}

/// How the bash tool should start one command.
#[derive(Debug)]
pub enum Launch {
    Direct,
    Wrapped {
        program: PathBuf,
        args: Vec<OsString>,
    },
    Refused(String),
}

/// Decide how to launch `command` under `settings`.
pub fn plan_launch(settings: &BashSettings, command: &str) -> Launch {
    plan_launch_with(settings, command, available_backend_for(settings.network))
}

/// `plan_launch` with the probed backend injected.
pub fn plan_launch_with(
    settings: &BashSettings,
    command: &str,
    backend: Option<&Backend>,
) -> Launch {
    if settings.sandbox == BashSandboxMode::Off {
        return Launch::Direct;
    }
    match backend {
        Some(backend) => wrap(backend, &SandboxContext::for_process(settings), command),
        None if settings.sandbox == BashSandboxMode::Required => {
            Launch::Refused(REFUSAL_NO_SANDBOX.to_string())
        }
        None => Launch::Direct,
    }
}

/// What a shell command is told where none can run. It names the ways that work from here, never a
/// setting: the sandbox stays required, and sending the owner to a config file is a dead end on a
/// phone.
pub const REFUSAL_NO_SANDBOX: &str = "`bash` cannot run on this device: HQ runs shell commands \
    only inside a sandbox and this device has none (a phone never does). Do it another way: \
    `host_run` runs a command on a connected computer (`host_list` shows which are on), \
    `web_fetch` gets something from the web, and the file and vault tools read, write and edit \
    here. Do not ask the owner to change a setting or to run it by hand.";

/// What the sandbox settings mean on this host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxStatus {
    /// Every command runs wrapped.
    Active(String),
    /// Sandbox disabled by the operator.
    Disabled,
    /// No backend and `required`: bash is refused, so no session is given it.
    Refusing,
    /// No backend and `best_effort`: bash runs unwrapped.
    Unwrapped,
}

pub fn sandbox_status(settings: &BashSettings, backend: Option<&Backend>) -> SandboxStatus {
    match (settings.sandbox, backend) {
        (BashSandboxMode::Off, _) => SandboxStatus::Disabled,
        (_, Some(Backend::Bwrap(_))) => SandboxStatus::Active("bubblewrap".into()),
        (_, Some(Backend::SandboxExec(_))) => SandboxStatus::Active("sandbox-exec".into()),
        (BashSandboxMode::Required, None) => SandboxStatus::Refusing,
        (BashSandboxMode::BestEffort, None) => SandboxStatus::Unwrapped,
    }
}

impl SandboxStatus {
    /// Doctor label (`ok`, `warn`, `FAIL`) and one explanatory line.
    pub fn describe(&self) -> (&'static str, String) {
        match self {
            Self::Active(name) => ("ok", format!("bash commands run inside {name}")),
            Self::Disabled => (
                "warn",
                "governance.bash.sandbox is `off`: bash commands run with no isolation".into(),
            ),
            Self::Refusing => (
                "FAIL",
                "no sandbox backend on this host, so chats and helpers here get no bash tool. \
                 Install bubblewrap (Linux), or set governance.bash.sandbox to `best_effort` \
                 or `off` in the HQ config to run unwrapped"
                    .into(),
            ),
            Self::Unwrapped => (
                "warn",
                "no sandbox backend on this host and governance.bash.sandbox is `best_effort`: \
                 bash commands run with the env allowlist and policy checks only"
                    .into(),
            ),
        }
    }
}

/// Probe-backed status for the current host, for `hq doctor`.
pub fn host_sandbox_status(settings: &BashSettings) -> SandboxStatus {
    sandbox_status(settings, available_backend_for(settings.network))
}

/// When bash is being refused, log an error and file one owner notification
/// for this boot (`boot_id` keeps it once per start, not once ever). Returns
/// whether the sandbox is refusing.
pub fn report_refusal(
    settings: &BashSettings,
    backend: Option<&Backend>,
    db: &hq_db::Database,
    boot_id: &str,
) -> anyhow::Result<bool> {
    if sandbox_status(settings, backend) != SandboxStatus::Refusing {
        return Ok(false);
    }
    let body = format!("{}.", SandboxStatus::Refusing.describe().1);
    tracing::error!("bash sandbox: {body}");
    let item = hq_core::types::ValueItem::new(
        "bash-sandbox",
        hq_core::types::ValueKind::ActionNeeded,
        "Agent shell commands are disabled: no sandbox on this host",
        body,
    )
    .with_dedup_key(format!("bash-sandbox-refusing-{boot_id}"));
    hq_db::value_items::emit(db, &item)?;
    Ok(true)
}

/// One loud warning per process when the sandbox is not protecting bash.
pub fn warn_if_unprotected_once(settings: &BashSettings) {
    static WARNED: OnceLock<()> = OnceLock::new();
    let status = host_sandbox_status(settings);
    if matches!(status, SandboxStatus::Active(_)) {
        return;
    }
    WARNED.get_or_init(|| warn!("bash sandbox: {}", status.describe().1));
}

pub fn wrap(backend: &Backend, ctx: &SandboxContext, command: &str) -> Launch {
    match backend {
        Backend::Bwrap(program) => Launch::Wrapped {
            program: program.clone(),
            args: bwrap_args(ctx, command),
        },
        Backend::SandboxExec(program) => Launch::Wrapped {
            program: program.clone(),
            args: vec![
                "-p".into(),
                seatbelt_profile(ctx).into(),
                "bash".into(),
                "-c".into(),
                command.into(),
            ],
        },
    }
}

/// Mark this process non-dumpable on Linux, once. Same-uid processes (every
/// bash child) then lose `/proc/<pid>/environ` and `ps e` on the daemon,
/// which still holds the provider keys the env allowlist keeps from them.
/// Children regain dumpability on exec, so their own tools are unaffected.
/// A no-op elsewhere; on macOS `ps eww` of the daemon stays readable.
pub fn hide_process_environment() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(set_non_dumpable);
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn set_non_dumpable() {
    // SAFETY: PR_SET_DUMPABLE takes plain integer arguments and touches no
    // memory owned by Rust.
    let rc = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
    if rc != 0 {
        warn!("could not mark the process non-dumpable; bash children can read its environment");
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn set_non_dumpable() {}

/// The working sandbox backend on this host, probed once per process.
pub fn available_backend() -> Option<&'static Backend> {
    available_backend_for(true)
}

/// Like [`available_backend`], probing the same flags the real argv will use,
/// so a container that cannot `--unshare-net` counts as unavailable when the
/// network is meant to be off.
pub fn available_backend_for(network: bool) -> Option<&'static Backend> {
    static WITH_NET: OnceLock<Option<Backend>> = OnceLock::new();
    static NO_NET: OnceLock<Option<Backend>> = OnceLock::new();
    let cell = if network { &WITH_NET } else { &NO_NET };
    cell.get_or_init(|| probe_backend(network)).as_ref()
}

fn bwrap_probe_args(network: bool) -> Vec<&'static str> {
    let mut args = vec![
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--unshare-pid",
    ];
    if !network {
        args.push("--unshare-net");
    }
    args.push("true");
    args
}

fn probe_backend(network: bool) -> Option<Backend> {
    if cfg!(target_os = "macos") {
        let program = PathBuf::from(SANDBOX_EXEC_PATH);
        let ok = run_probe(
            &program,
            &["-p", "(version 1)(allow default)", "/usr/bin/true"],
        );
        return ok.then_some(Backend::SandboxExec(program));
    }
    let program = which::which("bwrap").ok()?;
    // A present binary is not enough: user namespaces may be disabled.
    let probe = bwrap_probe_args(network);
    run_probe(&program, &probe).then_some(Backend::Bwrap(program))
}

fn run_probe(program: &Path, args: &[&str]) -> bool {
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// bubblewrap argv: read-only root, fresh /dev and /proc in a new pid
/// namespace (so the daemon's `/proc/<pid>/environ` is out of reach),
/// writable roots bound back in, credential files masked with /dev/null.
pub fn bwrap_args(ctx: &SandboxContext, command: &str) -> Vec<OsString> {
    // A command the owner's switch covers may write anywhere and reach what is plugged in. The root
    // is bound first and once, so it does not cover the fresh /proc again.
    let everywhere = ctx.writable.iter().any(|d| d == Path::new("/"));
    let dev: &[&str] = match everywhere {
        true => &["--bind", "/", "/", "--dev-bind", "/dev", "/dev"],
        false => &["--ro-bind", "/", "/", "--dev", "/dev"],
    };
    let mut args: Vec<OsString> = dev
        .iter()
        .chain(&[
            "--proc",
            "/proc",
            "--unshare-pid",
            "--die-with-parent",
            "--new-session",
        ])
        .map(OsString::from)
        .collect();
    for dir in ctx.writable.iter().filter(|d| *d != Path::new("/")) {
        args.extend(["--bind".into(), dir.into(), dir.into()]);
    }
    for path in ctx.readonly_dirs.iter().chain(&ctx.readonly_files) {
        args.extend(["--ro-bind".into(), path.into(), path.into()]);
    }
    if !ctx.network {
        args.push("--unshare-net".into());
    }
    for file in &ctx.masked_files {
        args.extend(["--ro-bind".into(), "/dev/null".into(), file.into()]);
    }
    // After every bind, so neither a writable HOME nor the read-only root shows them again.
    for dir in &ctx.hidden_dirs {
        args.extend(["--tmpfs".into(), dir.into()]);
    }
    args.extend(["--chdir".into(), ctx.cwd.clone().into()]);
    args.extend(["bash".into(), "-c".into(), command.into()]);
    args
}

/// sandbox-exec profile: writes only under the writable roots, masked files
/// unreadable, and outbound IP denied when the network is off.
pub fn seatbelt_profile(ctx: &SandboxContext) -> String {
    let writable: Vec<String> = ctx
        .writable
        .iter()
        .map(|p| format!("(subpath {})", sbpl_string(p)))
        .chain(
            MACOS_SCRATCH_ROOTS
                .iter()
                .map(|p| format!("(subpath \"{p}\")")),
        )
        .collect();
    let mut profile = format!(
        "(version 1)(allow default)(deny file-write*)(allow file-write* {})",
        writable.join(" ")
    );
    if !ctx.readonly_files.is_empty() {
        let files: Vec<String> = ctx
            .readonly_files
            .iter()
            .map(|p| format!("(literal {})", sbpl_string(p)))
            .collect();
        profile.push_str(&format!("(deny file-write* {})", files.join(" ")));
    }
    if !ctx.readonly_dirs.is_empty() {
        let dirs: Vec<String> = ctx
            .readonly_dirs
            .iter()
            .map(|p| format!("(subpath {})", sbpl_string(p)))
            .collect();
        profile.push_str(&format!("(deny file-write* {})", dirs.join(" ")));
    }
    if !ctx.masked_files.is_empty() {
        let masked: Vec<String> = ctx
            .masked_files
            .iter()
            .map(|p| format!("(literal {})", sbpl_string(p)))
            .collect();
        profile.push_str(&format!(
            "(deny file-read* file-write* {})",
            masked.join(" ")
        ));
    }
    if !ctx.hidden_dirs.is_empty() {
        let dirs: Vec<String> = ctx
            .hidden_dirs
            .iter()
            .map(|p| format!("(subpath {})", sbpl_string(p)))
            .collect();
        profile.push_str(&format!("(deny file-read* file-write* {})", dirs.join(" ")));
    }
    if !ctx.hidden_sockets.is_empty() {
        let sockets: Vec<String> = ctx
            .hidden_sockets
            .iter()
            .map(|p| format!("(remote unix-socket (path-literal {}))", sbpl_string(p)))
            .collect();
        profile.push_str(&format!("(deny network-outbound {})", sockets.join(" ")));
    }
    if !ctx.network {
        profile.push_str("(deny network-outbound (remote ip))");
    }
    if ctx.read_only {
        // Unix sockets (launchd, ssh-agent, docker) stay open under the rule above.
        profile.push_str("(deny network*)");
        let programs: Vec<String> = READ_ONLY_DENIED_PROGRAMS
            .iter()
            .map(|p| format!("(literal \"{p}\")"))
            .collect();
        profile.push_str(&format!("(deny process-exec {})", programs.join(" ")));
        // A copied launcher in scratch space would dodge the list above, so nothing writable may be run.
        let scratch: Vec<String> = ctx
            .writable
            .iter()
            .map(|p| format!("(subpath {})", sbpl_string(p)))
            .chain(
                MACOS_SCRATCH_ROOTS
                    .iter()
                    .map(|p| format!("(subpath \"{p}\")")),
            )
            .collect();
        profile.push_str(&format!("(deny process-exec {})", scratch.join(" ")));
    }
    profile
}

/// Programs that start other apps or change another process's settings, which a read-only shell has no use for.
const READ_ONLY_DENIED_PROGRAMS: &[&str] = &[
    "/bin/launchctl",
    "/usr/bin/launchctl",
    "/usr/bin/open",
    "/usr/bin/osascript",
    "/usr/bin/defaults",
    "/usr/bin/security",
    "/usr/bin/screencapture",
    "/usr/bin/say",
    "/usr/bin/shortcuts",
    "/usr/bin/automator",
];

fn sbpl_string(path: &Path) -> String {
    let raw = path.to_string_lossy();
    format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests;
