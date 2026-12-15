//! What the host process installs for `hq-edge`: the coder loop ([`Coder`]) and the backend that
//! builds a session's steps ([`Backend`]). The GitHub-facing implementation lives in
//! `github::edge`, a higher layer, so this module names neither GitHub nor a model provider.

use super::Env;
use super::machine::{CoderDone, CoderRun};
use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, OnceLock};

/// The one scoped coder loop. Installed once by the process that owns the LLM provider router
/// (`hq-agent`), so this crate never names a provider.
#[async_trait]
pub trait Coder: Send + Sync {
    /// The models the active router offers for coding, most preferred first.
    fn models(&self) -> Vec<String>;
    /// Runs one loop confined to `run.checkout`, with file and search tools and no shell.
    async fn run(&self, run: CoderRun) -> Result<CoderDone>;
}

static CODER: OnceLock<Arc<dyn Coder>> = OnceLock::new();

/// Installs the coder. The first call wins.
pub fn install_coder(coder: Arc<dyn Coder>) {
    let _ = CODER.set(coder);
}

pub fn installed() -> Option<Arc<dyn Coder>> {
    CODER.get().cloned()
}

/// Builds the [`Env`] of one spawn: the steps that clone, publish and read CI, and the
/// repositories the owner allows. Installed once by `github::edge::install`.
pub trait Backend: Send + Sync {
    fn env(&self) -> Result<Env>;
}

static BACKEND: OnceLock<Arc<dyn Backend>> = OnceLock::new();

/// Installs the backend. The first call wins.
pub fn install_backend(backend: Arc<dyn Backend>) {
    let _ = BACKEND.set(backend);
}

pub(super) fn backend() -> Option<Arc<dyn Backend>> {
    BACKEND.get().cloned()
}

/// Whether a coder failure says the model (not the request) is the problem, and which kind. For a
/// [`Coder`] that wraps its error in [`machine::ModelUnavailable`].
pub fn classify_unavailable(error: &str) -> Option<crate::harness_session::failover::Kind> {
    crate::harness_session::fallback::unavailable_kind(error)
}
