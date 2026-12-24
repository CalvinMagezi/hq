//! A process sandbox for one coding agent: what it may read, write, see and
//! reach, turned into the command line of the platform's sandbox program
//! (`sandbox-exec` on macOS, `bwrap` on Linux). The agent runs as the same user
//! as the host, so this is what keeps it away from the host's own secrets (its
//! operator token, the other agents' tokens, their environments) and from every
//! network but the one the policy names.
//!
//! The policy is plain data. Callers resolve it to real paths first (macOS
//! matches the resolved path, so `/tmp` must be `/private/tmp`); `canonical`
//! does that for a list. Nothing here runs the agent.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Where macOS ships sandbox-exec.
const SANDBOX_EXEC_PATH: &str = "/usr/bin/sandbox-exec";

/// A directory whose contents are unreadable except for the listed files. Its
/// entries stay visible to `stat` (Claude Code stats every parent of a file it
/// reads and refuses a path it cannot examine), but a listing and a read are
/// refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenDir {
    pub dir: PathBuf,
    /// Files (or sockets) inside it the agent may still use.
    pub allow: Vec<PathBuf>,
}

/// A tree the agent may read only where listed: everything under `root` is
/// unreadable except the `allow` paths. Hidden directories and masked files are
/// applied after it, so they win inside an allowed path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRestriction {
    pub root: PathBuf,
    pub allow: Vec<PathBuf>,
    /// Whether `root` itself can be listed (the names in it, nothing of what they hold). A program
    /// started there cannot tell its own folder on macOS without it. Seatbelt only: bubblewrap's
    /// `root` is a new folder that holds what is let in and nothing else.
    pub list_root: bool,
}

/// What the agent may reach over the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Network {
    /// No restriction from the sandbox.
    Full,
    /// No outbound connections at all.
    Off,
    /// Outbound only to `localhost:<port>` (an egress proxy that applies a
    /// domain allowlist) and to the listed unix sockets. Seatbelt can allow one
    /// loopback port; bubblewrap has no network at all in its new namespace, so
    /// it needs a `relay` that listens on that port inside the sandbox and
    /// forwards to a unix socket the host serves.
    Proxy {
        port: u16,
        unix_sockets: Vec<PathBuf>,
        relay: Option<Relay>,
        /// Further loopback ports reachable directly, any protocol (Seatbelt
        /// only: inside bubblewrap's namespace loopback is the sandbox's own).
        loopback_ports: Vec<u16>,
        /// Any loopback port except these (Seatbelt can allow one port or all of them, never a
        /// range, so the ports that must stay closed are listed). Seatbelt only.
        loopback_except: Option<Vec<u16>>,
    },
}

/// The in-sandbox half of the bridge to the egress proxy: `program host
/// sandbox-init` starts a relay on the proxy port that forwards to
/// `unix_socket`, then runs the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relay {
    pub program: PathBuf,
    pub unix_socket: PathBuf,
}

/// Everything one sandboxed agent is allowed, as resolved paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSandbox {
    /// Working directory of the agent; always writable.
    pub project: PathBuf,
    /// Writes are allowed everywhere except where the lists below say otherwise,
    /// and the machine's real devices stay available (a GPU, KVM, FUSE). `project`
    /// and `writable` then have nothing left to allow. Without it the filesystem
    /// is read-only apart from `project`, `writable` and `writable_files`.
    pub open_filesystem: bool,
    /// The working directory is not writable either: a command that may only look.
    pub readonly_project: bool,
    /// No plugged in device and no other program (a board, a phone, a debugger, a signal), and
    /// nothing left of a folder that is emptied: for a command nobody approved.
    pub alone: bool,
    /// Directories the agent may write under (besides `project`).
    pub writable: Vec<PathBuf>,
    /// Files the agent may write, with their temporary siblings
    /// (`<file>.*`), for programs that replace a file atomically.
    pub writable_files: Vec<PathBuf>,
    /// Files inside a writable root that must stay read-only.
    pub readonly_files: Vec<PathBuf>,
    /// Directories inside a writable root that must stay read-only.
    pub readonly_subpaths: Vec<PathBuf>,
    /// Directories that must not be renamed or removed, only because something
    /// protected lies below them: moving the parent would put the protected path
    /// out of reach of every rule that names it. Seatbelt denies the unlink.
    /// Bubblewrap binds each one over itself, since a mount point cannot be
    /// renamed: a read-only mount moves with its parent, so without the pin a
    /// renamed parent would free the protected path for a planted copy. Writes
    /// inside a pinned directory are unaffected.
    pub pinned_dirs: Vec<PathBuf>,
    /// Programs the agent may not start (macOS: a way out of the sandbox).
    pub denied_programs: Vec<PathBuf>,
    /// Mach services the agent may not look up (macOS).
    pub denied_services: Vec<String>,
    /// Files the agent can neither read nor write.
    pub masked_files: Vec<PathBuf>,
    pub hidden_dirs: Vec<HiddenDir>,
    /// Directories given a private empty tmpfs (bubblewrap only; Seatbelt lists
    /// the shared temporary directories as writable instead).
    pub private_tmp: Vec<PathBuf>,
    /// Reads under each root limited to listed paths, outermost root first (a
    /// restriction inside an earlier one narrows it).
    pub read_restrictions: Vec<ReadRestriction>,
    /// Hide other processes: their environments and their details.
    pub hide_other_processes: bool,
    /// Unix sockets the agent may not connect to even when `network` is `Full`.
    /// Seatbelt judges a unix-socket connect as `network-outbound`, so a hidden
    /// run directory (a file-read deny) does not stop a connect to the host
    /// control socket inside it; this denies the connect by path. Bubblewrap
    /// needs nothing here: a hidden directory is an empty tmpfs, so a socket not
    /// bound back is simply absent.
    pub denied_sockets: Vec<PathBuf>,
    pub network: Network,
}

