//! What a caller turns on when it builds a [`Server`].

use super::{Conn, Server};
use std::path::PathBuf;
use std::sync::Arc;

/// See [`Server::with_mcp_url_fix`].
pub type McpUrlFix = fn(String) -> String;

impl Server {
    /// Opens the Chrome bridge socket so the Agent HQ extension can connect and `browser.*` works.
    /// Only the machine's own `hq host serve` calls it, never the desktop app's terminal host: Chrome
    /// has one bridge, and it belongs to the host HQ asks. A failure is reported and the host carries
    /// on without it.
    pub fn with_chrome_bridge(self) -> Self {
        match crate::browser::start() {
            // Listens only once the owner has paired a browser.
            Ok(()) => crate::browser_link::start(crate::chrome_bridge::default_socket_path()),
            Err(e) => eprintln!("hq host: Chrome bridge not started: {e}"),
        }
        self
    }

    /// Lets HQ ask this host to update itself (`host.update_check`, `host.update_apply`,
    /// `host.update_confirm`). Without it those methods answer `update_unavailable`.
    /// `probation` is true when the build now running was just swapped in and is waiting for
    /// HQ's confirmation (see [`crate::update::on_boot`]).
    pub fn with_updates(mut self, support: crate::update::Support, probation: bool) -> Self {
        self.updates = Some(Arc::new(crate::update::State::new(support)));
        self.probation = probation;
        self
    }

    /// Records why this host cannot update itself, so `host.update_*` and `host.status` say why
    /// and what would fix it, instead of a bare refusal.
    pub fn with_updates_off(mut self, off: crate::update::Off) -> Self {
        self.updates_off = Some(Arc::new(off));
        self
    }

    /// Makes `host.hold_awake` count: HQ's asks to stay awake for a job go into `book`, which the
    /// host's assertion thread reads. Without it the method answers that it is not honoured.
    pub fn with_awake(mut self, book: Arc<crate::AwakeBook>) -> Self {
        self.awake = Some(book);
        self
    }

    /// Passes every address HQ sends for an agent's own HQ server through `fix` before the agent
    /// gets it. HQ can hold a port this machine no longer listens on.
    pub fn with_mcp_url_fix(mut self, fix: McpUrlFix) -> Self {
        self.mcp_url_fix = Some(fix);
        self
    }

    /// Lets `host.reload` move the running terminals to `exe`, the file this host was started
    /// from. Only for a caller of [`Server::serve_until_replaced`].
    pub fn with_reload(mut self, exe: PathBuf) -> Self {
        self.reload = Some(exe);
        self
    }
}

impl Conn {
    pub(super) fn mcp_url(&self, url: String) -> String {
        match self.mcp_url_fix {
            Some(fix) => fix(url),
            None => url,
        }
    }
}
