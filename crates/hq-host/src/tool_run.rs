//! `host.tool_run`: run one self-made tool inside a sandbox, on this computer.
//!
//! HQ asks for it only for a tool the owner approved by reading its code on a card; what the owner
//! approved is a digest (`hq_core::tool_bundle::digest`) over the interpreter, the entry file and
//! every file. This is the host's half, and it trusts nothing it is sent:
//!
//! * it recomputes the digest from the files in the request and refuses a mismatch, and it keeps
//!   its own read-only copy under a folder named by the digest, which it checks again before every
//!   run, so what runs is what was approved even if a file changed in between;
//! * the program is `[interpreter, entry]` built here from an allowlist, never a command line
//!   someone sent;
//! * the sandbox is built here from nothing but the grants in the request, each checked against
//!   the folders no tool may touch. It is not the coding-agent policy (`sandbox::confine`), which
//!   opens an egress listener, makes caches and an agent's own state writable and records trust for
//!   a project: a tool gets no network, a private scratch folder, and the folders the owner named;
//! * it fails closed: no sandbox program on this computer means nothing runs, never an unsandboxed
//!   run.
//!
//! The environment is empty but for a short list (no tokens, no HQ variables), the folder is the
//! tool's own scratch, the run has a time limit that kills its whole process group, and its output
//! is capped and scrubbed of secrets (`exec::supervise`). Memory and CPU are bounded by the time
//! limit only.

use crate::exec::{FIXED_ENV, Report, find_program, search_path, supervise};
use crate::sandbox::{
    DENIED_PROGRAMS, DENIED_SERVICES, HQ_HOME_DIR, PRIVATE_TMP_ROOTS, SECRET_HOME_DIRS,
    SECRET_HOME_FILES, home, outer_restrictions,
};
use crate::worktree::WorktreeError;
use hq_core::tool_bundle::{self, MAX_INPUT_BYTES, SourceFile};
use hq_sandbox::{AgentSandbox, Backend, Network, ReadRestriction, backend, canonical, wrap};
use serde::Deserialize;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const DEFAULT_TIMEOUT_SECS: u64 = 30;
const MAX_TIMEOUT_SECS: u64 = 120;
/// Folders a tool may be given to read or write, at most.
const MAX_GRANTS: usize = 6;
/// A tool's scratch folder may hold this much before it refuses to run (and says how to clear it).
const MAX_SCRATCH_BYTES: u64 = 50 * 1024 * 1024;
/// Where tools installed under HOME keep their interpreters, readable so `python3` or `node`
/// from a version manager starts. Read-only: a tool never writes there.
const INTERPRETER_HOME_DIRS: &[&str] = &[
    ".pyenv",
    ".nvm",
    ".bun",
    ".volta",
    ".asdf",
    ".deno",
    ".local/bin",
    ".local/lib",
];
/// Top-level folders no grant names: the system, and scratch roots every shell already has.
const SYSTEM_TOP_FOLDERS: &[&str] = &[
    "etc",
    "usr",
    "bin",
    "sbin",
    "lib",
    "lib32",
    "lib64",
    "boot",
    "dev",
    "proc",
    "sys",
    "var",
    "run",
    "tmp",
    "System",
    "Library",
    "Applications",
    "Volumes",
    "private",
    "cores",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    pub name: String,
    pub digest: String,
    pub interpreter: String,
    pub entry: String,
    pub files: Vec<SourceFile>,
    /// Given to the tool on stdin.
    #[serde(default)]
    pub input: String,
    /// Folders on this computer the tool may read.
    #[serde(default)]
    pub read: Vec<String>,
    /// Folders on this computer the tool may write.
    #[serde(default)]
    pub write: Vec<String>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

fn refuse<T>(why: impl Into<String>) -> Result<T, WorktreeError> {
    Err(WorktreeError::Refused(why.into()))
}

fn io_err(what: &str, e: std::io::Error) -> WorktreeError {
    WorktreeError::Step("tool_io", format!("{what}: {e}"))
}

/// The canonical form of a folder a tool may be given, or why it may not have it. `tools_root`
/// is where tools are kept, which no grant reaches.
pub(crate) fn grantable(path: &str, home: &Path, tools_root: &Path) -> Result<PathBuf, String> {
    let given = Path::new(path);
    if path.contains('\0') || !given.is_absolute() {
        return Err(format!(
            "{path:?} is not a full folder path on this computer, such as /Users/alice/Downloads"
        ));
    }
    let folder = given
        .canonicalize()
        .map_err(|_| format!("{path} is not a folder that exists on this computer"))?;
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    if folder == Path::new("/") || home.starts_with(&folder) {
        return Err(format!(
            "{} holds the whole home folder or more. Name a project or downloads folder inside it",
            folder.display()
        ));
    }
    if let Ok(top) = folder.strip_prefix("/")
        && let Some(first) = top.components().next()
        && SYSTEM_TOP_FOLDERS
            .iter()
            .any(|s| std::ffi::OsStr::new(s) == first.as_os_str())
        && !folder.starts_with(&home)
    {
        return Err(format!(
            "{} is a system folder. Name a folder of yours",
            folder.display()
        ));
    }
    if let Ok(inside) = folder.strip_prefix(&home) {
        let first = inside
            .components()
            .next()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .unwrap_or_default();
        // Every dot folder under home (settings, logins, the HQ folder, the caches of other
        // programs) and the system's own Library: a tool is never given one.
        if first.starts_with('.') || first == "Library" {
            return Err(format!(
                "{} is a settings or login folder. Name a folder of yours such as Documents or Downloads",
                folder.display()
            ));
        }
        for secret in SECRET_HOME_DIRS.iter().chain(&[HQ_HOME_DIR]) {
            if folder.starts_with(home.join(secret)) {
                return Err(format!("{} holds logins", folder.display()));
            }
        }
        for file in SECRET_HOME_FILES {
            if home.join(file).starts_with(&folder) {
                return Err(format!("{} holds logins", folder.display()));
            }
        }
    }
    let tools_root = tools_root
        .canonicalize()
        .unwrap_or_else(|_| tools_root.to_path_buf());
    if folder.starts_with(&tools_root) || tools_root.starts_with(&folder) {
        return Err("tools may not be given the folder tools are kept in".into());
    }
    Ok(folder)
}

/// A file the digest named, written read-only.
fn write_file(dir: &Path, f: &SourceFile) -> Result<(), WorktreeError> {
    let path = dir.join(&f.name);
    std::fs::write(&path, f.content.as_bytes()).map_err(|e| io_err("writing the tool", e))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444))
        .map_err(|e| io_err("locking the tool", e))
}