/// A sandbox program available on this host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Backend {
    SandboxExec(PathBuf),
    Bwrap(PathBuf),
}

/// A command ready to run: the sandbox program and its arguments, ending with
/// the agent's own command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrapped {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

/// Why a policy cannot be enforced by this backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported(pub String);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unsupported {}

/// Wraps `argv` (the agent's program and arguments) for `backend`.
pub fn wrap(
    backend: &Backend,
    sandbox: &AgentSandbox,
    argv: &[String],
) -> Result<Wrapped, Unsupported> {
    match backend {
        Backend::SandboxExec(program) => {
            let mut args: Vec<OsString> = vec!["-p".into(), seatbelt_profile(sandbox).into()];
            args.extend(argv.iter().map(OsString::from));
            Ok(Wrapped {
                program: program.clone(),
                args,
            })
        }
        Backend::Bwrap(program) => Ok(Wrapped {
            program: program.clone(),
            args: bwrap_args(sandbox, argv)?,
        }),
    }
}

/// What a command nobody approved is kept from on macOS besides files and the network, which
/// bubblewrap does with its own `/dev` and pid namespace. Opening a serial port can reset the board
/// on it, so that is closed to reads too; USB programs that use no such port go through IOKit. A
/// system service does what it is asked with rights of its own (erase a disk, run a shortcut), so
/// only looking up a user, logging and notices stay.
const ALONE_DENIALS: &str = concat!(
    r##"(deny file-read* file-write* file-ioctl"##,
    r##" (regex #"^/dev/(cu|tty)\.") (regex #"^/dev/r?disk"))"##,
    // Whatever the script calls it, a project's own secrets.
    r##"(deny file-read-data file-write* (regex #"/\.env(\.[^/]*)?$"))"##,
    // A second name inside a folder it may write would open a file outside it.
    "(deny file-link)",
    "(deny iokit-open)",
    "(deny signal)(allow signal (target same-sandbox))",
    "(deny mach-lookup)(allow mach-lookup",
    " (global-name \"com.apple.system.opendirectoryd.libinfo\")",
    " (global-name \"com.apple.system.logger\")",
    " (global-name \"com.apple.system.notification_center\"))",
);

/// The directories the agent may write under.
fn written_roots(s: &AgentSandbox) -> impl Iterator<Item = &PathBuf> {
    (!s.readonly_project)
        .then_some(&s.project)
        .into_iter()
        .chain(&s.writable)
}

