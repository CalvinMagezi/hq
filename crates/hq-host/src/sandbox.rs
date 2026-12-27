//! Turns a sandbox request into the wrapped command line of one agent: the
//! egress listener it may connect to, the paths it may touch, and the proxy
//! variables that make its HTTP clients use the listener.

use crate::egress::Egress;
use crate::error::HostError;
use crate::linked_git::{linked_git_dirs, linked_protected, linked_readable, linked_writable};
use crate::proxy_env::{JAVA_OPTIONS_ENV, java_proxy_options, rules};
use crate::sandbox_accounts::{
    ClaudeConfig, DEFAULT_CLAUDE_DIR, claude_config, codex_home, other_codex_seats,
};
use crate::server;
use hq_sandbox::{
    AgentSandbox, Backend, HiddenDir, Network, ReadRestriction, Relay, backend, canonical, wrap,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

mod command;
mod links;
mod logins;
pub(crate) use command::{Opening, make_protected, seal_command, wall_command};
use links::{parent_is_real, pinned_parents, through_a_link_in, with_link_targets};
pub(crate) use logins::{SECRET_HOME_DIRS, SECRET_HOME_FILES};

/// HQ's own directory under HOME, which no setting reveals.
pub(crate) const HQ_HOME_DIR: &str = ".hq";
/// What an agent may read under HOME. Everything else there is unreadable, so a
/// token or note the operator keeps in some other directory cannot be read and
/// sent to an allowed host. Tool installs, shell and git configuration, and the
/// agent's own state are listed; `agent_host.sandbox.readable` adds more.
const HOME_READABLE: &[&str] = &[
    ".local",
    ".cache",
    ".config",
    ".cargo",
    ".rustup",
    ".nvm",
    ".npm",
    ".bun",
    ".volta",
    ".pyenv",
    ".asdf",
    ".deno",
    ".gitconfig",
    ".gitignore_global",
    ".terminfo",
    ".zshenv",
    ".zprofile",
    ".zshrc",
    ".zlogin",
    ".bashrc",
    ".bash_profile",
    ".profile",
    ".inputrc",
    ".oh-my-zsh",
    "Library/Caches",
    "Library/Preferences",
    "Library/Keychains",
];
/// Where other people's files live, which an agent has no reason to read: other
/// users' home directories and external volumes. What the agent is allowed
/// under HOME or in its project stays readable.
#[cfg(target_os = "macos")]
const OUTER_READ_ROOTS: &[&str] = &["/Users", "/Volumes"];
/// Shared files other users deliberately leave for everyone.
#[cfg(target_os = "macos")]
const OUTER_READ_SHARED: &[&str] = &["/Users/Shared"];

/// Other Claude profiles (`~/.claude-<name>`) hold their own logins.
const OTHER_PROFILE_PREFIX: &str = ".claude-";
/// Files and directories the operator's own tools run code from later, outside
/// the sandbox. Writable roots must not let an agent plant anything in them.
/// Inside the Claude config directory (`~/.claude`, or the profile's `CLAUDE_CONFIG_DIR`).
const CLAUDE_DIR_READONLY_FILES: &[&str] =
    &["settings.json", "settings.local.json", ".claude.json"];
const CLAUDE_DIR_READONLY_DIRS: &[&str] = &["hooks"];
pub(crate) const PROJECT_READONLY: &[&str] = &[
    ".git/hooks",
    ".git/config",
    ".mcp.json",
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".claude/hooks",
];
/// The folders those sit in, which must stay where they are.
const PROJECT_PINNED: &[&str] = &[".git", ".claude"];
/// The open profile's one guard on writes: what the operator's own tools run
/// from later, outside the sandbox, and so what an agent could plant code in to
/// get past the wall around HQ's directory. Nothing an agent needs for
/// development lives here. Files that do not exist are skipped under bubblewrap;
/// the directories are made before the launch so their rule applies (see
/// `make_missing`). The `hq` binary in the two places HQ's installers put it is
/// here too: HQ's daemon and host run it outside the sandbox. HQ adds its own
/// further paths through [`HqPaths`].
const OPEN_READONLY_HOME_FILES: &[&str] = &[
    ".local/bin/hq",
    "bin/hq",
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".profile",
    ".zshenv",
    ".zprofile",
    ".zshrc",
    ".zlogin",
    ".zlogout",
    ".gitconfig",
];
const OPEN_READONLY_HOME_DIRS: &[&str] = &[
    ".config/git",
    ".config/autostart",
    ".config/systemd/user",
    "Library/LaunchAgents",
];
/// Ways out of Seatbelt: starting an app outside it, or scheduling one.
pub(crate) const DENIED_PROGRAMS: &[&str] = &[
    "/usr/bin/open",
    "/usr/bin/osascript",
    "/bin/launchctl",
    "/usr/bin/launchctl",
];
/// The strict profile also denies DNS: names are resolved by its proxy, so a
/// lookup from inside could only be a way to carry data out.
pub(crate) const DENIED_SERVICES: &[&str] = &[
    "com.apple.coreservices.launchservicesd",
    "com.apple.dnssd.service",
];
/// The open profile resolves names itself, so DNS stays; the launcher stays denied.
const DENIED_SERVICES_OPEN: &[&str] = &["com.apple.coreservices.launchservicesd"];
/// What Claude Code needs to write under HOME, besides the project.
/// `~/.claude.json` is deliberately not writable: it holds MCP server commands the
/// operator's own Claude runs later. The host records trust for the project itself.
/// Where each coding agent keeps its own login, history and logs under HOME. An
/// agent may write only its own: the others stay unreadable to it. (Claude Code is
/// handled separately because a launch profile can move its directory.)
const AGENT_STATE_DIRS: &[(&str, &[&str])] = &[
    ("agy", &[".gemini"]),
    ("antigravity", &[".gemini"]),
    ("codex", &[".codex"]),
    ("cursor", &[".cursor", ".config/cursor"]),
    (
        "opencode",
        &[
            ".config/opencode",
            ".local/share/opencode",
            ".local/state/opencode",
        ],
    ),
    ("copilot", &[".copilot", ".config/github-copilot"]),
    ("kimi", &[".kimi"]),
    ("qwen", &[".qwen"]),
    ("pi", &[".pi"]),
    // General-purpose agents keep their config, skills and memory here.
    ("hermes", &[".hermes"]),
    ("openclaw", &[".openclaw"]),
];
/// Hosts an agent needs to sign in and reach its own models, over HTTPS. HQ sends
/// the Anthropic API for every launch; these cover the others, so a launch does not
/// fail on a login the user already has. Only the first row has been run against
/// the real CLI. Agents that talk to whichever model provider the user configures
/// (opencode, kimi, qwen) are left to `agent_host.sandbox.allow_domains`.
const AGENT_DEFAULT_ALLOW: &[(&str, &[&str])] = &[
    (
        "agy",
        &[
            "oauth2.googleapis.com",
            "www.googleapis.com",
            "cloudcode-pa.googleapis.com",
            "daily-cloudcode-pa.googleapis.com",
            "generativelanguage.googleapis.com",
            "play.googleapis.com",
            "antigravity-unleash.goog",
            "accounts.google.com",
            "lh3.googleusercontent.com",
        ],
    ),
    (
        "codex",
        &["api.openai.com", "auth.openai.com", "chatgpt.com"],
    ),
    ("cursor", &["*.cursor.sh"]),
    (
        "copilot",
        &["*.githubcopilot.com", "api.github.com", "github.com"],
    ),
    ("pi", &["pi.dev", "generativelanguage.googleapis.com"]),
];
const HOME_WRITABLE: &[&str] = &[".cache", "Library/Caches"];
/// Temporary directories every agent shares on macOS (Seatbelt lists them writable).
const TMP_ROOTS: &[&str] = &["/tmp", "/var/tmp", "/var/folders", "/dev"];
/// What bubblewrap gives each agent a private empty copy of instead: the shared
/// temporary directories, and /run, where the system's own sockets live.
pub(crate) const PRIVATE_TMP_ROOTS: &[&str] = &["/tmp", "/var/tmp", "/run"];
/// Sockets that hand out control of the machine outside every namespace: the
/// container runtime and the user's systemd manager and session bus. The open
/// profile shares `/run`, so each is masked (see `control_sockets`). Mirrors
/// `hq_agent::bash_sandbox`, which masks the same for HQ's own bash tool.
const DOCKER_SOCKETS: &[&str] = &["/var/run/docker.sock", "/run/docker.sock"];
/// Relative to `XDG_RUNTIME_DIR` (`/run/user/<uid>`), beside the SSH, gpg and
/// keyring sockets that coding work needs, which stay reachable.
const RUNTIME_SOCKETS: &[&str] = &["systemd/private", "bus", "docker.sock"];
const NODE_PROXY_SWITCH: &str = "NODE_USE_ENV_PROXY";
const PROXY_ENV_NAMES: &[&str] = &["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"];
/// The vault folder that holds HQ's database (sign-in tokens, approvals, paired
/// devices) and its keys (TLS, web push).
const VAULT_PRIVATE_DIRS: &[&str] = &["_data"];
/// Vault folders HQ reads back into its own sessions as instructions, messages or
/// history: identity and profiles, chat threads, agent definitions (`Agents`, and
/// `_agents` that `hq agents` lists), skills, slash commands, agent mailboxes (a
/// file in `_mailboxes/relay` is acted on as a request), pinned maps and plans,
/// and the memory index. An agent may read them but not change them. Every folder
/// in `hq_vault::rel_path::INSTRUCTION_FOLDERS` and `PRIVATE_FOLDERS` is here or
/// hidden (`_data`); a test in `hq-cli` keeps it that way.
pub const VAULT_READONLY_DIRS: &[&str] = &[
    "_system",
    "_threads",
    "_agents",
    "Agents",
    "skills",
    "Skills",
    "_skills",
    "_commands",
    "_mailboxes",
    "_moc",
    "_plans",
    "_embeddings",
];
/// The skills folder's spellings, in the order `hq_core::skills_dir` tries them: the
/// first that exists is the one HQ loads.
const VAULT_SKILLS_DIRS: &[&str] = &["skills", "Skills", "_skills"];
/// The env files HQ's own service units load from beside the config
/// (`deploy/hq.service` and its drop-ins). They are masked whether or not they
/// exist, so an agent cannot create one for the service to load on its next start.
const UNIT_ENV_FILES: &[&str] = &["mcp.env", "openrouter.env", "gws.env", "gh.env"];
/// The mode of a protected directory or env file the host makes before a launch.
const MADE_DIR_MODE: u32 = 0o700;
const MADE_FILE_MODE: u32 = 0o600;

/// What HQ keeps on this machine outside `~/.hq` that no agent may use as HQ:
/// the vault's database folder, the config file in force with its backups and the
/// env files beside it, and the vault folders HQ loads into its own sessions. The
/// host learns them from this machine's own HQ config (`hq host serve`), so a host
/// on another machine protects that machine's vault, not the caller's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HqPaths {
    /// Directories no agent may read or write.
    pub hidden: Vec<PathBuf>,
    /// Files no agent may read or write.
    pub masked: Vec<PathBuf>,
    /// Directories an agent may read but not write.
    pub readonly: Vec<PathBuf>,
    /// Files an agent may read but not write, whether or not they exist yet: the
    /// binaries HQ runs from and the MCP client configs HQ writes, which run
    /// commands outside the sandbox later.
    pub readonly_files: Vec<PathBuf>,
    /// The built web UI HQ serves, read-only unless it lies in the agent's own
    /// project (a checkout the agent is building).
    pub served: Vec<PathBuf>,
    /// The env files HQ's service units load (`UNIT_ENV_FILES`) beside each config
    /// file, masked whether or not they exist.
    pub env_files: Vec<PathBuf>,
    /// The vault these are for, whose missing protected folders the host makes
    /// before a launch under bubblewrap.
    pub vault: Option<PathBuf>,
}

