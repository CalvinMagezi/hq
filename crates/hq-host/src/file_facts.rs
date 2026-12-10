//! What HQ is told about files an agent was asked to produce: whether each is there, how big it
//! is and its SHA-256. Plain data, so every platform can read it off the wire; the host reads the
//! files in `files` (Unix only).

use serde::{Deserialize, Serialize};

/// Most paths one call looks at.
pub const MAX_PATHS: usize = 12;
/// Largest file that is hashed. A bigger one is reported with its size and no hash.
pub const MAX_HASHED_BYTES: u64 = 16 * 1024 * 1024;

/// Where a named path stands, as the host saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    /// A regular file inside the agent's folder.
    Found,
    /// Nothing there.
    Missing,
    /// Not a regular file (a folder, a socket).
    NotAFile,
    /// The path leads outside the agent's folder, so it was not looked at.
    Outside,
}

/// One path an agent was asked to produce, and what the host found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileFact {
    /// As asked, relative to the agent's folder or absolute.
    pub path: String,
    pub state: FileState,
    #[serde(default)]
    pub bytes: Option<u64>,
    /// Lowercase hex SHA-256, for a found file of at most [`MAX_HASHED_BYTES`].
    #[serde(default)]
    pub sha256: Option<String>,
}