/// The sandbox-exec profile. Rules later in the profile win, so the broad
/// denials come first and the narrow allowances after them.
pub fn seatbelt_profile(s: &AgentSandbox) -> String {
    let mut p = String::from("(version 1)(allow default)");

    if !s.open_filesystem {
        p.push_str("(deny file-write*)");
        let subpaths: Vec<String> = written_roots(s)
            .map(|d| format!("(subpath {})", sbpl_string(d)))
            .collect();
        let files: Vec<String> = s
            .writable_files
            .iter()
            .flat_map(|f| {
                [
                    format!("(literal {})", sbpl_string(f)),
                    format!("(regex #\"^{}\\..*\")", regex_escape(f)),
                ]
            })
            .collect();
        // An allow with nothing named would allow everything.
        if !(subpaths.is_empty() && files.is_empty()) {
            p.push_str(&format!(
                "(allow file-write* {} {})",
                subpaths.join(" "),
                files.join(" ")
            ));
        }
    }

    if !s.readonly_files.is_empty() {
        p.push_str(&format!(
            "(deny file-write* {})",
            literals(&s.readonly_files)
        ));
    }
    for dir in &s.readonly_subpaths {
        p.push_str(&format!(
            "(deny file-write* (subpath {}))",
            sbpl_string(dir)
        ));
    }
    // Only the directory itself: renaming or removing it needs `file-write-unlink`
    // on its own path, while creating things inside it is judged by their paths.
    for dir in &s.pinned_dirs {
        p.push_str(&format!(
            "(deny file-write-unlink (literal {}))",
            sbpl_string(dir)
        ));
    }
    for r in &s.read_restrictions {
        p.push_str(&format!(
            "(deny file-read-data (subpath {}))",
            sbpl_string(&r.root)
        ));
        let allowed: Vec<String> = r
            .allow
            .iter()
            .map(|a| format!("(subpath {})", sbpl_string(a)))
            .chain(
                r.list_root
                    .then(|| format!("(literal {})", sbpl_string(&r.root))),
            )
            .collect();
        if !allowed.is_empty() {
            p.push_str(&format!("(allow file-read-data {})", allowed.join(" ")));
        }
    }
    // Every denial first, then every allowance: a later deny of an enclosing
    // directory would otherwise cancel an earlier allow for a file inside it.
    for hidden in &s.hidden_dirs {
        p.push_str(&format!(
            "(deny file-read-data (subpath {}))",
            sbpl_string(&hidden.dir)
        ));
    }
    for hidden in s.hidden_dirs.iter().filter(|h| !h.allow.is_empty()) {
        p.push_str(&format!(
            "(allow file-read-data {})",
            literals(&hidden.allow)
        ));
    }
    for program in &s.denied_programs {
        p.push_str(&format!(
            "(deny process-exec (literal {}))",
            sbpl_string(program)
        ));
    }
    for service in &s.denied_services {
        p.push_str(&format!(
            "(deny mach-lookup (global-name {}))",
            sbpl_string(Path::new(service))
        ));
    }
    if !s.masked_files.is_empty() {
        p.push_str(&format!(
            "(deny file-read* file-write* {})",
            literals(&s.masked_files)
        ));
    }
    if s.hide_other_processes {
        p.push_str("(deny process-info* (target others))");
    }
    if s.alone {
        p.push_str(ALONE_DENIALS);
    }
    match &s.network {
        Network::Full => {}
        // Every kind, unix sockets included: a socket on this machine (a container runtime, a key
        // agent, the name resolver) is a way out too.
        Network::Off => p.push_str("(deny network*)"),
        Network::Proxy {
            port,
            unix_sockets,
            loopback_ports,
            loopback_except,
            ..
        } => {
            let allowed_ports = std::iter::once(port).chain(loopback_ports);
            let mut allowed: Vec<String> = allowed_ports
                .map(|p| format!("(remote ip \"localhost:{p}\")"))
                .collect();
            if loopback_except.is_some() {
                allowed.push("(remote ip \"localhost:*\")".to_string());
            }
            allowed.extend(
                unix_sockets
                    .iter()
                    .map(|sock| format!("(literal {})", sbpl_string(sock))),
            );
            p.push_str(&format!(
                "(deny network-outbound)(allow network-outbound {})",
                allowed.join(" ")
            ));
            // The last matching rule wins, so these hold even though every loopback port is
            // allowed above. The proxy's own port is never denied.
            for closed in loopback_except.iter().flatten().filter(|c| *c != port) {
                p.push_str(&format!(
                    "(deny network-outbound (remote ip \"localhost:{closed}\"))"
                ));
            }
        }
    }
    // After the network rules, so nothing re-allows these: a connect to the host
    // control socket is denied even under an otherwise open network.
    if !s.denied_sockets.is_empty() {
        p.push_str(&format!(
            "(deny network-outbound {})",
            literals(&s.denied_sockets)
        ));
    }
    p
}

/// What a host that runs as root must not hand on. Bubblewrap leaves root its capabilities, and
/// with these a program inside could take the mounts that hide a directory away again, or read
/// round them. It gives none to an ordinary user, for whom this changes nothing.
const DROPPED_CAPABILITIES: &[&str] = &[
    "--cap-drop",
    "CAP_SYS_ADMIN",
    "--cap-drop",
    "CAP_SYS_PTRACE",
    "--cap-drop",
    "CAP_SYS_MODULE",
    "--cap-drop",
    "CAP_SYS_RAWIO",
    "--cap-drop",
    "CAP_SYS_CHROOT",
    "--cap-drop",
    "CAP_DAC_READ_SEARCH",
    "--cap-drop",
    "CAP_MKNOD",
];