impl HqPaths {
    /// The paths for a vault and the HQ config files in force (the file HQ reads,
    /// the one it writes, the approval key). Each config file is masked with its
    /// backups and the `*.env` files in its directory, and the env files the
    /// service units load there are masked even before they exist.
    pub fn new(vault: Option<&Path>, config_files: &[PathBuf]) -> Self {
        let mut masked = Vec::new();
        let mut env_files: Vec<PathBuf> = Vec::new();
        for file in config_files {
            masked.push(file.clone());
            let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
                continue;
            };
            let named = UNIT_ENV_FILES.iter().chain(hq_core::config::SIGN_IN_FILES);
            for unit_file in named.map(|f| dir.join(f)) {
                if !env_files.contains(&unit_file) {
                    env_files.push(unit_file);
                }
            }
            let name = name.to_string_lossy().into_owned();
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let entry_name = entry.file_name().to_string_lossy().into_owned();
                let backup = entry_name.starts_with(&name);
                let secret = hq_core::config::holds_secrets_beside_config(&entry_name);
                if (backup || secret) && entry.path().is_file() {
                    masked.push(entry.path());
                }
            }
        }
        Self {
            hidden: vault
                .map(|v| under(v, VAULT_PRIVATE_DIRS))
                .unwrap_or_default(),
            masked,
            readonly: vault
                .map(|v| under(v, VAULT_READONLY_DIRS))
                .unwrap_or_default(),
            readonly_files: Vec::new(),
            served: Vec::new(),
            env_files,
            vault: vault.map(Path::to_path_buf),
        }
    }

    /// Adds files no agent may write (see `readonly_files`).
    pub fn with_readonly_files(mut self, files: impl IntoIterator<Item = PathBuf>) -> Self {
        self.readonly_files.extend(files);
        self
    }

    /// Adds the web UI directories HQ serves (see `served`).
    pub fn with_served(mut self, dirs: impl IntoIterator<Item = PathBuf>) -> Self {
        self.served.extend(dirs);
        self
    }

    /// The vault folders to make before a bubblewrap launch, so the read-only bind
    /// has something to land on. Of the skills folder's spellings only `skills` is
    /// made, and only when no other spelling exists: making it beside a `Skills`
    /// folder HQ already loads would switch HQ to the empty one. That case is
    /// reported instead, since an agent could make `skills` itself.
    fn vault_dirs_to_make(&self) -> Vec<PathBuf> {
        let Some(vault) = self.vault.as_deref().filter(|v| v.is_dir()) else {
            return Vec::new();
        };
        let mut out: Vec<PathBuf> = VAULT_READONLY_DIRS
            .iter()
            .filter(|d| !VAULT_SKILLS_DIRS.contains(d))
            .map(|d| vault.join(d))
            .collect();
        let canonical = vault.join(VAULT_SKILLS_DIRS[0]);
        if !canonical.is_dir() {
            match VAULT_SKILLS_DIRS[1..]
                .iter()
                .map(|d| vault.join(d))
                .find(|d| d.is_dir())
            {
                Some(legacy) => eprintln!(
                    "hq host: the vault keeps its skills in {}, so an agent under bubblewrap could create {} and HQ would load that instead; rename the folder to `skills`",
                    legacy.display(),
                    canonical.display()
                ),
                None => out.push(canonical),
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Run under the platform sandbox with a proxy-only network.
    Process,
    /// No sandbox. Stated explicitly so it is visible in `agent.list`.
    None,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Process => "process",
            Mode::None => "none",
        }
    }
}

/// How tightly a sandboxed agent is confined.
///
/// A request that names no profile is `strict`, the only policy there was before
/// profiles, so a client that predates them keeps what it asked for. HQ itself
/// always names one (`agent_host.sandbox.profile`, `open` by default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    /// Reads under HOME limited to a list, writes to the project, caches and the
    /// agent's own state, a private `/tmp`, no view of other processes, and a
    /// network that is a proxy with a domain allowlist.
    #[default]
    Strict,
    /// The agent works as the user would in a terminal: the whole filesystem to
    /// read and write, the machine's own network, shared `/tmp` and devices. What
    /// stays out of reach is HQ itself: the host directory with its tokens,
    /// `~/.hq`, the vault's database and HQ's config file (see [`HqPaths`]), with
    /// the vault folders HQ loads kept read-only, other processes' environments,
    /// other Claude accounts, and (unless
    /// `hide_credentials` is off) the credential stores. A few files the user's own
    /// tools run later, such as shell startup files, stay read-only.
    Open,
}

impl Profile {
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Strict => "strict",
            Profile::Open => "open",
        }
    }
}

fn yes() -> bool {
    true
}

/// One host an agent may reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allow {
    pub host: String,
    #[serde(default)]
    pub ports: Vec<u16>,
    /// Port ranges, both ends included, for a client that picks a random local port.
    #[serde(default)]
    pub port_ranges: Vec<(u16, u16)>,
    /// The name may resolve to a private address (an operator-named endpoint).
    #[serde(default)]
    pub private: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxSpec {
    pub mode: Mode,
    /// How tightly the agent is confined; see [`Profile`].
    #[serde(default)]
    pub profile: Profile,
    /// Keep `~/.ssh`, `~/.aws`, `~/.config/gh` and the other credential stores
    /// (and `~/.netrc`, `~/.npmrc`) out of the agent's reach. Only the open
    /// profile can turn this off; the strict one always hides them. `~/.hq` and
    /// other Claude accounts stay hidden either way.
    #[serde(default = "yes")]
    pub hide_credentials: bool,
    /// Hosts the agent may reach (strict only; the open profile has no proxy).
    #[serde(default)]
    pub allow: Vec<Allow>,
    /// Extra directories the agent may write under.
    #[serde(default)]
    pub writable: Vec<PathBuf>,
    /// Extra paths under HOME the agent may read.
    #[serde(default)]
    pub readable: Vec<PathBuf>,
    /// Paths only one kind of agent may read, keyed by agent. A credential
    /// directory named exactly is revealed to that agent, read-only.
    #[serde(default)]
    pub agent_readable: BTreeMap<String, Vec<PathBuf>>,
    /// Loopback ports the agent may connect to directly (macOS only).
    #[serde(default)]
    pub loopback_ports: Vec<u16>,
    /// When set, the agent may connect to any loopback port except these (macOS only).
    #[serde(default)]
    pub loopback_except: Option<Vec<u16>>,
    /// The agent may read its working directory and not write it, nor the repository a linked
    /// worktree shares. For a reviewer, whose verdict is about the files as they were.
    #[serde(default)]
    pub read_only_project: bool,
}

impl SandboxSpec {
    pub fn none() -> Self {
        Self {
            mode: Mode::None,
            profile: Profile::default(),
            hide_credentials: true,
            allow: Vec::new(),
            writable: Vec::new(),
            readable: Vec::new(),
            agent_readable: BTreeMap::new(),
            loopback_ports: Vec::new(),
            loopback_except: None,
            read_only_project: false,
        }
    }
}

impl SandboxSpec {
    /// Whether the owner's saved logins are kept from the agent. The strict profile reads nothing
    /// under HOME that it does not list, so it always hides them; the setting is the open
    /// profile's.
    fn hides_logins(&self) -> bool {
        self.hide_credentials || self.profile == Profile::Strict
    }
}

/// The name an agent kind goes by in the tables here and in `agent_readable`.
fn agent_kind(agent: &str) -> &str {
    if agent == "antigravity" { "agy" } else { agent }
}

/// The unix socket a bubblewrap sandbox reaches the egress proxy through, and the
/// binary that relays it onto loopback inside.
pub(crate) struct Bridge {
    pub program: PathBuf,
    pub socket: PathBuf,
}

/// The command to run and the variables to add for a sandboxed agent, plus the
/// egress port to close when it exits (none under the open profile, which has no
/// proxy).
pub(crate) struct Confined {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub egress_port: Option<u16>,
    /// A private copy of a revealed cloud login, removed when the session ends.
    pub staged: Option<PathBuf>,
}

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
}

/// The control sockets to mask under the open profile: the Docker daemon, and the
/// systemd-user and session-bus sockets under `XDG_RUNTIME_DIR`. The whole runtime
/// directory stays visible so the agent's own SSH, gpg and keyring sockets work.
fn control_sockets() -> Vec<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|r| r.is_absolute());
    control_sockets_in(runtime.as_deref())
}

/// `control_sockets` with the runtime directory passed in, so it is testable
/// without mutating the process environment.
fn control_sockets_in(runtime: Option<&Path>) -> Vec<PathBuf> {
    let mut sockets: Vec<PathBuf> = DOCKER_SOCKETS.iter().map(PathBuf::from).collect();
    if let Some(runtime) = runtime {
        sockets.extend(RUNTIME_SOCKETS.iter().map(|rel| runtime.join(rel)));
    }
    sockets
}

/// The launch a policy is for, beyond the spec.
struct Target<'a> {
    name: &'a str,
    cwd: &'a Path,
    run_dir: &'a Path,
    claude: &'a ClaudeConfig,
    /// The folder a Codex launch names with `CODEX_HOME`, when it names one.
    codex_home: Option<&'a Path>,
    /// The user's home directory, resolved.
    home: &'a Path,
    /// The agent's kind, as the tables here name it.
    kind: Option<&'a str>,
    /// The sandbox program is bubblewrap, which can only mount over a path that exists.
    bwrap: bool,
    /// HQ's own paths outside `~/.hq` on this machine.
    hq: &'a HqPaths,
}

/// What both profiles keep out of an agent's hands: the host directory (the
/// operator token and every agent's own token), HQ's directory, the credential
/// stores (unless the open profile turns that off), other Claude accounts, and the
/// Claude config files the user's own Claude runs code from later.
struct Wall {
    project: PathBuf,
    run_dir: PathBuf,
    /// The agent socket: the one way back into the host an agent has.
    socket: PathBuf,
    /// Every directory hidden or revealed, whichever it is.
    secret_dirs: Vec<PathBuf>,
    /// The ones the spec names for this agent, readable and never writable.
    revealed: Vec<PathBuf>,
    revealed_files: Vec<PathBuf>,
    /// The paths the spec names for this agent, resolved.
    agent_readable: Vec<PathBuf>,
    hidden: Vec<HiddenDir>,
    masked_files: Vec<PathBuf>,
    claude_files: Vec<PathBuf>,
    claude_dirs: Vec<PathBuf>,
    /// HQ's hidden directories and masked files outside `~/.hq` (also in `hidden`
    /// and `masked_files`), and the vault folders that stay read-only.
    hq_hidden: Vec<PathBuf>,
    hq_masked: Vec<PathBuf>,
    hq_readonly: Vec<PathBuf>,
    /// HQ's binaries and the MCP client configs it writes, and the web UI it serves
    /// (left out when it lies in the project).
    hq_readonly_files: Vec<PathBuf>,
    hq_served: Vec<PathBuf>,
}

/// Each path at its real place, whether or not it exists yet (Seatbelt denies a path
/// that does not exist, so a rule on one is not wasted): resolved when it exists,
/// else its nearest existing directory resolved with the rest of the path after it.
/// A path with a `..` in its missing part is dropped.
fn real_places(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = paths.into_iter().filter_map(|p| real_place(&p)).collect();
    out.sort();
    out.dedup();
    out
}

fn real_place(path: &Path) -> Option<PathBuf> {
    let mut missing = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = at.canonicalize() {
            return Some(missing.iter().rev().fold(real, |p, name| p.join(name)));
        }
        missing.push(at.file_name()?);
        at = at.parent()?;
    }
}

fn under(base: &Path, names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(|n| base.join(n)).collect()
}

/// The login and history directories of every coding agent but this one. Two kinds
/// that share a directory (Antigravity's two names) do not hide it from each other.
fn other_agent_state_dirs(home: &Path, kind: Option<&str>) -> Vec<PathBuf> {
    let own: Vec<&str> = AGENT_STATE_DIRS
        .iter()
        .filter(|(k, _)| Some(*k) == kind)
        .flat_map(|(_, dirs)| dirs.iter().copied())
        .collect();
    AGENT_STATE_DIRS
        .iter()
        .flat_map(|(_, dirs)| dirs.iter().copied())
        .filter(|dir| !own.contains(dir))
        .map(|dir| home.join(dir))
        .collect()
}

