//! How the host starts `adb`: one fixed program, the words it is given as a list (no shell), the
//! host's usual short environment and time limit. A trait so tests put a fake in its place.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

/// What one `adb` call printed and how it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Out {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

impl Out {
    pub fn ok(&self) -> bool {
        self.code == Some(0) && !self.timed_out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// `adb` is not installed where the host can find it.
    Missing,
    /// It could not be started at all.
    Failed(String),
}

/// Runs `adb <args>` and waits for it, up to `limit`. The words after `adb` are all there is: the
/// caller never supplies the program.
pub trait Adb: Send + Sync {
    fn run(&self, args: &[String], limit: Duration) -> Result<Out, RunError>;
}

/// The real thing. `path` is where it looks for the `adb` program; `None` means the host's usual
/// search path plus the Android SDK's folders. Tests give it a folder holding a fake `adb`.
pub struct RealAdb {
    path: Option<OsString>,
}

impl RealAdb {
    pub fn new() -> Self {
        Self { path: None }
    }

    #[cfg(test)]
    pub fn with_path(path: OsString) -> Self {
        Self { path: Some(path) }
    }
}

impl Default for RealAdb {
    fn default() -> Self {
        Self::new()
    }
}

/// Folders the Android SDK's `platform-tools` is usually in, after the host's own search path.
fn sdk_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(root) = std::env::var_os(var).map(PathBuf::from)
            && root.is_absolute()
        {
            dirs.push(root.join("platform-tools"));
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && home.is_absolute()
    {
        dirs.push(home.join("Library/Android/sdk/platform-tools"));
        dirs.push(home.join("Android/Sdk/platform-tools"));
    }
    dirs.push(PathBuf::from(
        "/opt/homebrew/share/android-commandlinetools/platform-tools",
    ));
    dirs
}

fn search_path() -> OsString {
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&crate::exec::search_path()).collect();
    for d in sdk_dirs() {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// The `adb` found on that search path.
pub(super) fn program() -> Option<PathBuf> {
    crate::exec::find_program("adb", &search_path(), &std::env::temp_dir()).ok()
}

/// Where the commands run from: a folder that always exists.
fn workdir() -> String {
    std::env::temp_dir().to_string_lossy().into_owned()
}

impl Adb for RealAdb {
    fn run(&self, args: &[String], limit: Duration) -> Result<Out, RunError> {
        let mut argv = vec!["adb".to_string()];
        argv.extend(args.iter().cloned());
        let cwd = workdir();
        let req = crate::exec::Request {
            argv: &argv,
            cwd: &cwd,
            timeout_secs: Some(limit.as_secs().max(1)),
        };
        match crate::exec::run_on_path(&req, &self.path.clone().unwrap_or_else(search_path)) {
            Ok(r) => Ok(Out {
                code: r.exit_code,
                stdout: r.stdout,
                stderr: r.stderr,
                timed_out: r.timed_out,
            }),
            Err(e) if e.code() == "program_missing" => Err(RunError::Missing),
            Err(e) => Err(RunError::Failed(e.message().to_string())),
        }
    }
}
