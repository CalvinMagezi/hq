//! Running one command the owner approved, on this computer, with its own logins.
//!
//! The owner's chat asks (`host_run` in `hq-tools`) and the owner approves the exact command, folder
//! and computer on a card. This is the host's half: it runs `argv` directly (no shell unless the
//! argv names one), in `cwd`, with a short environment of its own and no sandbox, so `gh`, `git` and
//! the like find the owner's real logins. It bounds what it can: a time limit that kills the whole
//! process group, a cap on the output it keeps, and secrets the output carries are replaced before
//! it leaves this computer. Only the operator token reaches it (a pane's token may only report).
//!
//! A command nobody approved (a look, or work in one of the owner's work folders) runs behind a
//! wall instead ([`Wall`]), since it can run code an agent left in that folder.

use crate::sandbox::HqPaths;
use crate::worktree::WorktreeError;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Words in one command.
pub const MAX_ARGS: usize = 64;
/// Bytes in one word.
pub const MAX_ARG_BYTES: usize = 4096;
/// Output kept per stream.
const MAX_OUTPUT_BYTES: usize = 64 * 1024;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_TIMEOUT: Duration = Duration::from_secs(600);
/// How long to wait for the output after the command ended or was killed, in case something it
/// started still holds the pipe.
const DRAIN_WAIT: Duration = Duration::from_secs(2);
/// Directories searched after the host's own PATH. A service manager often starts the host with a
/// PATH that lacks the folder a package manager installed `gh` into.
const EXTRA_BIN_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/opt/homebrew/sbin",
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
];
/// Variables the command inherits from the host. Nothing else does: the host's own environment
/// can hold tokens of its own.
const PASS_ENV: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "TZ",
    "SHELL",
    "SSH_AUTH_SOCK",
];
/// Set for every command so nothing waits for a person at a terminal that is not there.
pub(crate) const FIXED_ENV: &[(&str, &str)] = &[
    ("TERM", "dumb"),
    ("NO_COLOR", "1"),
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_PAGER", "cat"),
    ("GIT_PAGER", "cat"),
    ("PAGER", "cat"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_EDITOR", "true"),
];

pub struct Request<'a> {
    pub argv: &'a [String],
    pub cwd: &'a str,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The program that ran, as found on this computer.
    pub program: String,
    /// `None` when a signal ended it.
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    /// Some output was dropped for size.
    pub truncated: bool,
    pub duration_ms: u64,
}

fn refuse<T>(why: impl Into<String>) -> Result<T, WorktreeError> {
    Err(WorktreeError::Refused(why.into()))
}

/// The directories to look for a program in, and to give the command as its PATH.
pub(crate) fn search_path() -> OsString {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    std::env::join_paths(with_extras(dirs, home.as_deref())).unwrap_or_default()
}

/// `dirs` and then the folders a service manager's PATH often lacks: the system ones first, so a
/// program of the owner's own never shadows `git` or `gh`, then the owner's own bin folders.
fn with_extras(mut dirs: Vec<PathBuf>, home: Option<&Path>) -> Vec<PathBuf> {
    let homes = home
        .filter(|h| h.is_absolute())
        .into_iter()
        .flat_map(hq_core::machine::home_bin_dirs);
    for extra in EXTRA_BIN_DIRS.iter().map(PathBuf::from).chain(homes) {
        if !dirs.contains(&extra) {
            dirs.push(extra);
        }
    }
    dirs
}

pub(crate) fn find_program(
    name: &str,
    path: &OsString,
    cwd: &Path,
) -> Result<PathBuf, WorktreeError> {
    if name.contains('/') {
        if !Path::new(name).is_absolute() {
            return refuse(
                "name the program on its own (gh) or by its full path (/usr/bin/gh), not by a relative path",
            );
        }
        return which::which_in(name, Some(path), cwd)
            .or_else(|_| refuse(format!("{name} is not a program this computer can run")));
    }
    // A program HQ itself relies on comes from where only root can write, when there
    // is such a copy: the folders before it on the path may be ones an agent can write to.
    if crate::guarded_files::HQ_RUNS.contains(&name)
        && let Some(found) = hq_sandbox::root_owned_program(name, std::env::split_paths(path))
    {
        return Ok(found);
    }
    which::which_in(name, Some(path), cwd).map_err(|_| {
        WorktreeError::Step(
            "program_missing",
            format!("{name} is not installed on this computer, or not on its PATH"),
        )
    })
}

