//! A real host for tests, behind its real socket.

use super::{Host, NativeBackend};
use hq_host::{Host as RealHost, Server};
use std::path::Path;
use std::sync::Arc;

/// A real host in a folder of its own that starts only sandboxed helpers, as the owner's do.
pub(crate) struct Computer {
    dir: tempfile::TempDir,
    real: Arc<RealHost>,
    stop: hq_host::StopHandle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Computer {
    pub(crate) fn start() -> Self {
        Self::start_in(&std::env::temp_dir())
    }

    /// The host of the desktop app's own terminals: the owner's, with no sandbox asked for.
    pub(crate) fn desktop() -> Self {
        Self::build(&std::env::temp_dir(), false)
    }

    /// The same, under `parent`: a sandbox test needs the host outside `/tmp`.
    pub(crate) fn start_in(parent: &Path) -> Self {
        Self::build(parent, true)
    }

    /// Opens a plain `sh` with a prompt of its own in the pane `name`, as a tab of the desktop app
    /// runs a shell.
    pub(crate) fn shell(&self, name: &str, cwd: &Path) {
        self.shell_finding(name, cwd, Path::new("/nonexistent"));
    }

    /// The same, with the programs in `first` found before any other.
    pub(crate) fn shell_finding(&self, name: &str, cwd: &Path, first: &Path) {
        let path = std::env::var("PATH").unwrap_or_default();
        let path = format!("{}:{path}", first.display());
        let argv = [
            "env",
            "-i",
            "TERM=xterm",
            &format!("PATH={path}"),
            "PS1=ready> ",
            "sh",
        ]
        .map(str::to_string)
        .to_vec();
        // A tab the desktop app closed left the host: the name is free again.
        let _ = self.real.remove(name);
        self.real
            .spawn(hq_host::SpawnSpec::new(name, argv, cwd))
            .unwrap();
    }

    fn build(parent: &Path, require_sandbox: bool) -> Self {
        // Not the usual hidden `.tmp` name: a hidden folder has rules of its own.
        let dir = tempfile::Builder::new()
            .prefix("computer-")
            .tempdir_in(parent)
            .unwrap();
        let run = dir.path().join("run");
        let mut real = RealHost::new()
            .with_require_sandbox(require_sandbox)
            .with_state_dir(&run);
        // A strict sandbox on Linux reaches its proxy through `hq` itself, which a test binary
        // is not.
        if let Some(hq) = std::env::var_os("HQ_TEST_BINARY") {
            real = real.with_helper_binary(hq);
        }
        let real = Arc::new(real);
        let server = Server::bind(&run, real.clone()).unwrap();
        let stop = server.stop_handle();
        let thread = Some(std::thread::spawn(move || server.serve()));
        Self {
            dir,
            real,
            stop,
            thread,
        }
    }

    pub(crate) fn host(&self) -> Host {
        Arc::new(NativeBackend::new(self.path().join("run")))
    }

    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.real.shutdown();
    }
}