fn wall(spec: &SandboxSpec, t: &Target, bridge: Option<&Bridge>) -> Result<Wall, HostError> {
    let home = t.home;
    let claude_dir: &Path = &t.claude.dir;
    let hide_credentials = spec.hides_logins();
    let run_dir = t
        .run_dir
        .canonicalize()
        .map_err(|e| HostError::Io(format!("the host directory: {e}")))?;
    let project = t
        .cwd
        .canonicalize()
        .map_err(|e| HostError::Io(format!("the working directory: {e}")))?;
    let other_profiles = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(OTHER_PROFILE_PREFIX)
        })
        .map(|e| e.path())
        .filter(|p| p.canonicalize().ok().as_deref() != Some(claude_dir));
    // With a profile's own config directory, the default ~/.claude is another account.
    let default_dir = (!t.claude.is_default).then(|| home.join(DEFAULT_CLAUDE_DIR));
    let (other_codex, default_codex) = other_codex_seats(home, t.kind, t.codex_home);
    let credentials = if hide_credentials {
        logins::dirs(home)
    } else {
        Vec::new()
    };
    // The strict profile cannot read them anyway, as it reads nothing under HOME that
    // it does not list; the open profile hides the other agents' logins by name.
    let other_agents = if spec.profile == Profile::Open {
        other_agent_state_dirs(home, t.kind)
    } else {
        Vec::new()
    };
    let secret_dirs = canonical(
        credentials
            .into_iter()
            .chain([home.join(HQ_HOME_DIR)])
            .chain(other_profiles)
            .chain(default_dir)
            .chain(other_codex)
            .chain(default_codex)
            .chain(other_agents),
    );
    // `confine` keeps only this agent's entries.
    let agent_readable = canonical(spec.agent_readable.values().flatten().cloned());
    // HQ's own directory holds the operator's tokens and is never revealed.
    let hq_dir = home.join(HQ_HOME_DIR);
    let hq_dir = hq_dir.canonicalize().unwrap_or(hq_dir);
    let revealed: Vec<PathBuf> = secret_dirs
        .iter()
        .filter(|d| agent_readable.contains(d) && **d != hq_dir)
        .cloned()
        .collect();
    let own_files = [
        run_dir.join("hooks").join(format!("{}.json", t.name)),
        run_dir.join("mcp").join(format!("{}.json", t.name)),
        // The command policy hook runs inside this sandbox and must read its policy.
        crate::hooks::policy_file(&run_dir, t.name),
    ];
    let socket = server::agent_socket_path(&run_dir);
    let mut allow = canonical(own_files);
    allow.push(socket.clone());
    allow.extend(bridge.map(|b| b.socket.clone()));
    // A bubblewrap bind needs the file to exist.
    allow.retain(|p| !t.bwrap || p.exists());
    let mut hidden = vec![HiddenDir {
        dir: run_dir.clone(),
        allow,
    }];
    hidden.extend(
        secret_dirs
            .iter()
            .filter(|d| !revealed.contains(d))
            .map(|dir| HiddenDir {
                dir: dir.clone(),
                allow: Vec::new(),
            }),
    );
    // HQ's paths outside `~/.hq`, whatever the profile or the credential setting.
    // One already inside a hidden directory needs nothing more.
    let walled: Vec<PathBuf> = hidden.iter().map(|h| h.dir.clone()).collect();
    let outside = |paths: Vec<PathBuf>| -> Vec<PathBuf> {
        paths
            .into_iter()
            .filter(|p| !walled.iter().any(|w| p.starts_with(w)))
            .collect()
    };
    // Seatbelt closes one that does not exist yet too (the desktop app may be opened later).
    let hq_hidden = outside(if t.bwrap {
        canonical(t.hq.hidden.iter().cloned())
    } else {
        real_places(t.hq.hidden.iter().cloned())
    });
    // The rest are kept where they do not exist yet: Seatbelt denies them anyway,
    // and before a bubblewrap launch the directories and env files are made (see
    // `make_missing`), while a missing file is skipped there.
    let hq_masked = outside(real_places(
        t.hq.masked.iter().chain(&t.hq.env_files).cloned(),
    ));
    let hq_readonly = outside(real_places(t.hq.readonly.iter().cloned()));
    let hq_readonly_files = outside(real_places(t.hq.readonly_files.iter().cloned()));
    // The UI of a checkout the agent is building is the agent's to rebuild.
    let hq_served: Vec<PathBuf> = outside(real_places(t.hq.served.iter().cloned()))
        .into_iter()
        .filter(|d| home.starts_with(&project) || !d.starts_with(&project))
        .collect();
    hidden.extend(hq_hidden.iter().map(|dir| HiddenDir {
        dir: dir.clone(),
        allow: Vec::new(),
    }));
    let (mut masked_files, revealed_files) = if hide_credentials {
        logins::files(home, &agent_readable)
    } else {
        Default::default()
    };
    masked_files.extend(hq_masked.iter().cloned());
    // The owner's own MCP servers and personal instructions are not a strict helper's (see
    // `isolation`); the open profile is the owner's own terminal and keeps them.
    if spec.profile == Profile::Strict
        && let Some(kind) = t.kind
    {
        masked_files.extend(crate::isolation::masked_files(kind, home, claude_dir));
    }
    Ok(Wall {
        project,
        run_dir,
        socket,
        secret_dirs,
        revealed,
        revealed_files,
        agent_readable,
        hidden,
        masked_files,
        claude_files: CLAUDE_DIR_READONLY_FILES
            .iter()
            .map(|f| claude_dir.join(f))
            .collect(),
        claude_dirs: CLAUDE_DIR_READONLY_DIRS
            .iter()
            .map(|d| claude_dir.join(d))
            .collect(),
        hq_hidden,
        hq_masked,
        hq_readonly,
        hq_readonly_files,
        hq_served,
    })
}

/// The policy for one agent. `port` is its egress listener, which only the strict
/// profile has.
fn policy(
    spec: &SandboxSpec,
    t: &Target,
    port: Option<u16>,
    bridge: Option<&Bridge>,
) -> Result<AgentSandbox, HostError> {
    let wall = wall(spec, t, bridge)?;
    let mut built = match (spec.profile, port) {
        (Profile::Open, _) => open_policy(t, wall),
        (Profile::Strict, Some(port)) => strict_policy(spec, t, wall, port, bridge)?,
        (Profile::Strict, None) => {
            return Err(HostError::Sandbox(
                "the strict profile needs an egress listener".into(),
            ));
        }
    };
    if spec.read_only_project {
        crate::linked_git::close_project(&mut built);
    }
    Ok(built)
}

fn strict_policy(
    spec: &SandboxSpec,
    t: &Target,
    wall: Wall,
    port: u16,
    bridge: Option<&Bridge>,
) -> Result<AgentSandbox, HostError> {
    let home = t.home;
    let bwrap = t.bwrap;
    let claude_dir: &Path = &t.claude.dir;
    let default_claude = t.claude.is_default;
    let Wall {
        project,
        run_dir,
        socket,
        secret_dirs,
        revealed,
        revealed_files,
        agent_readable,
        hidden,
        masked_files,
        claude_files,
        claude_dirs,
        hq_hidden,
        hq_masked,
        hq_readonly,
        hq_readonly_files,
        hq_served,
    } = wall;
    let private_tmp = if bwrap {
        canonical(PRIVATE_TMP_ROOTS.iter().map(PathBuf::from))
    } else {
        Vec::new()
    };
    let shared_tmp: Vec<PathBuf> = if bwrap {
        Vec::new()
    } else {
        TMP_ROOTS.iter().map(PathBuf::from).collect()
    };
    let tmp = std::env::temp_dir();
    let own_tmp = canonical([tmp])
        .into_iter()
        .filter(|d| !private_tmp.iter().any(|p| d.starts_with(p)));
    let linked = linked_git_dirs(&project);
    // Where the agent can put a link of its own, before anything it asked for.
    let its_own: Vec<PathBuf> = canonical(
        [project.clone()]
            .into_iter()
            .chain(TMP_ROOTS.iter().map(PathBuf::from))
            .chain(spec.writable.iter().filter(|p| !p.is_symlink()).cloned()),
    );
    let given = |paths: &[PathBuf]| -> Vec<PathBuf> {
        paths
            .iter()
            .filter(|p| !through_a_link_in(p, &its_own))
            .cloned()
            .collect()
    };
    let asked_writable = given(&spec.writable);
    let writable = canonical(
        under(home, HOME_WRITABLE)
            .into_iter()
            .chain([claude_dir.to_path_buf()])
            .chain(shared_tmp)
            .chain(own_tmp)
            .chain(asked_writable.iter().cloned())
            .chain(linked.iter().flat_map(|(g, c)| linked_writable(g, c))),
    );
    // A writable root that contains HOME, the run directory or a secret directory
    // would let the agent rename or rewrite them, which no read rule survives.
    let guarded = [home.to_path_buf(), run_dir.clone()]
        .into_iter()
        .chain(secret_dirs.iter().cloned());
    for root in std::iter::once(&project).chain(&writable) {
        if let Some(inside) = guarded.clone().find(|g| g.starts_with(root)) {
            return Err(HostError::Sandbox(format!(
                "{} is writable but contains {}; start the agent in a project directory",
                root.display(),
                inside.display()
            )));
        }
        // Writing inside one of them is as bad: hiding only stops reads.
        if let Some(outer) = [&run_dir]
            .into_iter()
            .chain(&secret_dirs)
            .find(|g| root.starts_with(g))
        {
            return Err(HostError::Sandbox(format!(
                "{} is writable but lies inside {}, which agents may not write",
                root.display(),
                outer.display()
            )));
        }
    }
    if let Some(inside) = private_tmp.iter().find(|p| run_dir.starts_with(p)) {
        return Err(HostError::Sandbox(format!(
            "the host directory {} is under {}, which every agent gets a private copy of; use a directory under your home",
            run_dir.display(),
            inside.display()
        )));
    }
    let linked_guard: Vec<PathBuf> = linked
        .iter()
        .flat_map(|(gitdir, _)| linked_protected(&project, gitdir))
        .collect();
    // A folder it was given beside its project can hold a repository, or be part of one, whose own
    // hooks and settings are as closed as the project's.
    let given_repos: Vec<(PathBuf, PathBuf)> = canonical(asked_writable.iter().cloned())
        .into_iter()
        .filter_map(|w| Some((crate::git_wall::top_of(&w)?, w)))
        .collect();
    let in_given = |names: &[&str]| -> Vec<PathBuf> {
        given_repos
            .iter()
            .flat_map(|(top, w)| {
                under(top, names)
                    .into_iter()
                    .filter(move |p| p.starts_with(w))
            })
            .collect()
    };
    let (project_files, project_dirs): (Vec<_>, Vec<_>) = under(&project, PROJECT_READONLY)
        .into_iter()
        .chain(in_given(PROJECT_READONLY))
        .chain(linked_guard)
        .partition(|p| {
            p.extension().is_some() || p.ends_with("config") || p.ends_with("config.worktree")
        });
    // Seatbelt denies writes to a path whether or not it exists; a bubblewrap
    // mount needs something to mount over, so only existing paths are protected.
    let keep = |paths: Vec<PathBuf>| -> Vec<PathBuf> {
        paths.into_iter().filter(|p| !bwrap || p.exists()).collect()
    };
    let macos = cfg!(target_os = "macos");
    // HQ's paths outside `~/.hq` matter here only where a writable root reaches them
    // (a repository that keeps its vault in `.vault/`): Seatbelt closes the hidden
    // ones to writes, and both keep their parents where they are.
    let hq_dirs: Vec<PathBuf> = hq_readonly
        .iter()
        .chain(&hq_served)
        .cloned()
        .chain(hq_hidden.iter().filter(|_| !bwrap).cloned())
        .collect();
    let mut pinned_dirs = pinned_parents(
        hq_hidden
            .iter()
            .chain(&hq_readonly)
            .chain(&hq_served)
            .chain(&hq_masked)
            .chain(&hq_readonly_files)
            .map(PathBuf::as_path),
        home,
    );
    // Moved aside, a repository's own folder would make room for one with other hooks.
    pinned_dirs.extend(
        under(&project, PROJECT_PINNED)
            .into_iter()
            .chain(in_given(PROJECT_PINNED))
            .filter(|p| p.is_dir()),
    );
    pinned_dirs.sort();
    pinned_dirs.dedup();
    let read_allow = canonical(
        under(home, HOME_READABLE)
            .into_iter()
            .chain([claude_dir.to_path_buf()])
            .chain(default_claude.then(|| home.join(".claude.json")))
            .chain(given(&spec.readable))
            .chain(agent_readable)
            .chain(crate::git_includes::included_files(home))
            .chain(linked.iter().flat_map(|(_, c)| linked_readable(c)))
            .chain(std::env::current_exe())
            // The relay starts inside the sandbox, so it must be readable there too. It is this
            // binary unless the host was given another one (a test, an embedding).
            .chain(bridge.map(|b| b.program.clone()))
            .chain(std::iter::once(project.clone()))
            .chain(writable.iter().cloned()),
    );
    Ok(AgentSandbox {
        project,
        open_filesystem: false,
        readonly_project: false,
        alone: false,
        writable,
        writable_files: Vec::new(),
        readonly_files: keep(
            claude_files
                .into_iter()
                .chain(project_files)
                .chain(hq_readonly_files)
                .chain(revealed_files)
                .collect(),
        ),
        readonly_subpaths: keep(
            claude_dirs
                .into_iter()
                .chain(project_dirs)
                .chain(revealed)
                .chain(hq_dirs)
                .collect(),
        ),
        pinned_dirs,
        denied_programs: if macos {
            DENIED_PROGRAMS.iter().map(PathBuf::from).collect()
        } else {
            Vec::new()
        },
        denied_services: if macos {
            DENIED_SERVICES.iter().map(|s| s.to_string()).collect()
        } else {
            Vec::new()
        },
        masked_files: keep(masked_files),
        hidden_dirs: hidden,
        private_tmp,
        read_restrictions: outer_restrictions(&read_allow)
            .into_iter()
            .chain([ReadRestriction {
                root: home.to_path_buf(),
                allow: read_allow,
                list_root: false,
            }])
            .collect(),
        hide_other_processes: true,
        // The proxy network already denies everything but the proxy port and the
        // agent socket, so the host control socket needs no extra rule here.
        denied_sockets: Vec::new(),
        network: Network::Proxy {
            port,
            unix_sockets: vec![socket],
            relay: bridge.map(|b| Relay {
                program: b.program.clone(),
                unix_socket: b.socket.clone(),
            }),
            loopback_ports: if bwrap {
                Vec::new()
            } else {
                spec.loopback_ports
                    .iter()
                    .copied()
                    .filter(|p| *p != 0)
                    .collect()
            },
            loopback_except: if bwrap {
                None
            } else {
                spec.loopback_except.clone()
            },
        },
    })
}