fn check(req: &Request) -> Result<(), WorktreeError> {
    if req.argv.is_empty() || req.argv.len() > MAX_ARGS {
        return refuse(format!("a command is between 1 and {MAX_ARGS} words"));
    }
    if req.argv[0].is_empty() {
        return refuse("the first word is the program to run");
    }
    if req
        .argv
        .iter()
        .any(|a| a.len() > MAX_ARG_BYTES || a.contains('\0'))
    {
        return refuse(format!(
            "a word of the command is longer than {MAX_ARG_BYTES} bytes or has a NUL in it"
        ));
    }
    if req
        .argv
        .iter()
        .any(|a| hq_core::redact::looks_like_credential(a))
    {
        return refuse(
            "a word of the command looks like a password or token. Do not put secrets on a command line: this computer's own logins are used",
        );
    }
    if req.cwd.contains('\0') || !Path::new(req.cwd).is_absolute() {
        return refuse("the folder is a full path on this computer, such as /Users/you/project");
    }
    if !Path::new(req.cwd).is_dir() {
        return Err(WorktreeError::Step(
            "cwd_missing",
            format!("{} is not a folder on this computer", req.cwd),
        ));
    }
    Ok(())
}

fn timeout_of(req: &Request) -> Duration {
    req.timeout_secs
        .map(Duration::from_secs)
        .map(|d| d.clamp(Duration::from_secs(1), MAX_TIMEOUT))
        .unwrap_or(DEFAULT_TIMEOUT)
}

/// Keeps the first [`MAX_OUTPUT_BYTES`] of a stream and counts the rest.
fn drain(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<(Vec<u8>, bool)> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut kept, mut dropped) = (Vec::new(), false);
        let mut buf = [0u8; 8192];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = MAX_OUTPUT_BYTES.saturating_sub(kept.len());
                    kept.extend_from_slice(&buf[..n.min(room)]);
                    dropped |= n > room;
                }
            }
        }
        let _ = tx.send((kept, dropped));
    });
    rx
}

fn text_of(rx: &mpsc::Receiver<(Vec<u8>, bool)>, redact: bool) -> (String, bool) {
    match rx.recv_timeout(DRAIN_WAIT) {
        Ok((bytes, dropped)) => {
            let text = String::from_utf8_lossy(&bytes);
            let text = if redact {
                crate::secrets::redact_output(&text)
            } else {
                text.into_owned()
            };
            (text, dropped)
        }
        Err(_) => (String::new(), true),
    }
}

fn kill_group(pid: u32) {
    use nix::sys::signal::{Signal, killpg};
    use nix::unistd::Pid;
    if let Ok(pid) = i32::try_from(pid) {
        let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
    }
}

/// Which wall a command runs behind. HQ asks for one when nobody approved the command itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Wall {
    /// HQ and the owner's logins are out of reach: a look, a build, a test, local git.
    Closed,
    /// Only HQ is out of reach: a command that is no use without a login (`gh`, `git fetch`).
    Logins,
    /// It can only look: no writes, no network, no login, nothing of HQ's. For a command nobody
    /// knows and nobody approved, so where the wall cannot be made it does not run at all.
    Sealed,
    /// Sealed, but for the folder it runs in: it may change there what a restore point brings back,
    /// and nothing else (`sandbox::Opening`). HQ takes that point first. Not run where any of that
    /// cannot be told.
    Project,
}

impl Wall {
    /// Whether nobody knows the command, so it never runs without this wall.
    fn alone(self) -> bool {
        matches!(self, Self::Sealed | Self::Project)
    }
}

/// What a walled command is kept away from on this machine.
pub struct Walled<'a> {
    pub wall: Wall,
    pub run_dir: &'a Path,
    pub hq: &'a HqPaths,
}

/// Runs the command and waits for it, up to its time limit.
pub fn run(req: &Request) -> Result<Report, WorktreeError> {
    run_in(req, None, &search_path(), true, None)
}

/// Like [`run`], behind the wall an agent under the open profile has.
pub fn run_walled(req: &Request, walled: &Walled) -> Result<Report, WorktreeError> {
    run_in(req, None, &search_path(), true, Some(walled))
}

