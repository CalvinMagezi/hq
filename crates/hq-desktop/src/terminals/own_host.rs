//! The host the terminals live in: `hq host serve --dir ~/.hq/desktop/terminals
//! --allow-unsandboxed`, started on first use and then left running.
//!
//! It is a different host from the one HQ starts helpers in, for two reasons. A person's own shell
//! has to run without the helper sandbox, and `--allow-unsandboxed` is a switch for the whole
//! host, so it must not be the one that runs helpers. And the terminals must survive the app: the
//! host is started in its own process group and the app never stops it, so closing the window or
//! updating the app leaves every shell and every agent running, ready to be attached again.

use std::path::{Path, PathBuf};
use std::time::Duration;

const READY_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(unix)]
const READY_POLL: Duration = Duration::from_millis(20);

#[derive(Debug, thiserror::Error)]
pub enum OwnHostError {
    #[error("HQ cannot use the folder {path}: {reason}", path = .0.display(), reason = .1)]
    Folder(PathBuf, String),
    #[error("The terminals could not start. {0}")]
    Spawn(String),
    #[error(
        "The terminals are not built for Windows yet. On Windows, HQ runs in WSL2 (docs/WINDOWS.md)."
    )]
    NotOnThisSystem,
    #[error("The terminal host did not answer within {} seconds. Open the app again, or look at {} to see why.", READY_TIMEOUT.as_secs(), .0.display())]
    NotReady(PathBuf),
}

/// What an `ensure` found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ensured {
    /// Already running; nothing was started.
    Running,
    /// Started just now.
    Started,
}

/// Where the host keeps its socket and token, under the desktop app's own folder.
pub fn host_dir(desktop_dir: &Path) -> PathBuf {
    desktop_dir.join("terminals")
}

/// Where the host's output goes.
pub fn log_path(desktop_dir: &Path) -> PathBuf {
    desktop_dir.join("terminals-host.log")
}

/// The arguments that start the host.
pub fn args(dir: &Path) -> Vec<String> {
    vec![
        "host".into(),
        "serve".into(),
        "--dir".into(),
        dir.display().to_string(),
        "--allow-unsandboxed".into(),
    ]
}

/// Makes sure the terminal host answers, starting it when it does not. Blocking: run it off the
/// async runtime. The host is never stopped from here.
#[cfg(not(unix))]
pub fn ensure(_hq_program: &Path, _desktop_dir: &Path) -> Result<Ensured, OwnHostError> {
    // Refused rather than started: the host's pseudo-terminals and its socket are Unix-only.
    Err(OwnHostError::NotOnThisSystem)
}

/// Makes sure the terminal host answers, starting it when it does not. Blocking: run it off the
/// async runtime. The host is never stopped from here.
#[cfg(unix)]
pub fn ensure(hq_program: &Path, desktop_dir: &Path) -> Result<Ensured, OwnHostError> {
    use hq_host::Client;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let dir = host_dir(desktop_dir);
    if Client::connect(&dir).is_ok() {
        return Ok(Ensured::Running);
    }
    private_dir(&dir)?;
    let log = log_path(desktop_dir);
    let log_file = open_log(&log)
        .map_err(|e| OwnHostError::Folder(log.clone(), crate::plain::io_words(&e)))?;
    let err_file = log_file
        .try_clone()
        .map_err(|e| OwnHostError::Folder(log.clone(), crate::plain::io_words(&e)))?;
    let mut command = Command::new(hq_program);
    command
        .args(args(&dir))
        // The machine's own host holds the TCP gate port; this one must not ask for it too.
        .env(hq_host::NO_GATE_ENV, "1")
        .stdin(Stdio::null())
        .stdout(log_file)
        .stderr(err_file);
    detach(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| OwnHostError::Spawn(crate::plain::spawn_words(hq_program, &e)))?;
    let started = Instant::now();
    loop {
        if Client::connect(&dir).is_ok() {
            // Reap it if it ever ends while the app runs; otherwise it would stay a zombie.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(Ensured::Started);
        }
        if let Ok(Some(_)) | Err(_) = child.try_wait() {
            return Err(OwnHostError::NotReady(log));
        }
        if started.elapsed() >= READY_TIMEOUT {
            // Leave a host that is merely slow alone: the next call finds it answering.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Err(OwnHostError::NotReady(log));
        }
        std::thread::sleep(READY_POLL);
    }
}

#[cfg(unix)]
fn detach(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(unix)]
fn private_dir(dir: &Path) -> Result<(), OwnHostError> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let fail =
        |e: std::io::Error| OwnHostError::Folder(dir.to_path_buf(), crate::plain::io_words(&e));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(fail)?;
    // The host refuses a folder anyone else can open; make that true of an older one too.
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(fail)
}

#[cfg(unix)]
fn open_log(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    crate::logfile::rotate_if_large(path, crate::logfile::MAX_LOG_BYTES);
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_runs_unsandboxed_in_its_own_folder() {
        let a = args(Path::new("/d/terminals"));
        assert_eq!(a[..2], ["host", "serve"]);
        assert!(a.contains(&"--allow-unsandboxed".to_string()));
        let dir_at = a.iter().position(|x| x == "--dir").unwrap();
        assert_eq!(a[dir_at + 1], "/d/terminals");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_cannot_start_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let err = ensure(Path::new("/nonexistent/hq"), dir.path()).unwrap_err();
        assert!(matches!(err, OwnHostError::Spawn(_)), "{err}");
        let said = err.to_string();
        assert!(!said.contains("os error"), "{said}");
        assert!(said.contains("/nonexistent/hq"), "{said}");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_exits_at_once_is_not_waited_for() {
        use std::time::Instant;
        let dir = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let err = ensure(Path::new("/usr/bin/true"), dir.path()).unwrap_err();
        assert!(matches!(err, OwnHostError::NotReady(_)), "{err}");
        assert!(started.elapsed() < READY_TIMEOUT);
    }

    #[cfg(not(unix))]
    #[test]
    fn the_terminal_host_is_refused_on_windows_and_nothing_starts() {
        let dir = tempfile::tempdir().unwrap();
        let err = ensure(Path::new(r"C:\hq\hq.exe"), dir.path()).unwrap_err();
        assert!(matches!(err, OwnHostError::NotOnThisSystem), "{err}");
        assert!(!log_path(dir.path()).exists());
    }
}