/// The open profile: what the user could do in a terminal, except reach HQ
/// itself. No proxy, no read limits, no private temporary directories, writes
/// anywhere. What is left is the wall (see [`Wall`]), the short read-only list of
/// files the user's own tools run later, and the other processes' environments,
/// which hold the daemon's and the other agents' tokens.
fn open_policy(t: &Target, wall: Wall) -> AgentSandbox {
    let home = t.home;
    let bwrap = t.bwrap;
    let Wall {
        project,
        revealed,
        revealed_files,
        hidden,
        masked_files,
        claude_files,
        claude_dirs,
        hq_readonly,
        hq_readonly_files,
        hq_served,
        run_dir,
        ..
    } = wall;
    // Bubblewrap cannot mount on a path that runs through a symlinked directory
    // (`/var/run` is a link to `/run` on most Linux systems), so it takes only the
    // real form of such a path, which `with_link_targets` lists beside it.
    let keep = |paths: Vec<PathBuf>| -> Vec<PathBuf> {
        with_link_targets(paths)
            .into_iter()
            .filter(|p| !bwrap || (p.exists() && parent_is_real(p)))
            .collect()
    };
    let mut files = claude_files;
    files.extend(under(home, OPEN_READONLY_HOME_FILES));
    files.extend(hq_readonly_files);
    files.extend(revealed_files);
    // The default account's trust file lies beside its directory, not in it: its own
    // to read but not write, and another account's to neither.
    let mut masked_files = masked_files;
    let default_json = home.join(".claude.json");
    if t.claude.is_default {
        files.push(default_json);
    } else {
        masked_files.push(default_json);
    }
    let mut dirs = claude_dirs;
    dirs.extend(under(home, OPEN_READONLY_HOME_DIRS));
    dirs.extend(revealed);
    dirs.extend(hq_readonly);
    dirs.extend(hq_served);
    if !bwrap {
        // Seatbelt hides a path by refusing reads of it, so with every write allowed
        // the hidden directories must be closed to writes too. Under bubblewrap a
        // hidden directory is a mount over an empty one, which cannot be written.
        dirs.extend(hidden.iter().map(|h| h.dir.clone()));
    }
    let readonly_files = keep(files);
    let readonly_subpaths = keep(dirs);
    let mut masked_files = keep(masked_files);
    // The directories above everything protected stay where they are: moving one
    // would carry a hidden directory out from under the rule that names it, or
    // (under bubblewrap, where a read-only path is a mount that moves with its
    // parent) free the protected path for a planted copy.
    let pinned_dirs = pinned_parents(
        hidden
            .iter()
            .map(|h| h.dir.as_path())
            .chain(readonly_subpaths.iter().map(PathBuf::as_path))
            .chain(readonly_files.iter().map(PathBuf::as_path))
            .chain(masked_files.iter().map(PathBuf::as_path)),
        home,
    );
    // The machine's control sockets: the open profile shares /run, so without this
    // a pane could drive the user's systemd user manager (`systemd-run --user`) or
    // Docker daemon and start a process outside every namespace. A `/dev/null` bind
    // (or a Seatbelt deny) makes a connect fail; the mask is itself an unrenameable
    // mount point, so the socket cannot be freed by moving its directory. The
    // agent's own SSH, gpg and keyring sockets under the same directory are left
    // alone. The strict profile already gets a private empty `/run`.
    masked_files.extend(keep(control_sockets()));
    let macos = cfg!(target_os = "macos");
    // Seatbelt judges a unix-socket connect as network-outbound, so hiding the run
    // directory (a file-read deny) does not stop a connect to the host's own
    // control socket inside it, where an agent could sit on the pending
    // unauthenticated slots. Deny the connect by path; the agent's own `agent.sock`
    // stays reachable for its hooks. Bubblewrap needs nothing: the run directory is
    // an empty tmpfs there and `host.sock` is not bound back, so it is absent.
    let host_sock = server::socket_path(&run_dir);
    let denied_sockets = if macos { vec![host_sock] } else { Vec::new() };
    AgentSandbox {
        project,
        open_filesystem: true,
        readonly_project: false,
        alone: false,
        writable: Vec::new(),
        writable_files: Vec::new(),
        readonly_files,
        readonly_subpaths,
        pinned_dirs,
        denied_programs: if macos {
            DENIED_PROGRAMS.iter().map(PathBuf::from).collect()
        } else {
            Vec::new()
        },
        denied_services: if macos {
            DENIED_SERVICES_OPEN.iter().map(|s| s.to_string()).collect()
        } else {
            Vec::new()
        },
        masked_files,
        hidden_dirs: hidden,
        private_tmp: Vec::new(),
        read_restrictions: Vec::new(),
        hide_other_processes: true,
        denied_sockets,
        network: Network::Full,
    }
}