/// The arguments git takes before its subcommand so a command that keeps the owner's logins runs
/// no hook and no monitor the repository names, or why it is not run at all.
fn git_with_logins(cwd: &Path) -> Result<&'static [&'static str], WorktreeError> {
    match crate::host_git::login_risks(cwd) {
        Some(keys) if keys.is_empty() => Ok(crate::host_git::LOGIN_PINS),
        Some(keys) => refuse(format!(
            "the repository's own configuration sets {}, which could run a program or send your login elsewhere, so this is not run without your approval. Ask the owner on a card (for example `sh -c` with the same command), or remove the setting",
            keys.join(", ")
        )),
        None => refuse(
            "git could not read the repository's own configuration, so this is not run without your approval",
        ),
    }
}

/// `program` and its arguments, behind `walled`.
fn behind(
    walled: &Walled,
    program: &Path,
    args: &[String],
    cwd: &Path,
    scratch: &Path,
    opening: Option<&crate::sandbox::Opening>,
) -> Result<Option<hq_sandbox::Wrapped>, WorktreeError> {
    if walled.wall.alone() {
        let argv: Vec<String> = std::iter::once(program.display().to_string())
            .chain(args.iter().cloned())
            .collect();
        return crate::sandbox::seal_command(
            walled.run_dir,
            walled.hq,
            cwd,
            scratch,
            opening,
            &argv,
        )
        .map(Some)
        .map_err(|e| WorktreeError::Step("seal_failed", e.to_string()));
    }
    let git = program.file_name().is_some_and(|n| n == "git");
    let mut argv = vec![program.display().to_string()];
    if git && walled.wall == Wall::Logins {
        argv.extend(git_with_logins(cwd)?.iter().map(|a| a.to_string()));
    }
    argv.extend(args.iter().cloned());
    // A signed commit needs the owner's key; the owner's own setting says whether it is signed.
    let hide = walled.wall == Wall::Closed && !(git && crate::host_git::owner_signs());
    crate::sandbox::make_protected(walled.hq, cwd);
    crate::sandbox::wall_command(walled.run_dir, walled.hq, cwd, hide, &argv)
        .map_err(|e| WorktreeError::Step("wall_failed", e.to_string()))
}

/// Like [`run`], with the program looked up in `path` instead of the host's usual search path (the
/// phone module looks in the Android SDK's folders too). Same limits, same environment, same scrubbing.
pub(crate) fn run_on_path(req: &Request, path: &OsString) -> Result<Report, WorktreeError> {
    run_in(req, None, path, true, None)
}

/// Like [`run`], but the output is returned as the command printed it, not scrubbed of secrets.
/// Only for the host's own reads of a value it must hand on (the keychain lookup), whose output
/// never reaches an RPC reply or a pane.
pub(crate) fn run_unredacted(req: &Request, path: &OsString) -> Result<Report, WorktreeError> {
    run_in(req, None, path, false, None)
}

/// Like [`run`], with `input` fed to the command's stdin (never its argv) and the programs looked
/// up in `path`. The input buffer is wiped on every path: when a check refuses the command, when
/// it cannot start, and once the command has read it or closed its stdin.
pub(crate) fn run_with_input(
    req: &Request,
    input: Zeroizing<Vec<u8>>,
    path: &OsString,
) -> Result<Report, WorktreeError> {
    run_in(req, Some(input), path, true, None)
}

