//! `self_tools:` — the tools HQ made for itself that the owner approved.
//!
//! Each entry is the owner's approval of one tool, written only by the approved-card path in
//! `hq_tools::my_tool` (never by a model, a note or a helper: the config file is hidden from a
//! helper's sandbox and refused by `file_edit_batch`). It says which computer runs the tool, with
//! which interpreter and entry file, the digest of the exact source the owner read, and the
//! folders the owner allowed it. The command that runs is built from this entry by code, so no
//! text a model can write ever becomes a launch command. The source itself lives in the database;
//! it runs only while it hashes to `digest`. See `docs/security/SELF_MADE_TOOLS.md`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfToolConfig {
    /// Lowercase words, digits, `-` and `_`.
    pub name: String,
    /// The computer that runs it, as `host_list` shows it.
    pub host: String,
    /// One of `hq_core::tool_bundle::INTERPRETERS`.
    pub interpreter: String,
    /// The file the interpreter starts.
    pub entry: String,
    /// `hq_core::tool_bundle::digest` of the interpreter, the entry file and every file.
    pub digest: String,
    /// Folders on that computer the tool may read.
    #[serde(default)]
    pub read: Vec<String>,
    /// Folders on that computer the tool may write.
    #[serde(default)]
    pub write: Vec<String>,
    /// When the owner approved it, RFC 3339.
    #[serde(default)]
    pub approved_at: String,
    /// The owner's switch. A tool that has not been used for a while is also turned off in the
    /// database (`hq_db::self_tools`); that never edits this file.
    #[serde(default = "enabled")]
    pub enabled: bool,
}

fn enabled() -> bool {
    true
}

impl SelfToolConfig {
    /// Whether the tool may touch any folder at all.
    pub fn has_grants(&self) -> bool {
        !self.read.is_empty() || !self.write.is_empty()
    }
}

/// Most tools HQ may have enabled at once.
pub const MAX_ENABLED: usize = 20;
/// Days a tool may go unused before it turns itself off.
pub const IDLE_DAYS: i64 = 14;
