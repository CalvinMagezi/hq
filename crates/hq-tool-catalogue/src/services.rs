//! What the tool factories are given.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hq_core::config::HqConfig;
use hq_core::identity::RequestIdentity;
use hq_core::self_management::Provenance;
use hq_db::Database;
use hq_tools_coding::file_edit::{FileHistory, FileStateCache};
use hq_vault::VaultClient;

/// The web server's pending-secret store, handed to the tools that file a card into it.
pub use hq_tools::secret_intake::SecretIntake;

/// Where the tools are going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// The MCP server: outside agents and launched helpers, holding an owner's key.
    Mcp,
    /// HQ's own native chat session.
    Chat,
}

/// Who is behind a chat turn. Only a chat has one.
#[derive(Debug, Clone)]
pub struct ChatTurn {
    /// The request identity of the turn, when the caller knows it (a web thread, a relay chat).
    pub identity: Option<RequestIdentity>,
    /// How the turn started: typed by the owner, automated, an ask, a sub-agent.
    pub provenance: Provenance,
    /// Tools the turn lists although `provenance` withholds them: the tools of the calls the owner
    /// approved, on a turn their answer started (`SessionBuilder::resume_allows`). Empty on every
    /// other turn.
    pub allowed: Vec<String>,
}

/// The file-state cache and history the chat's own read, write and edit tools share, so a batch
/// edit sees what they read and a rollback undoes what they wrote.
#[derive(Clone)]
pub struct FileState {
    pub cache: FileStateCache,
    pub history: FileHistory,
}

/// Everything a tool factory may need. One struct instead of a different argument list per call
/// site and a handful of process-wide `install_*` cells.
pub struct ToolServices<'a> {
    pub surface: Surface,
    pub vault_path: PathBuf,
    /// The vault client the surface already holds; the chat opens one when it has none.
    pub vault: Option<Arc<VaultClient>>,
    pub db: Option<Arc<Database>>,
    /// `None` is a caller that never loaded a configuration (an MCP test): each factory then uses
    /// the same defaults it always did.
    pub config: Option<&'a HqConfig>,
    pub skills_dir: PathBuf,
    pub agents_dir: PathBuf,
    /// The id `load_skill` logs under.
    pub session_id: String,
    pub chat: Option<ChatTurn>,
    /// Set by the chat, which shares one cache between its file tools and `file_edit_batch`.
    pub file_state: Option<FileState>,
    /// The web server's pending-secret store, for a tool that files a card for somebody outside
    /// HQ's chat. `None` where this process runs no web server.
    pub secret_intake: Option<SecretIntake>,
}

impl<'a> ToolServices<'a> {
    /// The MCP server. It is process-wide rather than per session, so `load_skill` telemetry gets
    /// one id for its lifetime, like tool_usage's "mcp-external".
    pub fn mcp(
        vault: Arc<VaultClient>,
        db: Arc<Database>,
        skills_dir: PathBuf,
        agents_dir: PathBuf,
        config: Option<&'a HqConfig>,
    ) -> Self {
        Self {
            surface: Surface::Mcp,
            vault_path: vault.vault_path().to_path_buf(),
            vault: Some(vault),
            db: Some(db),
            config,
            skills_dir,
            agents_dir,
            session_id: format!("mcp-{}", uuid::Uuid::new_v4()),
            chat: None,
            file_state: None,
            secret_intake: None,
        }
    }

    /// The same, with the pending store this process's web server answers cards from.
    pub fn with_secret_intake(mut self, intake: Option<SecretIntake>) -> Self {
        self.secret_intake = intake;
        self
    }

    /// One native chat session.
    pub fn chat(
        vault_path: &Path,
        db: Option<Arc<Database>>,
        config: &'a HqConfig,
        turn: ChatTurn,
        session_id: &str,
        file_state: FileState,
    ) -> Self {
        Self {
            surface: Surface::Chat,
            vault_path: vault_path.to_path_buf(),
            vault: VaultClient::new(vault_path.to_path_buf())
                .ok()
                .map(Arc::new),
            db,
            config: Some(config),
            skills_dir: hq_core::skills_dir(vault_path),
            agents_dir: vault_path.join("Agents"),
            session_id: session_id.to_string(),
            chat: Some(turn),
            file_state: Some(file_state),
            secret_intake: None,
        }
    }

    /// The database, for a group that `needs_db` and so is never built without one.
    pub(crate) fn db(&self) -> Arc<Database> {
        self.db
            .clone()
            .expect("a group that needs_db has a database")
    }

    /// The web thread this chat turn answers, if any.
    pub(crate) fn web_thread(&self) -> Option<String> {
        self.chat
            .as_ref()?
            .identity
            .as_ref()?
            .web_thread()
            .map(str::to_string)
    }

    pub(crate) fn identity(&self) -> Option<&RequestIdentity> {
        self.chat.as_ref()?.identity.as_ref()
    }
}