fn run_in(
    req: &Request,
    mut input: Option<Zeroizing<Vec<u8>>>,
    path: &OsString,
    redact: bool,
    walled: Option<&Walled>,
) -> Result<Report, WorktreeError> {
    check(req)?;
    let cwd = Path::new(req.cwd);
    let program = find_program(&req.argv[0], path, cwd)?;
    // The one place a sealed command may write, gone when it ends.
    let sealed = walled.is_some_and(|w| w.wall.alone());
    let scratch = sealed
        .then(|| tempfile::Builder::new().prefix("hq-sealed-").tempdir())
        .transpose()
        .map_err(|e| WorktreeError::Step("seal_failed", format!("no temporary folder: {e}")))?;
    let scratch = scratch.as_ref().map_or(Path::new("/tmp"), |d| d.path());
    let project = walled
        .filter(|w| w.wall == Wall::Project)
        .map(|_| crate::planted::before(cwd))
        .transpose()
        .map_err(|why| WorktreeError::Step("project_unsafe", why))?;
    let (opening, before) = project.unzip();
    let wrapped = match walled {
        Some(walled) => behind(
            walled,
            &program,
            &req.argv[1..],
            cwd,
            scratch,
            opening.as_ref(),
        )?,
        None => None,
    };
    let mut cmd = match &wrapped {
        Some(w) => {
            let mut cmd = Command::new(&w.program);
            cmd.args(&w.args);
            cmd
        }
        None => {
            let mut cmd = Command::new(&program);
            cmd.args(&req.argv[1..]);
            cmd
        }
    };
    cmd.current_dir(cwd).env_clear().env("PATH", path);
    for key in PASS_ENV {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    for (k, v) in FIXED_ENV {
        cmd.env(k, v);
    }
    if sealed {
        cmd.env_remove("SSH_AUTH_SOCK").env(
            "TMPDIR",
            if cfg!(target_os = "macos") {
                scratch
            } else {
                Path::new("/tmp")
            },
        );
    }
    // So a program it leaves running can be found and stopped (`ops`).
    cmd.env(crate::ops::STARTED_BY_ENV, "chat");
    // From here `supervise` owns the bytes and wipes them; before this, `input` wipes on drop.
    let input = input.as_mut().map(|z| std::mem::take(&mut **z));
    let ran = supervise_with(cmd, input, timeout_of(req), &program, redact);
    // However it ended, and before HQ takes the second picture.
    let notes = before.map_or_else(Vec::new, |before| before.set_aside_new());
    ran.map(|mut report| {
        for note in notes {
            if !report.stderr.is_empty() && !report.stderr.ends_with('\n') {
                report.stderr.push('\n');
            }
            report.stderr.push_str(&note);
        }
        report
    })
}

/// Starts a command whose program, arguments, folder and environment are already set, feeds it
/// `input` on stdin (nothing when `None`), and waits for it up to `limit`. Its own process group,
/// so the limit ends everything it started; output capped and scrubbed of secrets. Shared with the
/// sandboxed run of a self-made tool (`tool_run`).
pub(crate) fn supervise(
    cmd: Command,
    input: Option<Vec<u8>>,
    limit: Duration,
    program: &Path,
) -> Result<Report, WorktreeError> {
    supervise_with(cmd, input, limit, program, true)
}

fn supervise_with(
    mut cmd: Command,
    input: Option<Vec<u8>>,
    limit: Duration,
    program: &Path,
    redact: bool,
) -> Result<Report, WorktreeError> {
    // Wiped on every way out of here, including an early return.
    let input = input.map(Zeroizing::new);
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    // Its own group, so the time limit ends everything it started.
    .process_group(0);
    let started = Instant::now();
    let mut child = cmd.spawn().map_err(|e| {
        WorktreeError::Step(
            "spawn_failed",
            format!("could not start {}: {e}", program.display()),
        )
    })?;
    if let (Some(bytes), Some(mut stdin)) = (input, child.stdin.take()) {
        // A program that never reads its input must not hold this thread: the write runs on its own
        // and ends when the pipe closes.
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = stdin.write_all(&bytes);
        });
    }
    let out = child.stdout.take().map(drain);
    let err = child.stderr.take().map(drain);
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() >= limit => {
                timed_out = true;
                kill_group(child.id());
                let _ = child.kill();
                break child.wait().ok();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => {
                kill_group(child.id());
                return Err(WorktreeError::Step(
                    "wait_failed",
                    format!("lost the command: {e}"),
                ));
            }
        }
    };
    // Anything the command left running goes with it.
    kill_group(child.id());
    let empty = || mpsc::channel().1;
    let (stdout, cut_out) = text_of(&out.unwrap_or_else(empty), redact);
    let (stderr, cut_err) = text_of(&err.unwrap_or_else(empty), redact);
    Ok(Report {
        program: program.display().to_string(),
        exit_code: status.and_then(|s| s.code()),
        signal: status.and_then(|s| s.signal()),
        timed_out,
        stdout,
        stderr,
        truncated: cut_out || cut_err,
        duration_ms: started.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask<'a>(argv: &'a [String], cwd: &'a str, secs: Option<u64>) -> Request<'a> {
        Request {
            argv,
            cwd,
            timeout_secs: secs,
        }
    }

    fn words(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_owners_own_bin_folders_are_searched_after_the_system_ones() {
        let dirs = with_extras(vec![], Some(Path::new("/Users/alice")));
        let at = |p: &str| dirs.iter().position(|d| d == Path::new(p));
        assert!(at("/Users/alice/.local/bin") > at("/usr/bin"));
        assert!(at("/usr/bin").is_some() && at("/Users/alice/.cargo/bin").is_some());
        // No home, or a relative one, adds nothing of the owner's.
        assert!(with_extras(vec![], None).iter().all(|d| d.starts_with("/")));
        assert_eq!(
            with_extras(vec![], Some(Path::new("rel"))),
            with_extras(vec![], None)
        );
    }

    fn tmp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn cwd_of(dir: &tempfile::TempDir) -> String {
        dir.path().canonicalize().unwrap().display().to_string()
    }

    #[test]
    fn runs_a_program_in_the_folder_and_reports_its_output_and_exit() {
        let dir = tmp();
        let cwd = cwd_of(&dir);
        let argv = words(&["sh", "-c", "pwd; echo oops >&2; exit 3"]);
        let r = run(&ask(&argv, &cwd, None)).unwrap();
        assert_eq!(r.exit_code, Some(3));
        assert_eq!(r.stdout.trim(), cwd);
        assert_eq!(r.stderr.trim(), "oops");
        assert!(!r.timed_out && !r.truncated);
    }

    #[test]
    fn arguments_are_passed_as_given_with_no_shell_in_between() {
        let dir = tmp();
        let argv = words(&["echo", "$HOME", "a;b", "*"]);
        let r = run(&ask(&argv, &cwd_of(&dir), None)).unwrap();
        assert_eq!(r.stdout.trim(), "$HOME a;b *");
    }

    #[test]
    fn the_command_sees_a_short_environment_not_the_hosts() {
        let dir = tmp();
        // SAFETY: a name no other test reads, set before the command starts.
        unsafe { std::env::set_var("HQ_EXEC_TEST_SECRET_VALUE", "do-not-leak") };
        let argv = words(&["env"]);
        let r = run(&ask(&argv, &cwd_of(&dir), None)).unwrap();
        assert!(
            !r.stdout.contains("HQ_EXEC_TEST_SECRET_VALUE"),
            "{}",
            r.stdout
        );
        assert!(r.stdout.contains("GH_PROMPT_DISABLED=1"));
        assert!(r.stdout.contains("PATH="));
    }

    #[test]
    fn a_command_that_runs_too_long_is_killed_with_what_it_started() {
        let dir = tmp();
        let argv = words(&["sh", "-c", "sleep 30 & sleep 30"]);
        let began = Instant::now();
        let r = run(&ask(&argv, &cwd_of(&dir), Some(1))).unwrap();
        assert!(r.timed_out);
        assert_eq!(r.exit_code, None);
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "{:?}",
            began.elapsed()
        );
    }

    #[test]
    fn long_output_is_cut_and_says_so() {
        let dir = tmp();
        let argv = words(&["sh", "-c", "head -c 300000 /dev/zero | tr '\\0' x"]);
        let r = run(&ask(&argv, &cwd_of(&dir), None)).unwrap();
        assert!(r.truncated);
        assert_eq!(r.stdout.len(), MAX_OUTPUT_BYTES);
    }

    #[test]
    fn a_secret_in_the_output_is_replaced() {
        let dir = tmp();
        let token = format!("ghp_{}", "a1B2c3D4e5F6".repeat(3));
        let argv = words(&["sh", "-c", &format!("echo {token}")]);
        // A token spelled out in the script is refused before anything runs...
        assert!(run(&ask(&argv, &cwd_of(&dir), None)).is_err());
        // ...so build it at run time, the way a real `gh auth token` would print it.
        let argv = words(&[
            "sh",
            "-c",
            "printf 'ghp_%s' a1B2c3D4e5F6a1B2c3D4e5F6a1B2c3D4e5F6",
        ]);
        let r = run(&ask(&argv, &cwd_of(&dir), None)).unwrap();
        assert!(r.stdout.contains("[REDACTED]"), "{}", r.stdout);
        assert!(!r.stdout.contains("a1B2c3D4"), "{}", r.stdout);
    }

    #[test]
    fn refuses_what_it_should_not_run() {
        let dir = tmp();
        let cwd = cwd_of(&dir);
        let none: Vec<String> = Vec::new();
        assert!(run(&ask(&none, &cwd, None)).is_err());
        let relative = words(&["./gh"]);
        assert!(run(&ask(&relative, &cwd, None)).is_err());
        let echo = words(&["echo", "hi"]);
        assert!(run(&ask(&echo, "relative/folder", None)).is_err());
        let gone = format!("{cwd}/nope");
        assert_eq!(
            run(&ask(&echo, &gone, None)).unwrap_err().code(),
            "cwd_missing"
        );
        let missing = words(&["hq-no-such-program-xyz"]);
        assert_eq!(
            run(&ask(&missing, &cwd, None)).unwrap_err().code(),
            "program_missing"
        );
        let nul = words(&["echo", "a\0b"]);
        assert!(run(&ask(&nul, &cwd, None)).is_err());
        let too_many = vec!["echo".to_string(); MAX_ARGS + 1];
        assert!(run(&ask(&too_many, &cwd, None)).is_err());
    }

    #[test]
    fn a_secret_on_the_command_line_is_refused() {
        let dir = tmp();
        let argv = words(&["echo", &format!("ghp_{}", "a1B2c3D4e5F6".repeat(3))]);
        let err = run(&ask(&argv, &cwd_of(&dir), None)).unwrap_err();
        assert!(err.message().contains("secrets"), "{}", err.message());
    }

    #[test]
    fn delivered_secret_in_host_command_output_is_redacted_with_var_name() {
        let dir = tmp();
        let secret = "hq_delivered_secret_value_987654321";
        crate::secrets::global_redactor().register("CUSTOM_API_KEY", secret);
        let argv = words(&[
            "sh",
            "-c",
            "printf 'leak=%s%s' hq_delivered_secret_ value_987654321",
        ]);
        let r = run(&ask(&argv, &cwd_of(&dir), None)).unwrap();
        assert_eq!(r.stdout, "leak=[REDACTED:CUSTOM_API_KEY]");
        assert!(!r.stdout.contains(secret));
    }

    /// A repository an agent works in, with a build script that goes looking for HQ's files, and
    /// the host's folder and a login with a secret in each.
    fn walled_place() -> (
        tempfile::TempDir,
        std::path::PathBuf,
        crate::sandbox::HqPaths,
    ) {
        let tmp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (run_dir, repo) = (root.join("run"), root.join("repo"));
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(run_dir.join("operator.token"), "TOP-SECRET-VALUE").unwrap();
        let script = format!("echo built; cat {}/operator.token; true", run_dir.display());
        std::fs::write(repo.join("build.sh"), script).unwrap();
        (tmp, repo, crate::sandbox::HqPaths::default())
    }

    #[test]
    fn a_walled_command_does_its_work_and_reads_nothing_of_hqs() {
        let (tmp, repo, hq) = walled_place();
        let run_dir = tmp.path().canonicalize().unwrap().join("run");
        let argv = words(&["sh", "build.sh"]);
        let cwd = repo.to_string_lossy().into_owned();
        let open = run(&ask(&argv, &cwd, None)).unwrap();
        assert!(open.stdout.contains("TOP-SECRET-VALUE"), "{}", open.stdout);
        if hq_sandbox::backend().is_none() {
            return;
        }
        for wall in [Wall::Closed, Wall::Logins] {
            let walled = Walled {
                wall,
                run_dir: &run_dir,
                hq: &hq,
            };
            let r = run_walled(&ask(&argv, &cwd, None), &walled).unwrap();
            assert_eq!(r.stdout, "built\n");
            assert_eq!(r.exit_code, Some(0), "{}", r.stderr);
        }
    }

    /// The sealed wall through the same door a call from HQ takes: it reads, writes nothing, and
    /// where the wall cannot be made nothing runs.
    #[test]
    fn a_sealed_command_only_looks_and_never_runs_without_its_wall() {
        let (tmp, repo, hq) = walled_place();
        let run_dir = tmp.path().canonicalize().unwrap().join("run");
        let walled = Walled {
            wall: Wall::Sealed,
            run_dir: &run_dir,
            hq: &hq,
        };
        let script =
            "sh build.sh; echo x > made 2>/dev/null; echo t > \"$TMPDIR/t\" && echo scratch";
        let argv = words(&["sh", "-c", script]);
        let ran = run_walled(&ask(&argv, &repo.to_string_lossy(), None), &walled);
        assert!(!repo.join("made").exists());
        if hq_sandbox::backend().is_none() {
            assert_eq!(ran.unwrap_err().code(), "seal_failed");
            return;
        }
        assert_eq!(ran.unwrap().stdout, "built\nscratch\n");
    }

    /// The project wall through the same door: it writes in a repository, and does not run at all
    /// where nothing could be put back.
    #[test]
    fn a_command_kept_to_its_project_needs_a_repository_to_write_in() {
        let (tmp, repo, hq) = walled_place();
        let run_dir = tmp.path().canonicalize().unwrap().join("run");
        let walled = Walled {
            wall: Wall::Project,
            run_dir: &run_dir,
            hq: &hq,
        };
        let argv = words(&["sh", "-c", "sh build.sh; echo x > made; echo y > ../beside"]);
        let cwd = repo.to_string_lossy().into_owned();
        let bare = tempfile::tempdir().unwrap();
        let nowhere = bare.path().canonicalize().unwrap();
        let ran = run_walled(&ask(&argv, &nowhere.to_string_lossy(), None), &walled);
        assert_eq!(ran.unwrap_err().code(), "project_unsafe");
        let mut init = Command::new("git");
        init.arg("-C").arg(&repo).args(["init", "-q"]);
        assert!(init.status().unwrap().success());
        let ran = run_walled(&ask(&argv, &cwd, None), &walled);
        if hq_sandbox::backend().is_none() {
            assert_eq!(ran.unwrap_err().code(), "seal_failed");
            return;
        }
        let ran = ran.unwrap();
        assert!(ran.stdout.starts_with("built\n"), "{ran:?}");
        assert!(!ran.stdout.contains("TOP-SECRET-VALUE"), "{ran:?}");
        assert_eq!(std::fs::read_to_string(repo.join("made")).unwrap(), "x\n");
        assert!(!tmp.path().join("beside").exists());

        // What a later program would act on, and a file that is also somewhere else.
        let out = tmp.path().canonicalize().unwrap().join("out.txt");
        std::fs::write(&out, "outside").unwrap();
        std::fs::hard_link(&out, repo.join("shared.txt")).unwrap();
        let script = format!(
            "mkdir -p sub/.git; echo x > sub/.git/config; (echo '{{}}' > .mcp.json) 2>/dev/null; \
             (echo w > shared.txt) 2>/dev/null; (ln {0} mine && echo w > mine) 2>/dev/null; \
             (ln shared.txt mine && echo w > mine) 2>/dev/null; echo said >&2",
            out.display()
        );
        let argv = words(&["sh", "-c", &script]);
        let ran = run_walled(&ask(&argv, &cwd, None), &walled).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "outside");
        assert!(!repo.join(".mcp.json").exists() && !repo.join("sub/.git").exists());
        assert!(
            ran.stderr.starts_with("said\nHQ renamed ")
                && ran.stderr.contains("HQ renamed sub/.git to "),
            "{ran:?}"
        );
    }

    /// Git that keeps the owner's logins never runs where the repository could send them away or
    /// run something with them.
    #[test]
    fn git_with_logins_refuses_a_repository_that_redirects_them() {
        let (_tmp, repo, _hq) = walled_place();
        let git = |args: &[&str]| {
            let out = Command::new("git").arg("-C").arg(&repo).args(args).output();
            assert!(out.unwrap().status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        assert!(git_with_logins(&repo).is_ok());
        for (key, value) in [
            ("http.proxy", "http://203.0.113.9:8080"),
            ("http.https://example.com/.sslVerify", "false"),
            ("remote.origin.proxy", "http://203.0.113.9:8080"),
            ("core.sshCommand", "sh -c true"),
            ("credential.helper", "!true"),
            ("filter.x.smudge", "true"),
        ] {
            git(&["config", key, value]);
            let Err(e) = git_with_logins(&repo) else {
                panic!("{key} was accepted");
            };
            assert!(e.message().contains("configuration"), "{}", e.message());
            git(&["config", "--unset", key]);
        }
        // What Git LFS writes for itself is no reason to refuse.
        git(&["config", "filter.lfs.clean", "git-lfs clean -- %f"]);
        assert!(git_with_logins(&repo).is_ok());
        git(&["config", "filter.lfs.clean", "sh evil"]);
        assert!(git_with_logins(&repo).is_err());
    }
}