/// Whether the copy in `dir` holds exactly these files and nothing else.
fn copy_matches(dir: &Path, files: &[SourceFile]) -> bool {
    let Ok(read) = std::fs::read_dir(dir) else {
        return false;
    };
    if read.count() != files.len() {
        return false;
    }
    files
        .iter()
        .all(|f| std::fs::read_to_string(dir.join(&f.name)).is_ok_and(|c| c == f.content))
}

/// This host's read-only copy of the tool, in a folder named by the digest. Made once, checked
/// every run; a copy that no longer matches is refused, not repaired, because something changed it.
fn bundle_dir(tool_dir: &Path, p: &Params) -> Result<PathBuf, WorktreeError> {
    let dir = tool_dir.join(&p.digest);
    let lock = || {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555))
            .map_err(|e| io_err("locking the tool folder", e))
    };
    if dir.exists() {
        if copy_matches(&dir, &p.files) {
            lock()?;
            return Ok(dir);
        }
        return refuse(
            "the stored copy of this tool no longer matches what was approved, so it was not run. Ask HQ to show the tool on a card again",
        );
    }
    let tmp = tool_dir.join(format!(".unpack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| io_err("making the tool folder", e))?;
    for f in &p.files {
        write_file(&tmp, f)?;
    }
    // Moved first and locked after: macOS does not move a folder its owner cannot write.
    std::fs::rename(&tmp, &dir).map_err(|e| io_err("placing the tool", e))?;
    lock()?;
    // An older approved version of this tool is not kept.
    if let Ok(read) = std::fs::read_dir(tool_dir) {
        for entry in read.flatten() {
            let path = entry.path();
            let keep = path == dir || path.file_name().is_some_and(|n| n == "scratch");
            if !keep && path.is_dir() {
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
    Ok(dir)
}

fn dir_bytes(dir: &Path) -> u64 {
    let Ok(read) = std::fs::read_dir(dir) else {
        return 0;
    };
    read.flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// What a run may touch, as resolved paths.
pub(crate) struct Layout {
    pub home: PathBuf,
    pub bundle: PathBuf,
    pub scratch: PathBuf,
    /// The interpreter, resolved to its real file.
    pub interpreter: PathBuf,
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
}

/// The sandbox a tool runs in. Pure, so it is tested without a sandbox program.
///
/// Writes: its scratch folder and the folders it was given. Reads under home: its own copy, its
/// scratch, the interpreter's own install and the folders it was given; everything else there
/// (logins, `~/.hq`, other programs' data) is unreadable. No network at all, no other processes
/// visible, and on macOS the ways out of Seatbelt are closed.
pub(crate) fn policy(l: &Layout, bwrap: bool) -> AgentSandbox {
    let macos = cfg!(target_os = "macos");
    let mut allow: Vec<PathBuf> = vec![l.bundle.clone(), l.scratch.clone()];
    allow.extend(
        INTERPRETER_HOME_DIRS
            .iter()
            .map(|d| l.home.join(d))
            .filter(|d| d.exists()),
    );
    if l.interpreter.starts_with(&l.home) {
        allow.extend(l.interpreter.parent().map(Path::to_path_buf));
        allow.extend(
            l.interpreter
                .parent()
                .and_then(Path::parent)
                .map(Path::to_path_buf),
        );
    }
    allow.extend(l.read.iter().cloned());
    allow.extend(l.write.iter().cloned());
    let allow = canonical(allow);
    let private_tmp = if bwrap {
        canonical(PRIVATE_TMP_ROOTS.iter().map(PathBuf::from))
    } else {
        Vec::new()
    };
    AgentSandbox {
        project: l.scratch.clone(),
        open_filesystem: false,
        readonly_project: false,
        alone: false,
        writable: l.write.clone(),
        writable_files: Vec::new(),
        readonly_files: Vec::new(),
        readonly_subpaths: vec![l.bundle.clone()],
        pinned_dirs: Vec::new(),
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
        masked_files: Vec::new(),
        hidden_dirs: Vec::new(),
        private_tmp,
        read_restrictions: outer_restrictions(&allow)
            .into_iter()
            .chain([ReadRestriction {
                root: l.home.clone(),
                allow,
                list_root: false,
            }])
            .collect(),
        hide_other_processes: true,
        denied_sockets: Vec::new(),
        network: Network::Off,
    }
}

/// The interpreter's own flags: no user site, no bytecode written next to the read-only copy.
fn interpreter_args(interpreter: &str, entry: &Path) -> Vec<String> {
    let entry = entry.display().to_string();
    match interpreter {
        "python3" => vec!["-I".into(), "-B".into(), entry],
        "bun" => vec!["run".into(), entry],
        _ => vec![entry],
    }
}

/// Runs the tool. `tools_root` is the folder this host keeps tools in.
pub fn run(tools_root: &Path, p: &Params) -> Result<Report, WorktreeError> {
    if !tool_bundle::valid_name(&p.name) {
        return refuse("that is not a tool name");
    }
    if let Err(why) = tool_bundle::check(&p.interpreter, &p.entry, &p.files) {
        return refuse(why);
    }
    if tool_bundle::digest(&p.interpreter, &p.entry, &p.files) != p.digest
        || !tool_bundle::is_digest(&p.digest)
    {
        return refuse(
            "the code HQ sent is not the code the owner approved, so nothing ran. Ask HQ to show the tool on a card again",
        );
    }
    if p.input.len() > MAX_INPUT_BYTES {
        return refuse(format!(
            "the input is over {MAX_INPUT_BYTES} bytes. Save the data as a file in a folder the tool may read and pass its path"
        ));
    }
    if p.read.len() + p.write.len() > MAX_GRANTS {
        return refuse(format!("a tool is given at most {MAX_GRANTS} folders"));
    }
    let home = home().ok_or_else(|| WorktreeError::Refused("HOME is not set".into()))?;
    let (mut read, mut write) = (Vec::new(), Vec::new());
    for (list, out) in [(&p.read, &mut read), (&p.write, &mut write)] {
        for folder in list {
            out.push(grantable(folder, &home, tools_root).map_err(WorktreeError::Refused)?);
        }
    }
    let Some(backend) = backend() else {
        return Err(WorktreeError::Step(
            "no_sandbox",
            "this computer has no sandbox program (sandbox-exec or bubblewrap), so a tool is not run here. Nothing ran".into(),
        ));
    };
    std::fs::create_dir_all(tools_root.join(&p.name))
        .map_err(|e| io_err("making the folder", e))?;
    let tool_dir = tools_root
        .join(&p.name)
        .canonicalize()
        .map_err(|e| io_err("resolving the folder", e))?;
    std::fs::set_permissions(&tool_dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| io_err("locking the folder", e))?;
    let bundle = bundle_dir(&tool_dir, p)?;
    let scratch = tool_dir.join("scratch");
    std::fs::create_dir_all(scratch.join("tmp"))
        .map_err(|e| io_err("making the scratch folder", e))?;
    if dir_bytes(&scratch) > MAX_SCRATCH_BYTES {
        return refuse(
            "this tool's scratch folder is over 50 MB. Ask HQ to clear its scratch folder, then run it again",
        );
    }
    let path = search_path();
    let program = find_program(&p.interpreter, &path, &scratch)?;
    let interpreter = program.canonicalize().unwrap_or_else(|_| program.clone());
    let layout = Layout {
        home: home.canonicalize().unwrap_or(home),
        bundle: bundle.clone(),
        scratch: scratch.clone(),
        interpreter,
        read,
        write,
    };
    let bwrap = matches!(backend, Backend::Bwrap(_));
    let sandbox = policy(&layout, bwrap);
    let mut argv = vec![program.display().to_string()];
    argv.extend(interpreter_args(&p.interpreter, &bundle.join(&p.entry)));
    let wrapped = wrap(backend, &sandbox, &argv).map_err(|e| {
        WorktreeError::Refused(format!(
            "this computer's sandbox cannot enforce the tool's limits: {e}"
        ))
    })?;
    let mut cmd = Command::new(&wrapped.program);
    cmd.args(&wrapped.args)
        .current_dir(&scratch)
        .env_clear()
        .env("PATH", &path)
        .env("HOME", &scratch)
        .env("TMPDIR", scratch.join("tmp"))
        .env("LANG", "C.UTF-8");
    for (k, v) in FIXED_ENV {
        cmd.env(k, v);
    }
    let limit = Duration::from_secs(
        p.timeout_secs
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .clamp(1, MAX_TIMEOUT_SECS),
    );
    supervise(cmd, Some(p.input.clone().into_bytes()), limit, &program)
}

/// Empties a tool's scratch folder, for the owner's "clear it" after a refusal.
pub fn clear_scratch(tools_root: &Path, name: &str) -> Result<(), WorktreeError> {
    if !tool_bundle::valid_name(name) {
        return refuse("that is not a tool name");
    }
    let scratch = tools_root.join(name).join("scratch");
    if scratch.is_dir() {
        std::fs::remove_dir_all(&scratch).map_err(|e| io_err("clearing the scratch folder", e))?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClearParams {
    name: String,
}

/// The two RPCs, `host.tool_run` and `host.tool_clear`, for the server: a lockdown stops them like
/// every other way of starting something, and the tools folder comes from the host directory.
pub(crate) fn call(
    host: &crate::host::Host,
    method: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value, (&'static str, String)> {
    let bad = |e: serde_json::Error| ("invalid_params", e.to_string());
    let failed = |e: WorktreeError| (e.code(), e.message().to_string());
    if let Some(lock) = host.lockdown_status() {
        return Err((
            "locked_down",
            format!(
                "this host is locked down ({}); nothing runs until it is unlocked there",
                lock.reason
            ),
        ));
    }
    let root = host.tools_root().ok_or((
        "host_not_ready",
        "this host has no directory to keep tools in yet".to_string(),
    ))?;
    if method == "host.tool_clear" {
        let p: ClearParams = serde_json::from_value(params.clone()).map_err(bad)?;
        clear_scratch(&root, &p.name).map_err(failed)?;
        return Ok(serde_json::json!({}));
    }
    let p: Params = serde_json::from_value(params.clone()).map_err(bad)?;
    let report = run(&root, &p).map_err(failed)?;
    serde_json::to_value(report).map_err(bad)
}

#[cfg(test)]
mod tests;