/// The bubblewrap argv: read-only root, fresh `/dev` and `/proc` in a new pid
/// namespace (so other processes' environments are out of reach), writable
/// roots bound back in, hidden directories replaced by an empty tmpfs with only
/// the allowed files bound back.
pub fn bwrap_args(s: &AgentSandbox, argv: &[String]) -> Result<Vec<OsString>, Unsupported> {
    let relay = match &s.network {
        Network::Proxy { relay: None, .. } => {
            return Err(Unsupported(
                "a domain-allowlisted network needs a relay inside the bubblewrap sandbox, and \
                 none was given"
                    .into(),
            ));
        }
        Network::Proxy { loopback_ports, .. } if !loopback_ports.is_empty() => {
            return Err(Unsupported(
                "bubblewrap cannot open a port on the host's loopback to the sandbox".into(),
            ));
        }
        Network::Proxy {
            port,
            relay: Some(relay),
            ..
        } => Some((*port, relay)),
        _ => None,
    };
    // An open filesystem binds the real root writable and then the real /dev over
    // it (a plain bind drops device access); the rules below carve out what stays
    // protected. Otherwise the root is read-only with a minimal /dev.
    let base: &[&str] = if s.open_filesystem {
        &["--bind", "/", "/", "--dev-bind", "/dev", "/dev"]
    } else {
        &["--ro-bind", "/", "/", "--dev", "/dev"]
    };
    let mut args: Vec<OsString> = base
        .iter()
        .chain(&[
            "--proc",
            "/proc",
            "--unshare-pid",
            "--die-with-parent",
            "--new-session",
        ])
        .chain(DROPPED_CAPABILITIES)
        .map(OsString::from)
        .collect();
    for dir in &s.private_tmp {
        args.extend(["--tmpfs".into(), dir.into()]);
    }
    for r in &s.read_restrictions {
        args.extend(["--tmpfs".into(), (&r.root).into()]);
        for path in &r.allow {
            args.extend(["--ro-bind".into(), path.into(), path.into()]);
        }
    }
    for dir in written_roots(s) {
        args.extend(["--bind".into(), dir.into(), dir.into()]);
    }
    // After the writable roots (a later bind would shadow a pin inside one) and
    // before the read-only binds and hidden directories (a pin bound later would
    // shadow them). With a read-only root, only a pin inside a writable root can
    // be renamed at all, and binding any other one writable would open it.
    let mut pins: Vec<&PathBuf> = s
        .pinned_dirs
        .iter()
        .filter(|d| d.is_dir())
        .filter(|d| s.open_filesystem || written_roots(s).any(|w| d.starts_with(w)))
        .collect();
    pins.sort_by_key(|d| d.components().count());
    for dir in pins {
        args.extend(["--bind".into(), dir.into(), dir.into()]);
    }
    for path in s.readonly_files.iter().chain(&s.readonly_subpaths) {
        args.extend(["--ro-bind".into(), path.into(), path.into()]);
    }
    if s.network == Network::Off || relay.is_some() {
        args.push("--unshare-net".into());
    }
    // Outermost first: a later mount shadows an earlier one, so an inner hidden
    // directory has to be mounted after the one that contains it.
    let mut hidden: Vec<&HiddenDir> = s.hidden_dirs.iter().collect();
    hidden.sort_by_key(|h| h.dir.components().count());
    for hidden in hidden {
        // Private, like the real directory: programs inside check that before trusting it.
        args.extend([
            "--perms".into(),
            "0700".into(),
            "--tmpfs".into(),
            (&hidden.dir).into(),
        ]);
        for file in &hidden.allow {
            // A socket needs a writable bind to connect; a file the agent reads (its
            // hook settings, its command policy) must not be one it can rewrite.
            let bind = if file.is_file() {
                "--ro-bind"
            } else {
                "--bind"
            };
            args.extend([bind.into(), file.into(), file.into()]);
        }
    }
    for file in &s.masked_files {
        args.extend(["--ro-bind".into(), "/dev/null".into(), file.into()]);
    }
    // A write to the emptied folder would seem to work and be gone at the end.
    if s.alone {
        for r in &s.read_restrictions {
            args.extend(["--remount-ro".into(), (&r.root).into()]);
        }
    }
    args.extend(["--chdir".into(), (&s.project).into(), "--".into()]);
    if let Some((port, relay)) = relay {
        args.extend([
            relay.program.clone().into_os_string(),
            "host".into(),
            "sandbox-init".into(),
            "--port".into(),
            port.to_string().into(),
            "--unix".into(),
            relay.unix_socket.clone().into_os_string(),
            "--".into(),
        ]);
    }
    args.extend(argv.iter().map(OsString::from));
    Ok(args)
}