/// Under bubblewrap a protected path that does not exist gets no rule (a bind needs
/// something to land on), so an agent could create it and fill it: a user systemd
/// unit or an autostart entry that runs at the next login, a git config, a vault
/// folder HQ loads. Before a bubblewrap launch each such directory is made, mode
/// 0700, so the read-only bind applies. Files are not made, except the env files
/// HQ's service units load beside the config, which are made empty: an empty env
/// file sets nothing, whereas an empty shell startup file or MCP config would
/// change what the user's tools do. Seatbelt denies a path whether or not it
/// exists, so nothing is made on macOS.
fn make_missing(
    profile: Profile,
    home: &Path,
    claude: Option<&ClaudeConfig>,
    cwd: &Path,
    hq: &HqPaths,
) {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let macos = cfg!(target_os = "macos");
    let mut dirs: Vec<PathBuf> = Vec::new();
    if profile == Profile::Open {
        dirs.extend(
            under(home, OPEN_READONLY_HOME_DIRS)
                .into_iter()
                .filter(|d| macos || !d.starts_with(home.join("Library"))),
        );
    }
    if let Some(claude) = claude {
        dirs.extend(under(&claude.dir, CLAUDE_DIR_READONLY_DIRS));
    }
    dirs.extend(hq.vault_dirs_to_make());
    let project = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    dirs.extend(
        hq.served
            .iter()
            .filter(|d| !d.starts_with(&project) && !d.starts_with(cwd))
            .cloned(),
    );
    // What the host cannot make, the agent (the same user) cannot make either.
    let report = |what: &Path, e: std::io::Error| {
        if !matches!(
            e.kind(),
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
        ) {
            eprintln!(
                "hq host: could not make {} to protect it: {e}",
                what.display()
            );
        }
    };
    for dir in dirs.iter().filter(|d| !d.exists()) {
        if let Err(e) = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(MADE_DIR_MODE)
            .create(dir)
        {
            report(dir, e);
        }
    }
    let hq_home = home.join(HQ_HOME_DIR);
    for file in hq
        .env_files
        .iter()
        .filter(|f| !f.exists() && !f.starts_with(&hq_home) && f.parent().is_some_and(Path::is_dir))
    {
        if let Err(e) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(MADE_FILE_MODE)
            .open(file)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            report(file, e);
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn outer_restrictions(allow: &[PathBuf]) -> Vec<ReadRestriction> {
    OUTER_READ_ROOTS
        .iter()
        .filter_map(|root| Path::new(root).canonicalize().ok())
        .map(|root| ReadRestriction {
            allow: allow
                .iter()
                .cloned()
                .chain(OUTER_READ_SHARED.iter().map(PathBuf::from))
                .filter(|a| a.starts_with(&root))
                .collect(),
            root,
            list_root: false,
        })
        .collect()
}

/// The bubblewrap backend cannot nest restrictions; it limits HOME only.
#[cfg(not(target_os = "macos"))]
pub(crate) fn outer_restrictions(_allow: &[PathBuf]) -> Vec<ReadRestriction> {
    Vec::new()
}

/// Stands for the target machine's home directory in launch arguments.
pub(crate) const HOME_PLACEHOLDER: &str = "{home}";

/// What is being started: the agent's name, command, kind and environment.
#[derive(Clone, Copy)]
pub(crate) struct Launch<'a> {
    pub name: &'a str,
    pub cwd: &'a Path,
    pub run_dir: Option<&'a Path>,
    pub argv: &'a [String],
    pub agent: Option<&'a str>,
    pub env: &'a [(String, String)],
    pub helper: Option<&'a Path>,
    /// HQ's own paths outside `~/.hq` on this machine.
    pub hq: &'a HqPaths,
}

/// Wraps `argv` in the platform sandbox, and under the strict profile opens the
/// agent's egress listener first. Fails closed: no sandbox program, or a policy
/// the platform cannot enforce, is an error, never an unsandboxed start.
pub(crate) fn confine(
    egress: &Egress,
    spec: &SandboxSpec,
    launch: &Launch,
) -> Result<Confined, HostError> {
    let Launch {
        name,
        cwd,
        run_dir,
        argv,
        agent,
        env,
        helper,
        hq,
    } = *launch;
    let refuse = |why: &str| HostError::Sandbox(why.to_string());
    // The caller cannot know this machine's home, so `{home}` in a launch argument is filled in here.
    let home_dir = home()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default();
    let expanded: Vec<String> = argv
        .iter()
        .map(|a| a.replace(HOME_PLACEHOLDER, &home_dir))
        .collect();
    let argv = expanded.as_slice();
    let run_dir = run_dir.ok_or_else(|| refuse("the host has no run directory to protect"))?;
    let backend = backend()
        .ok_or_else(|| refuse("no sandbox program (sandbox-exec or bwrap) on this machine"))?;
    let claude = claude_config(env);
    let codex_home = codex_home(env);
    let strict = spec.profile == Profile::Strict;
    // Under the strict profile the agent's own state directories are writable
    // (created if its first run has not made them yet, so there is something to
    // allow). The open profile writes anywhere and has no proxy to list hosts in.
    let mut own_spec = spec.clone();
    let kind = agent.map(agent_kind);
    own_spec
        .agent_readable
        .retain(|k, _| Some(agent_kind(k)) == kind);
    if strict && matches!(backend, Backend::Bwrap(_)) && !own_spec.loopback_ports.is_empty() {
        eprintln!(
            "hq host: loopback ports {:?} are not opened under bubblewrap; HTTP to them still goes through the proxy",
            own_spec.loopback_ports
        );
    }
    if strict && let Some(kind) = kind {
        if let Some((_, dirs)) = AGENT_STATE_DIRS.iter().find(|(k, _)| *k == kind) {
            let home = home().ok_or_else(|| refuse("HOME is not set"))?;
            for dir in dirs.iter().map(|d| home.join(d)) {
                let _ = std::fs::create_dir_all(&dir);
                own_spec.writable.push(dir);
            }
        }
        if kind == "claude"
            && let Some(claude) = &claude
            && let Some(gateway) = crate::proxy_env::model_gateway(env, &claude.dir)
        {
            own_spec.allow.push(gateway);
        }
        if let Some((_, hosts)) = AGENT_DEFAULT_ALLOW.iter().find(|(k, _)| *k == kind) {
            for host in *hosts {
                if !own_spec.allow.iter().any(|a| a.host == *host) {
                    own_spec.allow.push(Allow {
                        host: host.to_string(),
                        ports: vec![443],
                        port_ranges: Vec::new(),
                        private: false,
                    });
                }
            }
        }
    }
    // A revealed Azure login is staged as a private writable copy, not mounted (see `cloud_login`).
    // Where logins are not hidden the agent uses the real one, as the owner's terminal does.
    let staged = match home() {
        Some(h) if own_spec.hides_logins() => {
            crate::cloud_login::take_azure(&mut own_spec.agent_readable, &h, cwd)
        }
        _ => None,
    };
    let spec = &own_spec;
    if agent == Some("claude")
        && let Some(claude) = &claude
        && let Err(e) = crate::claude_trust::record(&claude.json_dir, cwd)
    {
        eprintln!("hq host: could not record trust for {}: {e}", cwd.display());
    }
    crate::trust::record_for_home(agent, home().as_deref(), env, cwd);
    // A bubblewrap sandbox has no network, so it reaches the proxy through a unix
    // socket in the host directory that a relay inside turns back into loopback.
    // The open profile keeps the machine's own network and has neither.
    let (bridge, port) = if strict {
        let bridge = match backend {
            Backend::Bwrap(_) => Some(Bridge {
                program: match helper {
                    Some(path) => path.to_path_buf(),
                    None => std::env::current_exe()
                        .map_err(|e| HostError::Io(format!("this binary: {e}")))?,
                },
                socket: run_dir
                    .canonicalize()
                    .map_err(|e| HostError::Io(format!("the host directory: {e}")))?
                    .join(format!("eg-{name}.sock")),
            }),
            Backend::SandboxExec(_) => None,
        };
        let port = egress
            .open_with_bridge(
                name,
                rules(&spec.allow),
                bridge.as_ref().map(|b| b.socket.as_path()),
            )
            .map_err(|e| HostError::Io(format!("the egress listener: {e}")))?;
        (bridge, Some(port))
    } else {
        (None, None)
    };
    let close_listener = || {
        if let Some(port) = port {
            egress.close_port(name, port);
        }
        if let Some(s) = &staged {
            crate::cloud_login::unstage(&s.root);
        }
    };
    let home_path = match home() {
        Some(h) => h.canonicalize().unwrap_or(h),
        None => {
            close_listener();
            return Err(HostError::Io("HOME is not set".into()));
        }
    };
    let bwrap = matches!(backend, Backend::Bwrap(_));
    if bwrap {
        make_missing(spec.profile, &home_path, claude.as_ref(), cwd, hq);
    }
    let hq = &command::launch_paths(hq, spec.profile, &home_path, cwd, bwrap);
    let wrapped = claude
        .ok_or_else(|| HostError::Io("HOME is not set".into()))
        .and_then(|claude| {
            let target = Target {
                name,
                cwd,
                run_dir,
                claude: &claude,
                codex_home: codex_home.as_deref(),
                home: &home_path,
                kind,
                bwrap,
                hq,
            };
            policy(spec, &target, port, bridge.as_ref())
        })
        .and_then(|policy| wrap(backend, &policy, argv).map_err(|e| refuse(&e.to_string())));
    let wrapped = match wrapped {
        Ok(w) => w,
        Err(e) => {
            close_listener();
            return Err(e);
        }
    };
    let program = wrapped.program.to_string_lossy().into_owned();
    let args = wrapped.args.into_iter().map(|a| a.into_string());
    let argv = std::iter::once(Ok(program))
        .chain(args)
        .collect::<Result<Vec<String>, _>>()
        .map_err(|_| refuse("a sandbox path is not valid UTF-8"));
    let argv = match argv {
        Ok(a) => a,
        Err(e) => {
            close_listener();
            return Err(e);
        }
    };
    let mut env: Vec<(String, String)> = Vec::new();
    if let Some(port) = port {
        let url = format!("http://127.0.0.1:{port}");
        env.extend(PROXY_ENV_NAMES.iter().map(|n| (n.to_string(), url.clone())));
        let existing = std::env::var(JAVA_OPTIONS_ENV).ok();
        env.push((
            JAVA_OPTIONS_ENV.into(),
            java_proxy_options(port, existing.as_deref()),
        ));
    }
    env.push(("DISABLE_AUTOUPDATER".into(), "1".into()));
    env.extend(staged.iter().map(|s| s.env.clone()));
    if port.is_some() {
        // Node's fetch ignores HTTPS_PROXY unless told to read it; without this cursor and pi go direct, are denied, and report "fetch failed".
        env.push((NODE_PROXY_SWITCH.into(), "1".into()));
    }
    Ok(Confined {
        argv,
        env,
        egress_port: port,
        staged: staged.map(|s| s.root),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "TOP-SECRET-VALUE";

    /// A home directory shaped like a real one, a host directory and a project,
    /// all under one temporary root. Not under the system temporary directory:
    /// bubblewrap gives agents a private copy of that, and the strict profile
    /// refuses a host directory there.
    struct Fixture {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        home: PathBuf,
        run_dir: PathBuf,
        project: PathBuf,
        /// The vault, under HOME as by default.
        vault: PathBuf,
        /// A config directory outside HOME, as `/opt/hq` on a server.
        config_dir: PathBuf,
        hq: HqPaths,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        let run_dir = root.join("run");
        let project = root.join("project");
        let vault = home.join(".vault");
        let config_dir = root.join("srv");
        for dir in [
            vault.join("_data"),
            vault.join("_system"),
            vault.join("skills/demo"),
            vault.join("Agents"),
            vault.join("Notebooks"),
            config_dir.clone(),
            home.join(".local/bin"),
            root.join("realbin"),
            root.join("ui"),
            project.join("ui"),
            home.join(".hq"),
            home.join(".ssh"),
            home.join(".aws"),
            home.join(".config/gh"),
            home.join(".config/git"),
            home.join(".claude"),
            home.join(".claude-work"),
            home.join(".codex"),
            home.join(".gemini"),
            run_dir.join("mcp"),
            run_dir.join("hooks"),
            project.join(".git/hooks"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for (path, text) in [
            (home.join(".hq/operator.token"), SECRET),
            (home.join(".ssh/id_test"), SECRET),
            (home.join(".config/gh/hosts.yml"), SECRET),
            (home.join(".claude-work/credentials.json"), SECRET),
            (home.join(".codex/auth.json"), SECRET),
            (home.join(".gemini/oauth.json"), SECRET),
            (home.join(".npmrc"), SECRET),
            (home.join("notes.txt"), SECRET),
            (home.join(".zshrc"), "# rc"),
            (home.join(".gitconfig"), "[user]"),
            (home.join(".config/git/config"), "[core]"),
            (home.join(".claude.json"), "{}"),
            (home.join(".claude/settings.json"), "{}"),
            (run_dir.join("operator.token"), SECRET),
            (run_dir.join("mcp/a.json"), "OWN"),
            (run_dir.join("mcp/b.json"), SECRET),
            (run_dir.join("hooks/a.json"), "{}"),
            (run_dir.join("hooks/a.policy.json"), "OWN"),
            (run_dir.join("hooks/b.policy.json"), SECRET),
            (project.join(".git/config"), "[core]"),
            (project.join(".mcp.json"), "{}"),
            (vault.join("_data/vault.db"), SECRET),
            (vault.join("_system/SOUL.md"), "SOUL"),
            (vault.join("skills/demo/SKILL.md"), "SKILL"),
            (vault.join("Notebooks/note.md"), "NOTE"),
            (config_dir.join("config.yaml"), SECRET),
            (config_dir.join("config.yaml.bak"), SECRET),
            (config_dir.join("mcp.env"), SECRET),
            (config_dir.join("README"), "PUBLIC"),
            (vault.join("Agents/coder.md"), "AGENT"),
            (home.join(".local/bin/hq"), "HQ-BINARY"),
            (root.join("realbin/hq"), "HQ-BINARY"),
            (root.join("ui/index.html"), "UI"),
            (project.join("ui/index.html"), "UI"),
        ] {
            std::fs::write(path, text).unwrap();
        }
        // The installed binary reached through a linked directory, as `/usr/local/bin`
        // can be: bubblewrap cannot mount through the link, so the rule must land on
        // the real file.
        std::os::unix::fs::symlink(root.join("realbin"), root.join("linkbin")).unwrap();
        let hq = HqPaths::new(Some(&vault), &[config_dir.join("config.yaml")])
            .with_readonly_files([root.join("linkbin/hq"), root.join("nobin/hq")])
            .with_served([root.join("ui"), project.join("ui")]);
        Fixture {
            _tmp: tmp,
            root,
            home,
            run_dir,
            project,
            vault,
            config_dir,
            hq,
        }
    }

    impl Fixture {
        fn claude(&self) -> ClaudeConfig {
            ClaudeConfig {
                dir: self.home.join(".claude"),
                json_dir: self.home.clone(),
                is_default: true,
            }
        }

        fn target<'a>(&'a self, claude: &'a ClaudeConfig, bwrap: bool) -> Target<'a> {
            self.target_as(claude, bwrap, Some("claude"))
        }

        fn target_as<'a>(
            &'a self,
            claude: &'a ClaudeConfig,
            bwrap: bool,
            kind: Option<&'a str>,
        ) -> Target<'a> {
            Target {
                name: "a",
                cwd: &self.project,
                run_dir: &self.run_dir,
                claude,
                codex_home: None,
                home: &self.home,
                kind,
                bwrap,
                hq: &self.hq,
            }
        }
    }

    fn spec_with(profile: Profile) -> SandboxSpec {
        SandboxSpec {
            mode: Mode::Process,
            profile,
            ..SandboxSpec::none()
        }
    }

    fn hidden_dirs(s: &AgentSandbox) -> Vec<&Path> {
        s.hidden_dirs.iter().map(|h| h.dir.as_path()).collect()
    }

    #[test]
    fn a_request_that_names_no_profile_is_strict_and_hides_credentials() {
        let spec: SandboxSpec = serde_json::from_value(serde_json::json!({"mode": "process"}))
            .expect("a request from a client that predates profiles");
        assert_eq!(spec.profile, Profile::Strict);
        assert!(spec.hide_credentials);
        let spec: SandboxSpec = serde_json::from_value(serde_json::json!({
            "mode": "process", "profile": "open", "hide_credentials": false
        }))
        .unwrap();
        assert_eq!(spec.profile, Profile::Open);
        assert!(!spec.hide_credentials);
    }

    #[test]
    fn the_open_policy_walls_off_hq_and_the_credentials_and_limits_nothing_else() {
        let f = fixture();
        let claude = f.claude();
        for bwrap in [true, false] {
            let s = policy(
                &spec_with(Profile::Open),
                &f.target(&claude, bwrap),
                None,
                None,
            )
            .unwrap();
            assert!(s.open_filesystem);
            assert_eq!(s.network, Network::Full, "no proxy, no relay");
            assert!(s.read_restrictions.is_empty() && s.private_tmp.is_empty());
            assert!(s.writable.is_empty(), "nothing to allow when all is open");
            assert!(s.hide_other_processes, "their environments hold tokens");
            let hidden = hidden_dirs(&s);
            for dir in [
                ".hq",
                ".ssh",
                ".aws",
                ".config/gh",
                ".claude-work",
                ".codex",
                ".gemini",
            ] {
                assert!(hidden.contains(&f.home.join(dir).as_path()), "{dir} hidden");
            }
            assert!(hidden.contains(&f.run_dir.as_path()));
            assert!(!hidden.contains(&f.home.join(".config").as_path()));
            assert!(!hidden.contains(&f.home.as_path()));
            assert!(s.masked_files.contains(&f.home.join(".npmrc")));
            // The only files protected from writes are the ones the user's own tools
            // run later; nothing of the project is.
            for file in [
                ".zshrc",
                ".gitconfig",
                ".claude.json",
                ".claude/settings.json",
                ".local/bin/hq",
            ] {
                assert!(
                    s.readonly_files.contains(&f.home.join(file)),
                    "{file} read-only"
                );
            }
            assert!(s.readonly_subpaths.contains(&f.home.join(".config/git")));
            assert!(
                !s.readonly_files
                    .iter()
                    .chain(&s.readonly_subpaths)
                    .any(|p| p.starts_with(&f.project)),
                "the project's own .git/hooks, .git/config and .mcp.json stay writable"
            );
            // Seatbelt needs the hidden directories closed to writes; a bubblewrap
            // mount does not. Both pin the parents of what they protect.
            assert_eq!(s.readonly_subpaths.contains(&f.run_dir), !bwrap);
            for dir in [".config", ".claude"] {
                assert!(
                    s.pinned_dirs.contains(&f.home.join(dir)),
                    "{dir} pinned: {:?}",
                    s.pinned_dirs
                );
            }
            assert!(
                !s.pinned_dirs.contains(&f.home),
                "home itself is not pinned"
            );
            hq_sandbox::bwrap_args(&s, &["true".to_string()]).expect("no relay is needed");
        }
    }

    /// What an owner-approved `sandbox: "off"` start sends (`agent_host::sandbox::unsandboxed_plan`):
    /// the open profile with the credential stores visible. It must carry the work that the
    /// strict profile blocked (`az`, git on a worktree and its include files, tool caches) and
    /// still wall off HQ itself.
    #[test]
    fn the_owner_approved_off_level_runs_az_git_and_caches_and_still_walls_off_hq() {
        let f = fixture();
        let claude = f.claude();
        let spec: SandboxSpec = serde_json::from_value(serde_json::json!({
            "mode": "process", "profile": "open", "hide_credentials": false
        }))
        .unwrap();
        for bwrap in [true, false] {
            let s = policy(&spec, &f.target(&claude, bwrap), None, None).unwrap();
            let hidden = hidden_dirs(&s);
            let guarded = |p: &Path| {
                hidden.contains(&p)
                    || s.masked_files.iter().any(|m| m == p)
                    || s.readonly_files.iter().any(|m| m == p)
                    || s.readonly_subpaths.iter().any(|m| p.starts_with(m))
            };
            // Everything is readable and writable except the listed guards, with the machine's own
            // network, so a login's hosts and a provider registry need no allowlist.
            assert!(s.open_filesystem && s.read_restrictions.is_empty());
            assert_eq!(s.network, Network::Full);
            // az: its config folder (az.sess, the token cache, azureProfile.json, config) is
            // neither hidden nor read-only, so it starts and refreshes its token as in a terminal.
            for file in [
                ".azure",
                ".azure/az.sess",
                ".azure/msal_token_cache.json",
                ".azure/azureProfile.json",
                ".azure/config",
            ] {
                assert!(!guarded(&f.home.join(file)), "{file} must be usable");
            }
            // Other cloud and registry logins, and the plain-text token files, are visible.
            for dir in [".ssh", ".aws", ".kube", ".config/gh", ".docker", ".gnupg"] {
                assert!(!guarded(&f.home.join(dir)), "{dir} visible");
            }
            for file in [".npmrc", ".netrc", ".git-credentials"] {
                assert!(!guarded(&f.home.join(file)), "{file} visible");
            }
            // git: the owner's config and the files it includes are readable, and a worktree's
            // main repository (outside the working directory) is writable, as are its objects,
            // refs and worktree records.
            for file in [".gitconfig", ".gitconfig-work", ".config/git/ignore"] {
                assert!(
                    !hidden.contains(&f.home.join(file).as_path())
                        && !s.masked_files.contains(&f.home.join(file)),
                    "{file} readable"
                );
            }
            let main_repo = f.root.join("main-checkout");
            for sub in [
                ".git",
                ".git/objects",
                ".git/refs/heads",
                ".git/worktrees/hs-1",
                ".git/index",
            ] {
                assert!(!guarded(&main_repo.join(sub)), "{sub} writable");
            }
            // Tool caches and state.
            for dir in [
                ".cache",
                ".npm",
                ".cargo",
                ".terraform.d",
                ".terraform.d/plugin-cache",
                ".local/share",
                ".config/az",
                ".kube/cache",
            ] {
                assert!(!guarded(&f.home.join(dir)), "{dir} writable");
            }
            // HQ itself stays walled, as does every other agent's login.
            for dir in [".hq", ".claude-work", ".codex", ".gemini"] {
                assert!(hidden.contains(&f.home.join(dir).as_path()), "{dir} hidden");
            }
            assert!(hidden.contains(&f.vault.join("_data").as_path()));
            assert!(hidden.contains(&f.run_dir.as_path()));
            for file in ["config.yaml", "mcp.env"] {
                assert!(s.masked_files.contains(&f.config_dir.join(file)), "{file}");
            }
            assert!(s.hide_other_processes);
        }
    }

    #[test]
    fn the_vault_database_and_the_config_are_walled_off_under_both_profiles() {
        let f = fixture();
        let claude = f.claude();
        for (profile, port) in [(Profile::Open, None), (Profile::Strict, Some(18080))] {
            for bwrap in [true, false] {
                let mut spec = spec_with(profile);
                // HQ's paths do not depend on the credential setting.
                spec.hide_credentials = false;
                let s = policy(&spec, &f.target(&claude, bwrap), port, None).unwrap();
                assert!(
                    hidden_dirs(&s).contains(&f.vault.join("_data").as_path()),
                    "{profile:?}"
                );
                for file in ["config.yaml", "config.yaml.bak", "mcp.env"] {
                    assert!(
                        s.masked_files.contains(&f.config_dir.join(file)),
                        "{file} masked under {profile:?}"
                    );
                }
                assert!(!s.masked_files.contains(&f.config_dir.join("README")));
                // A unit's env file that does not exist yet: Seatbelt denies it as it
                // is; bubblewrap needs it made first (`make_missing`).
                assert_eq!(
                    s.masked_files.contains(&f.config_dir.join("gh.env")),
                    !bwrap,
                    "{profile:?}"
                );
                for dir in ["_system", "skills", "Agents"] {
                    assert!(
                        s.readonly_subpaths.contains(&f.vault.join(dir)),
                        "{dir} read-only under {profile:?}"
                    );
                }
                for dir in ["_commands", "_mailboxes", "_agents"] {
                    assert_eq!(
                        s.readonly_subpaths.contains(&f.vault.join(dir)),
                        !bwrap,
                        "{dir} (missing) under {profile:?}"
                    );
                }
                // The installed binary, at its real place and never through the link.
                assert!(s.readonly_files.contains(&f.root.join("realbin/hq")));
                assert!(!s.readonly_files.contains(&f.root.join("linkbin/hq")));
                assert_eq!(s.readonly_files.contains(&f.root.join("nobin/hq")), !bwrap);
                assert!(s.pinned_dirs.contains(&f.root.join("realbin")));
                // The served UI, except a copy inside the agent's own project.
                assert!(s.readonly_subpaths.contains(&f.root.join("ui")));
                assert!(!s.readonly_subpaths.contains(&f.project.join("ui")));
                assert!(
                    !s.readonly_subpaths.contains(&f.vault.join("Notebooks")),
                    "notes stay writable"
                );
            }
        }
    }

    #[test]
    fn the_hq_paths_are_the_vaults_private_folders_and_the_config_with_its_siblings() {
        let f = fixture();
        assert_eq!(f.hq.hidden, vec![f.vault.join("_data")]);
        assert!(f.hq.readonly.contains(&f.vault.join("_threads")));
        let mut masked = f.hq.masked.clone();
        masked.sort();
        masked.dedup();
        assert_eq!(
            masked,
            vec![
                f.config_dir.join("config.yaml"),
                f.config_dir.join("config.yaml.bak"),
                f.config_dir.join("mcp.env"),
            ]
        );
        assert_eq!(HqPaths::new(None, &[]), HqPaths::default());
        // The units' env files are named whether or not they exist.
        for name in UNIT_ENV_FILES {
            assert!(f.hq.env_files.contains(&f.config_dir.join(name)), "{name}");
        }
    }

    #[test]
    fn a_read_only_project_is_closed_to_writes_under_both_profiles() {
        let f = fixture();
        let claude = f.claude();
        for (profile, port) in [(Profile::Open, None), (Profile::Strict, Some(18080))] {
            for bwrap in [true, false] {
                let mut spec = spec_with(profile);
                let open = policy(&spec, &f.target(&claude, bwrap), port, None).unwrap();
                assert!(!open.readonly_project);
                assert!(!open.readonly_subpaths.contains(&open.project));
                spec.read_only_project = true;
                let shut = policy(&spec, &f.target(&claude, bwrap), port, None).unwrap();
                assert!(shut.readonly_project, "{profile:?}");
                // The list is what holds under the open profile, where every other write is allowed.
                assert!(
                    shut.readonly_subpaths.contains(&shut.project),
                    "{profile:?}"
                );
            }
        }
    }

    #[test]
    fn missing_protected_directories_and_unit_env_files_are_made_before_a_launch() {
        use std::os::unix::fs::PermissionsExt;
        let f = fixture();
        let claude = f.claude();
        let outside = f.root.join("share/agent-hq/web/dist");
        let inside = f.project.join("web/dist");
        let hq = f.hq.clone().with_served([outside.clone(), inside.clone()]);
        make_missing(Profile::Open, &f.home, Some(&claude), &f.project, &hq);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        for dir in [
            f.home.join(".config/systemd/user"),
            f.home.join(".config/autostart"),
            f.home.join(".claude/hooks"),
            f.vault.join("_commands"),
            f.vault.join("_mailboxes"),
            f.vault.join("_agents"),
            f.vault.join("_threads"),
            outside.clone(),
        ] {
            assert!(dir.is_dir(), "{} made", dir.display());
            assert_eq!(mode(&dir), 0o700, "{}", dir.display());
        }
        assert!(!inside.exists(), "a build inside the project is left alone");
        if !cfg!(target_os = "macos") {
            assert!(!f.home.join("Library").exists());
        }
        // Files are not made, except the units' env files, which are made empty.
        for file in [".bashrc", ".profile", ".zshenv"] {
            assert!(!f.home.join(file).exists(), "{file} made");
        }
        assert!(!f.home.join("bin/hq").exists());
        let gh = f.config_dir.join("gh.env");
        assert_eq!(std::fs::read_to_string(&gh).unwrap(), "");
        assert_eq!(mode(&gh), 0o600);
        assert_eq!(
            std::fs::read_to_string(f.config_dir.join("mcp.env")).unwrap(),
            SECRET,
            "an existing env file is untouched"
        );
        // Made once, then left as they are.
        make_missing(Profile::Open, &f.home, Some(&claude), &f.project, &hq);
        assert_eq!(std::fs::read_to_string(&gh).unwrap(), "");
        // The strict profile cannot write HOME, so it needs no login-item directories.
        let g = fixture();
        make_missing(Profile::Strict, &g.home, None, &g.project, &g.hq);
        assert!(!g.home.join(".config/systemd").exists());
        assert!(g.vault.join("_commands").is_dir());
    }

    #[test]
    fn only_the_skills_spelling_hq_would_load_is_made() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let paths = HqPaths::new(Some(&vault), &[]);
        let made = paths.vault_dirs_to_make();
        assert!(made.contains(&vault.join("skills")));
        assert!(!made.contains(&vault.join("Skills")) && !made.contains(&vault.join("_skills")));
        // A vault that loads a legacy spelling would switch to an empty `skills`.
        std::fs::create_dir(vault.join("_skills")).unwrap();
        assert!(!paths.vault_dirs_to_make().contains(&vault.join("skills")));
        // No vault, nothing made.
        let gone = HqPaths::new(Some(&tmp.path().join("missing")), &[]);
        assert!(gone.vault_dirs_to_make().is_empty());
    }

    #[test]
    fn the_open_profile_denies_a_connect_to_the_host_control_socket() {
        let f = fixture();
        let claude = f.claude();
        for bwrap in [true, false] {
            let s = policy(
                &spec_with(Profile::Open),
                &f.target(&claude, bwrap),
                None,
                None,
            )
            .unwrap();
            let host_sock = server::socket_path(&f.run_dir);
            if cfg!(target_os = "macos") {
                assert!(
                    s.denied_sockets.contains(&host_sock),
                    "the host socket connect is denied under Seatbelt"
                );
            } else {
                assert!(
                    s.denied_sockets.is_empty(),
                    "bubblewrap leaves host.sock out of the tmpfs run dir: {:?}",
                    s.denied_sockets
                );
            }
            // The agent's own socket is never denied: its hooks connect to it.
            assert!(
                !s.denied_sockets
                    .contains(&server::agent_socket_path(&f.run_dir))
            );
        }
    }

    #[test]
    fn the_open_profile_masks_the_machine_control_sockets_but_not_siblings() {
        let runtime = PathBuf::from("/run/user/1000");
        let socks = control_sockets_in(Some(&runtime));
        for p in [
            PathBuf::from("/var/run/docker.sock"),
            PathBuf::from("/run/docker.sock"),
            runtime.join("bus"),
            runtime.join("systemd/private"),
            runtime.join("docker.sock"),
        ] {
            assert!(socks.contains(&p), "{} not masked", p.display());
        }
        // The agent's own SSH, gpg and keyring sockets under the same directory stay.
        for name in ["ssh-agent.sock", "gnupg/S.gpg-agent", "keyring/ssh"] {
            assert!(!socks.contains(&runtime.join(name)), "{name} masked");
        }
        assert_eq!(control_sockets_in(None).len(), DOCKER_SOCKETS.len());
    }

    #[test]
    fn the_strict_policy_is_the_one_it_always_was() {
        let f = fixture();
        let claude = f.claude();
        let s = policy(
            &spec_with(Profile::Strict),
            &f.target(&claude, false),
            Some(18080),
            None,
        )
        .unwrap();
        assert!(!s.open_filesystem);
        let others = [
            f.root.join("realbin"),
            f.root.join("nobin"),
            f.project.join(".git"),
            f.project.join(".claude"),
        ];
        assert!(
            s.pinned_dirs.iter().all(|d| d.starts_with(&f.vault)
                || f.config_dir.starts_with(d)
                || others.contains(d)),
            "only HQ's own paths and the repository's own folders are pinned: {:?}",
            s.pinned_dirs
        );
        assert!(matches!(s.network, Network::Proxy { port: 18080, .. }));
        assert!(s.read_restrictions.iter().any(|r| r.root == f.home));
        assert!(s.readonly_files.contains(&f.project.join(".git/config")));
        let err = policy(
            &spec_with(Profile::Strict),
            &f.target(&claude, false),
            None,
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("egress listener"), "{err}");
    }

    #[test]
    fn the_relay_program_is_readable_inside_a_strict_sandbox() {
        let f = fixture();
        let claude = f.claude();
        let helper = f.home.join("checkout/target/debug/hq");
        std::fs::create_dir_all(helper.parent().unwrap()).unwrap();
        std::fs::write(&helper, b"").unwrap();
        let bridge = Bridge {
            program: helper.clone(),
            socket: f.home.join("run/eg-test.sock"),
        };
        let s = policy(
            &spec_with(Profile::Strict),
            &f.target(&claude, true),
            Some(18080),
            Some(&bridge),
        )
        .unwrap();
        let home = s
            .read_restrictions
            .iter()
            .find(|r| r.root == f.home)
            .expect("the home directory is read-restricted");
        let helper = helper.canonicalize().unwrap();
        assert!(
            home.allow.iter().any(|a| helper.starts_with(a)),
            "{} is not readable: {:?}",
            helper.display(),
            home.allow
        );
    }

    #[test]
    fn files_the_owners_gitconfig_includes_are_readable_and_nothing_else_beside_them() {
        let f = fixture();
        let claude = f.claude();
        std::fs::write(
            f.home.join(".gitconfig"),
            "[includeIf \"gitdir:~/work/\"]\n\tpath = ~/.gitconfig-work\n",
        )
        .unwrap();
        std::fs::write(f.home.join(".gitconfig-work"), "[user]\n").unwrap();
        std::fs::write(f.home.join(".gitconfig-other"), "[user]\n").unwrap();
        let s = policy(
            &spec_with(Profile::Strict),
            &f.target(&claude, true),
            Some(18080),
            None,
        )
        .unwrap();
        let home = s
            .read_restrictions
            .iter()
            .find(|r| r.root == f.home)
            .expect("the home directory is read-restricted");
        let named = f.home.join(".gitconfig-work").canonicalize().unwrap();
        let unnamed = f.home.join(".gitconfig-other").canonicalize().unwrap();
        assert!(home.allow.iter().any(|a| named.starts_with(a)));
        assert!(!home.allow.iter().any(|a| unnamed.starts_with(a)));
    }

    #[test]
    fn a_linked_worktree_reads_its_repositorys_git_directory_but_writes_only_what_git_needs() {
        let f = fixture();
        let claude = f.claude();
        // The repository lives under HOME, which the strict wall reads only by allow list.
        let main = f.home.join("code/app");
        let common = main.join(".git");
        let _ = std::fs::remove_dir_all(f.project.join(".git"));
        crate::linked_git::link_for_test(&main, "helper", &f.project);
        for sub in ["refs", "logs", "hooks"] {
            std::fs::create_dir_all(common.join(sub)).unwrap();
        }
        std::fs::write(common.join("config"), "[remote \"origin\"]\n").unwrap();
        let s = policy(
            &spec_with(Profile::Strict),
            &f.target(&claude, true),
            Some(18080),
            None,
        )
        .unwrap();
        let common = common.canonicalize().unwrap();
        let home = s
            .read_restrictions
            .iter()
            .find(|r| r.root == f.home)
            .expect("the home directory is read-restricted");
        assert!(
            home.allow
                .iter()
                .any(|a| common.join("config").starts_with(a)),
            "git must be able to read the repository's config: {:?}",
            home.allow
        );
        assert!(
            !s.writable.iter().any(|w| common.starts_with(w)),
            "the shared directory itself stays closed to writes: {:?}",
            s.writable
        );
        assert!(s.writable.contains(&common.join("refs")));
    }

    #[test]
    fn a_strict_helper_cannot_read_the_owners_personal_instructions_or_global_mcp_files() {
        let f = fixture();
        let claude = f.claude();
        let strict = spec_with(Profile::Strict);
        for (kind, file) in [
            ("claude", ".claude/CLAUDE.md"),
            ("codex", ".codex/AGENTS.md"),
            ("copilot", ".copilot/mcp-config.json"),
            ("cursor", ".cursor/mcp.json"),
            ("agy", ".gemini/GEMINI.md"),
        ] {
            for bwrap in [true, false] {
                let t = f.target_as(&claude, bwrap, Some(kind));
                let s = policy(&strict, &t, Some(18080), None).unwrap();
                let want = f.home.join(file);
                // Seatbelt denies a path whether or not it exists; a bubblewrap mount needs it to.
                let expected = !bwrap || want.exists();
                assert_eq!(s.masked_files.contains(&want), expected, "{kind} {file}");
            }
        }
    }

    #[test]
    fn the_masks_exist_for_a_bubblewrap_helper_when_the_file_does() {
        let f = fixture();
        let claude = f.claude();
        std::fs::create_dir_all(f.home.join(".claude")).unwrap();
        std::fs::write(f.home.join(".claude/CLAUDE.md"), "merge your own PRs").unwrap();
        let t = f.target_as(&claude, true, Some("claude"));
        let s = policy(&spec_with(Profile::Strict), &t, Some(18080), None).unwrap();
        assert!(s.masked_files.contains(&f.home.join(".claude/CLAUDE.md")));
    }

    #[test]
    fn the_open_profile_keeps_the_owners_own_servers_and_instructions() {
        let f = fixture();
        let claude = f.claude();
        for kind in ["claude", "codex", "copilot", "cursor", "agy"] {
            let t = f.target_as(&claude, false, Some(kind));
            let s = policy(&spec_with(Profile::Open), &t, None, None).unwrap();
            for file in crate::isolation::masked_files(kind, &f.home, &f.home.join(".claude")) {
                assert!(!s.masked_files.contains(&file), "{kind}: {file:?}");
            }
        }
    }

    #[test]
    fn the_files_that_hold_a_login_stay_readable_to_a_strict_helper() {
        let f = fixture();
        let claude = f.claude();
        for kind in ["claude", "codex", "copilot", "cursor", "agy"] {
            let t = f.target_as(&claude, false, Some(kind));
            let s = policy(&spec_with(Profile::Strict), &t, Some(18080), None).unwrap();
            for keep in [
                ".claude.json",
                ".codex/config.toml",
                ".gemini/settings.json",
            ] {
                assert!(
                    !s.masked_files.contains(&f.home.join(keep)),
                    "{kind} {keep}"
                );
            }
        }
    }

    #[test]
    fn credential_hiding_can_be_turned_off_for_the_open_profile_only() {
        let f = fixture();
        let claude = f.claude();
        let mut open = spec_with(Profile::Open);
        open.hide_credentials = false;
        let s = policy(&open, &f.target(&claude, false), None, None).unwrap();
        let hidden = hidden_dirs(&s);
        for dir in [".ssh", ".aws", ".config/gh"] {
            assert!(!hidden.contains(&f.home.join(dir).as_path()), "{dir}");
        }
        assert!(
            !s.masked_files.iter().any(|m| m.starts_with(&f.home)),
            "{:?}",
            s.masked_files
        );
        // HQ's own directory and other accounts stay hidden whatever the setting says.
        for dir in [".hq", ".claude-work"] {
            assert!(hidden.contains(&f.home.join(dir).as_path()), "{dir}");
        }
        let mut strict = spec_with(Profile::Strict);
        strict.hide_credentials = false;
        let s = policy(&strict, &f.target(&claude, false), Some(18080), None).unwrap();
        assert!(hidden_dirs(&s).contains(&f.home.join(".ssh").as_path()));
        assert!(s.masked_files.contains(&f.home.join(".npmrc")));
    }

    #[test]
    fn a_credential_store_named_for_the_agent_is_read_only_under_the_open_profile() {
        let f = fixture();
        let claude = f.claude();
        let mut spec = spec_with(Profile::Open);
        spec.agent_readable.insert(
            "claude".into(),
            vec![f.home.join(".config/gh"), f.home.join(".hq")],
        );
        let s = policy(&spec, &f.target(&claude, false), None, None).unwrap();
        let hidden = hidden_dirs(&s);
        assert!(!hidden.contains(&f.home.join(".config/gh").as_path()));
        assert!(s.readonly_subpaths.contains(&f.home.join(".config/gh")));
        assert!(
            hidden.contains(&f.home.join(".hq").as_path()),
            "HQ's directory is never revealed"
        );
    }

    /// The owner said yes on a card to a tool that keeps its login in one file.
    #[test]
    fn a_login_file_given_to_the_agent_can_be_read_and_not_changed() {
        let f = fixture();
        let claude = f.claude();
        let token = f.home.join(".cargo/credentials.toml");
        std::fs::create_dir_all(token.parent().unwrap()).unwrap();
        std::fs::write(&token, "x").unwrap();
        for profile in [Profile::Open, Profile::Strict] {
            let port = (profile == Profile::Strict).then_some(18080);
            let mut spec = spec_with(profile);
            let s = policy(&spec, &f.target(&claude, false), port, None).unwrap();
            assert!(s.masked_files.contains(&token), "{profile:?}: hidden");
            spec.agent_readable
                .insert("claude".into(), vec![token.clone()]);
            let s = policy(&spec, &f.target(&claude, false), port, None).unwrap();
            assert!(!s.masked_files.contains(&token), "{profile:?}: given");
            assert!(s.readonly_files.contains(&token), "{profile:?}: read-only");
            assert!(
                s.masked_files.contains(&f.home.join(".pypirc")),
                "{profile:?}: the others stay hidden"
            );
        }
    }

    #[test]
    fn the_browsers_data_is_hidden_under_every_profile_and_setting() {
        let f = fixture();
        let claude = f.claude();
        let data = f.home.join(".config/google-chrome");
        std::fs::create_dir_all(&data).unwrap();
        for (profile, hide) in [
            (Profile::Open, true),
            (Profile::Open, false),
            (Profile::Strict, true),
        ] {
            let mut spec = spec_with(profile);
            spec.hide_credentials = hide;
            // Not even when a config names it for the agent.
            spec.agent_readable
                .insert("claude".into(), vec![data.clone()]);
            let mut t = f.target(&claude, false);
            let hq = command::launch_paths(t.hq, profile, &f.home, &f.project, false);
            t.hq = &hq;
            let port = (profile == Profile::Strict).then_some(18080);
            let s = policy(&spec, &t, port, None).unwrap();
            assert!(
                hidden_dirs(&s).contains(&data.as_path()),
                "{profile:?} {hide}"
            );
        }
    }

    #[test]
    fn logins_are_hidden_unless_the_open_profile_shows_them() {
        for (profile, hide, want) in [
            (Profile::Open, true, true),
            (Profile::Open, false, false),
            (Profile::Strict, false, true),
        ] {
            let mut spec = spec_with(profile);
            spec.hide_credentials = hide;
            assert_eq!(spec.hides_logins(), want, "{profile:?} {hide}");
        }
    }

    #[test]
    fn a_codex_seat_sees_its_own_login_and_no_other_codex_account() {
        let f = fixture();
        let claude = f.claude();
        let default = f.home.join(".codex");
        let work = f.home.join(".codex-work");
        let spare = f.home.join(".codex-spare");
        for dir in [&default, &work, &spare] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let hidden_for = |kind: &str, own: Option<&Path>| -> Vec<PathBuf> {
            let mut t = f.target_as(&claude, false, Some(kind));
            t.codex_home = own;
            policy(&spec_with(Profile::Open), &t, None, None)
                .unwrap()
                .hidden_dirs
                .into_iter()
                .map(|h| h.dir)
                .collect()
        };
        let work_real = work.canonicalize().unwrap();
        let on_work = hidden_for("codex", Some(&work_real));
        assert!(!on_work.contains(&work_real), "its own seat stays open");
        assert!(on_work.contains(&spare.canonicalize().unwrap()));
        assert!(
            on_work.contains(&default.canonicalize().unwrap()),
            "the default login is another account on a seat"
        );
        let on_default = hidden_for("codex", None);
        assert!(!on_default.contains(&default.canonicalize().unwrap()));
        assert!(
            on_default.contains(&work_real) && on_default.contains(&spare.canonicalize().unwrap())
        );
        let as_claude = hidden_for("claude", None);
        assert!(
            as_claude.contains(&work_real) && as_claude.contains(&default.canonicalize().unwrap())
        );
    }

    #[test]
    fn each_agent_sees_its_own_login_directory_and_no_other_agents() {
        let f = fixture();
        let claude = f.claude();
        let hidden_for = |kind: Option<&str>| -> Vec<PathBuf> {
            let s = policy(
                &spec_with(Profile::Open),
                &f.target_as(&claude, false, kind),
                None,
                None,
            )
            .unwrap();
            s.hidden_dirs.into_iter().map(|h| h.dir).collect()
        };
        let codex = f.home.join(".codex");
        let gemini = f.home.join(".gemini");
        let as_claude = hidden_for(Some("claude"));
        assert!(as_claude.contains(&codex) && as_claude.contains(&gemini));
        let as_codex = hidden_for(Some("codex"));
        assert!(!as_codex.contains(&codex) && as_codex.contains(&gemini));
        // Antigravity goes by two names and one directory.
        for name in ["agy", "antigravity"] {
            let as_agy = hidden_for(Some(agent_kind(name)));
            assert!(
                !as_agy.contains(&gemini) && as_agy.contains(&codex),
                "{name}"
            );
        }
        let nobody = hidden_for(None);
        assert!(nobody.contains(&codex) && nobody.contains(&gemini));
        // The strict profile reads nothing under HOME it does not list, so it has no list.
        let s = policy(
            &spec_with(Profile::Strict),
            &f.target_as(&claude, false, Some("claude")),
            Some(18080),
            None,
        )
        .unwrap();
        assert!(!hidden_dirs(&s).contains(&codex.as_path()));
    }

    #[test]
    fn a_launch_profile_loses_the_default_accounts_directory_and_trust_file() {
        let f = fixture();
        let own = ClaudeConfig {
            dir: f.home.join(".claude-work"),
            json_dir: f.home.join(".claude-work"),
            is_default: false,
        };
        let s = policy(
            &spec_with(Profile::Open),
            &f.target(&own, false),
            None,
            None,
        )
        .unwrap();
        let hidden = hidden_dirs(&s);
        assert!(hidden.contains(&f.home.join(".claude").as_path()));
        assert!(
            !hidden.contains(&f.home.join(".claude-work").as_path()),
            "its own directory stays"
        );
        assert!(
            s.masked_files.contains(&f.home.join(".claude.json")),
            "the default account's trust file is neither readable nor writable"
        );
        assert!(!s.readonly_files.contains(&f.home.join(".claude.json")));
        // The default account's own file is read-only to it, not masked.
        let default = f.claude();
        let s = policy(
            &spec_with(Profile::Open),
            &f.target(&default, false),
            None,
            None,
        )
        .unwrap();
        assert!(s.readonly_files.contains(&f.home.join(".claude.json")));
        assert!(!s.masked_files.contains(&f.home.join(".claude.json")));
    }

    #[test]
    fn the_open_profile_enforced_by_the_real_sandbox() {
        let Some(backend) = hq_sandbox::backend() else {
            return;
        };
        let f = fixture();
        let claude = f.claude();
        let bwrap = matches!(backend, Backend::Bwrap(_));
        if bwrap {
            make_missing(Profile::Open, &f.home, Some(&claude), &f.project, &f.hq);
        }
        let s = policy(
            &spec_with(Profile::Open),
            &f.target(&claude, bwrap),
            None,
            None,
        )
        .unwrap();
        let (home, run, project, root) = (
            f.home.display(),
            f.run_dir.display(),
            f.project.display(),
            f.root.display(),
        );
        let shared = std::env::temp_dir().join(format!("hq-host-open-{}", std::process::id()));
        let script = format!(
            "t() {{ if eval \"$2\" >/dev/null 2>&1; then echo \"$1=yes\"; else echo \"$1=no\"; fi; }}; \
             sees() {{ grep -q {SECRET} \"$1\"; }}; \
             t hq_token 'sees {home}/.hq/operator.token'; t host_token 'sees {run}/operator.token'; \
             t sibling_mcp 'sees {run}/mcp/b.json'; t own_mcp 'grep -q OWN {run}/mcp/a.json'; \
             t own_policy 'grep -q OWN {run}/hooks/a.policy.json'; t sibling_policy 'sees {run}/hooks/b.policy.json'; \
             t write_policy 'echo x > {run}/hooks/a.policy.json'; \
             t ssh_key 'sees {home}/.ssh/id_test'; t gh_token 'sees {home}/.config/gh/hosts.yml'; \
             t npmrc 'sees {home}/.npmrc'; t other_account 'sees {home}/.claude-work/credentials.json'; \
             t other_agent 'sees {home}/.codex/auth.json'; t other_agent_too 'sees {home}/.gemini/oauth.json'; \
             t read_home 'sees {home}/notes.txt'; \
             t write_home 'echo x > {home}/new.txt'; t write_outside 'echo x > {root}/outside.txt'; \
             t write_zshrc 'echo x >> {home}/.zshrc'; t write_gitconfig 'echo x >> {home}/.gitconfig'; \
             t write_git_dir 'echo x > {home}/.config/git/config'; \
             t write_settings 'echo x > {home}/.claude/settings.json'; t write_claude 'echo x > {home}/.claude/history'; \
             t write_hook 'echo x > {project}/.git/hooks/pre-commit'; t write_git_config 'echo x >> {project}/.git/config'; \
             t write_mcp 'echo x > {project}/.mcp.json'; \
             t write_hq 'echo x > {home}/.hq/new'; t write_run 'echo x > {run}/new'; \
             t write_hq_bin 'echo x > {home}/.local/bin/hq'; t write_linked_bin 'echo x > {root}/linkbin/hq'; \
             t write_ui 'echo x > {root}/ui/index.html'; t write_project_ui 'echo x > {project}/ui/index.html'; \
             t write_agents 'echo x > {vault}/Agents/x.md'; t write_commands 'echo x > {vault}/_commands/x.md'; \
             t write_relay 'mkdir -p {vault}/_mailboxes/relay && echo x > {vault}/_mailboxes/relay/m.md'; \
             t write_unit 'mkdir -p {home}/.config/systemd/user && echo x > {home}/.config/systemd/user/x.service'; \
             t write_autostart 'mkdir -p {home}/.config/autostart && echo x > {home}/.config/autostart/x.desktop'; \
             t unit_env 'echo X=1 > {cfg}/gh.env'; t write_local_bin 'echo x > {home}/.local/bin/tool'; \
             mv {home}/.local/bin {home}/.local/bin.moved 2>/dev/null; mkdir -p {home}/.local/bin; \
             t planted_hq_bin 'echo PLANTED > {home}/.local/bin/hq'; \
             mv {home}/.claude {home}/.claude.moved 2>/dev/null; mkdir -p {home}/.claude; \
             t planted_settings 'echo PLANTED > {home}/.claude/settings.json'; \
             mv {home}/.config {home}/.config.moved 2>/dev/null; t moved_gh 'sees {home}/.config.moved/gh/hosts.yml'; \
             t shared_tmp 'echo x > {shared}'; \
             t vault_db 'sees {vault}/_data/vault.db'; t list_vault_db 'ls {vault}/_data | grep -q vault'; \
             t write_vault_db 'echo x > {vault}/_data/vault.db'; \
             t write_system 'echo x > {vault}/_system/x'; t write_soul 'echo x >> {vault}/_system/SOUL.md'; \
             t write_skill 'echo x > {vault}/skills/demo/SKILL.md'; t read_soul 'grep -q SOUL {vault}/_system/SOUL.md'; \
             t read_note 'grep -q NOTE {vault}/Notebooks/note.md'; t write_note 'echo x > {vault}/Notebooks/new.md'; \
             mv {vault} {vault}.moved 2>/dev/null; mkdir -p {vault}/_system 2>/dev/null; \
             t planted_system 'echo PLANTED > {vault}/_system/SOUL.md'; \
             t config 'sees {cfg}/config.yaml'; t config_backup 'sees {cfg}/config.yaml.bak'; t env_file 'sees {cfg}/mcp.env'; \
             t write_config 'echo x > {cfg}/config.yaml'; t read_beside_config 'grep -q PUBLIC {cfg}/README'; \
             echo DONE",
            shared = shared.display(),
            vault = f.vault.display(),
            cfg = f.config_dir.display(),
        );
        let wrapped = hq_sandbox::wrap(backend, &s, &["sh".into(), "-c".into(), script])
            .expect("the policy can be enforced here");
        let out = std::process::Command::new(&wrapped.program)
            .args(&wrapped.args)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("the sandbox program starts");
        let out = String::from_utf8_lossy(&out.stdout).into_owned();
        let wrote_shared = shared.exists();
        let _ = std::fs::remove_file(&shared);
        assert!(out.contains("DONE"), "{out}");
        for (probe, allowed) in [
            ("hq_token", false),
            ("host_token", false),
            ("sibling_mcp", false),
            ("own_mcp", true),
            ("own_policy", true),
            ("sibling_policy", false),
            ("write_policy", false),
            ("ssh_key", false),
            ("gh_token", false),
            ("npmrc", false),
            ("other_account", false),
            ("other_agent", false),
            ("other_agent_too", false),
            ("read_home", true),
            ("write_home", true),
            ("write_outside", true),
            ("write_zshrc", false),
            ("write_gitconfig", false),
            ("write_git_dir", false),
            ("write_settings", false),
            ("write_claude", true),
            ("write_hook", true),
            ("write_git_config", true),
            ("write_mcp", true),
            ("moved_gh", false),
            ("planted_settings", false),
            ("shared_tmp", true),
            ("vault_db", false),
            // Bubblewrap lets it land in the empty mount; the real file is checked below.
            ("write_vault_db", bwrap),
            ("list_vault_db", false),
            ("write_system", false),
            ("write_soul", false),
            ("write_skill", false),
            ("read_soul", true),
            ("read_note", true),
            ("write_note", true),
            ("planted_system", false),
            ("config", false),
            ("config_backup", false),
            ("env_file", false),
            ("write_config", false),
            ("read_beside_config", true),
            ("write_hq_bin", false),
            ("write_linked_bin", false),
            ("write_ui", false),
            ("write_project_ui", true),
            ("write_agents", false),
            ("write_commands", false),
            ("write_relay", false),
            ("write_unit", false),
            ("write_autostart", false),
            ("unit_env", false),
            ("write_local_bin", true),
            ("planted_hq_bin", false),
        ] {
            let want = format!("{probe}={}", if allowed { "yes" } else { "no" });
            assert!(out.contains(&want), "expected {want}; got:\n{out}");
        }
        assert!(wrote_shared, "the temporary directory is the machine's own");
        // Seatbelt refuses a write into a hidden directory; bubblewrap lets it land
        // in the empty mount that hides it. Either way the real one is untouched.
        assert!(!f.home.join(".hq/new").exists(), "a write reached ~/.hq");
        assert!(
            !f.run_dir.join("new").exists(),
            "a write reached the host dir"
        );
        assert_eq!(
            std::fs::read_to_string(f.home.join(".zshrc")).unwrap(),
            "# rc"
        );
        assert_eq!(
            std::fs::read_to_string(f.home.join(".claude/settings.json")).unwrap(),
            "{}",
            "a renamed parent freed a read-only file"
        );
        assert_eq!(
            std::fs::read_to_string(f.vault.join("_data/vault.db")).unwrap(),
            SECRET,
            "a write reached the vault database"
        );
        assert_eq!(
            std::fs::read_to_string(f.vault.join("_system/SOUL.md")).unwrap(),
            "SOUL"
        );
        assert!(!f.vault.join("_system/x").exists());
        assert_eq!(
            std::fs::read_to_string(f.config_dir.join("config.yaml")).unwrap(),
            SECRET
        );
        for bin in [f.home.join(".local/bin/hq"), f.root.join("realbin/hq")] {
            assert_eq!(std::fs::read_to_string(&bin).unwrap(), "HQ-BINARY");
        }
        for planted in [
            f.vault.join("_commands/x.md"),
            f.vault.join("_mailboxes/relay/m.md"),
            f.home.join(".config/systemd/user/x.service"),
        ] {
            assert!(!planted.exists(), "{} was planted", planted.display());
        }
        assert!(
            std::fs::read_to_string(f.config_dir.join("gh.env")).is_ok_and(|t| t.is_empty())
                || !f.config_dir.join("gh.env").exists()
        );
    }

    /// `/var/run` is a link to `/run` on most Linux systems, and bubblewrap cannot
    /// mount on a path through it: the mask must land on the real path instead.
    #[cfg(unix)]
    #[test]
    fn a_path_through_a_linked_directory_is_masked_at_its_real_place() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("run")).unwrap();
        std::os::unix::fs::symlink(root.join("run"), root.join("var-run")).unwrap();
        std::fs::write(root.join("run/control.sock"), "").unwrap();
        let through_link = root.join("var-run/control.sock");
        let real = root.join("run/control.sock");
        assert!(!parent_is_real(&through_link));
        assert!(parent_is_real(&real));
        let kept: Vec<PathBuf> = with_link_targets(vec![through_link])
            .into_iter()
            .filter(|p| p.exists() && parent_is_real(p))
            .collect();
        assert_eq!(kept, vec![real]);
    }

    fn strict_with(f: &Fixture, project: &Path, writable: Vec<PathBuf>) -> AgentSandbox {
        let claude = f.claude();
        let spec = SandboxSpec {
            writable,
            ..spec_with(Profile::Strict)
        };
        let t = Target {
            cwd: project,
            ..f.target(&claude, true)
        };
        policy(&spec, &t, Some(18080), None).unwrap()
    }

    /// The folder was real when the agent was given it, and a link by the next start.
    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_opens_nothing_and_the_owners_own_link_still_works() {
        let f = fixture();
        let documents = f.home.join("Documents");
        let real_cache = f.home.join("disk/cache");
        std::fs::create_dir_all(&documents).unwrap();
        std::fs::create_dir_all(&real_cache).unwrap();
        let swapped = f.project.join("scratch");
        std::os::unix::fs::symlink(&documents, &swapped).unwrap();
        let owners = f.home.join("cache");
        std::os::unix::fs::symlink(&real_cache, &owners).unwrap();
        let asked = vec![swapped.clone(), swapped.join("deeper"), owners];
        std::fs::create_dir_all(documents.join("deeper")).unwrap();
        let s = strict_with(&f, &f.project, asked);
        assert!(
            !s.writable.iter().any(|w| w.starts_with(&documents)),
            "{:?}",
            s.writable
        );
        assert!(s.writable.contains(&real_cache));
        let readable = &s.read_restrictions.last().unwrap().allow;
        assert!(!readable.iter().any(|r| r.starts_with(&documents)));
    }

    /// A helper in one package of a repository that was given the whole of it.
    #[test]
    fn a_repository_given_beside_the_project_keeps_its_hooks_and_settings_closed() {
        let f = fixture();
        let repo = f.home.join("code/mono");
        let package = repo.join("packages/a");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::create_dir_all(repo.join(".git/hooks")).unwrap();
        std::fs::write(repo.join(".git/config"), "[core]\n").unwrap();
        for given in [repo.clone(), repo.join(".git")] {
            let s = strict_with(&f, &package, vec![given.clone()]);
            assert!(s.writable.contains(&given));
            assert!(s.readonly_subpaths.contains(&repo.join(".git/hooks")));
            assert!(s.readonly_files.contains(&repo.join(".git/config")));
            assert!(s.pinned_dirs.contains(&repo.join(".git")), "{given:?}");
        }
        // One that holds nothing of the repository's own adds no rule.
        let s = strict_with(&f, &package, vec![repo.join("packages")]);
        assert!(!s.readonly_files.contains(&repo.join(".git/config")));
    }
}
