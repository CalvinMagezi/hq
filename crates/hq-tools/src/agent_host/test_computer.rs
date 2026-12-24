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
        // Not the usual hidden `.tmp` name: a hidden folder has rules of its own.
        let dir = tempfile::Builder::new()
            .prefix("computer-")
            .tempdir()
            .unwrap();
        let run = dir.path().join("run");
        let real = Arc::new(
            RealHost::new()
                .with_require_sandbox(true)
                .with_state_dir(&run),
        );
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