/// The sandbox program on this host, probed once per process: a present binary
/// is not enough (user namespaces may be off), so it is run on a trivial command.
pub fn backend() -> Option<&'static Backend> {
    static FOUND: OnceLock<Option<Backend>> = OnceLock::new();
    FOUND.get_or_init(probe).as_ref()
}

fn probe() -> Option<Backend> {
    if cfg!(target_os = "macos") {
        let program = PathBuf::from(SANDBOX_EXEC_PATH);
        let ok = run(
            &program,
            &["-p", "(version 1)(allow default)", "/usr/bin/true"],
        );
        return ok.then_some(Backend::SandboxExec(program));
    }
    let program = trusted_program("bwrap")?;
    let ok = run(
        &program,
        &[
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--unshare-pid",
            "true",
        ],
    );
    ok.then_some(Backend::Bwrap(program))
}

/// Where a program HQ runs outside every sandbox is looked for first. They are
/// normally owned by root, so an agent running as the user cannot put a copy there.
const SYSTEM_BIN_DIRS: &[&str] = &["/usr/bin", "/bin", "/usr/local/bin"];

/// The program `name` from a place no agent can write: the first of the system
/// directories, then of `PATH`, where the file and every directory above it are
/// owned by root and writable by no one else. Failing that, the first `name` on
/// `PATH`, with a warning, since a sandboxed agent running as the user could have
/// put it there. `None` when there is none at all.
///
/// A launch service's `PATH` often starts with `~/.local/bin`, which an agent under
/// the open profile can write; a `git` or `bwrap` planted there would run with the
/// host's reach, outside the sandbox, every time the host called it.
pub fn trusted_program(name: &str) -> Option<PathBuf> {
    let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(found) = trusted_in(
        name,
        SYSTEM_BIN_DIRS
            .iter()
            .map(PathBuf::from)
            .chain(path_dirs.iter().cloned()),
    ) {
        return Some(found);
    }
    let found = path_dirs
        .iter()
        .map(|d| d.join(name))
        .find(|p| p.is_file())?;
    if first_time_seen(&found) {
        eprintln!(
            "hq: using {} from PATH; it is not in a directory only root can write, so a sandboxed agent may be able to replace it",
            found.display()
        );
    }
    Some(found)
}

/// `name` from the first of `dirs` where only root can write it, or `None` when every copy there
/// is one the user could change.
pub fn root_owned_program(name: &str, dirs: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    trusted_in(name, dirs)
}

/// True the first time this process sees `path`. The host asks for `gh` and `git` on every call, and
/// a Homebrew `gh` printed the same warning 1,000 times into the desktop's host log.
fn first_time_seen(path: &Path) -> bool {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> =
        std::sync::OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    seen.lock().is_ok_and(|mut s| s.insert(path.to_path_buf()))
}

/// The first `dirs/<name>` that is a root-owned file in root-owned directories.
fn trusted_in(name: &str, dirs: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    dirs.filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find_map(|p| root_owned(&p))
}

/// The real path of `path` when it, and every directory above it, is owned by root
/// and not writable by group or others.
#[cfg(unix)]
fn root_owned(path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    const SHARED_WRITE: u32 = 0o022;
    let real = path.canonicalize().ok()?;
    let safe =
        |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.uid() == 0 && m.mode() & SHARED_WRITE == 0);
    (real.is_file() && real.ancestors().all(safe)).then_some(real)
}

#[cfg(not(unix))]
fn root_owned(_path: &Path) -> Option<PathBuf> {
    None
}

fn run(program: &Path, args: &[&str]) -> bool {
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Resolves paths to their real location (macOS matches on that), dropping any
/// that do not exist, sorted with parents before children and without repeats.
pub fn canonical(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = paths
        .into_iter()
        .filter_map(|p| p.canonicalize().ok())
        .collect();
    out.sort();
    out.dedup();
    out.sort_by_key(|p| p.components().count());
    out
}

fn literals(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| format!("(literal {})", sbpl_string(p)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn sbpl_string(path: &Path) -> String {
    let raw = path.to_string_lossy();
    format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `path` as the body of a Seatbelt regex literal.
fn regex_escape(path: &Path) -> String {
    let mut out = String::new();
    for c in path.to_string_lossy().chars() {
        if "\\.^$|?*+()[]{}\"#".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests;
