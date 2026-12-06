//! The record of what one turn changed in an agent's folder. Plain data, so every platform can
//! read it off the wire; the host measures it in `turn_changes` (Unix only).

use serde::{Deserialize, Serialize};

/// Most files a record lists; the counts still cover the rest.
pub const MAX_FILES: usize = 100;

/// One file a turn changed. `status` is git's letter: `A` added, `M` modified, `D` deleted,
/// `T` type changed. A binary file has no line counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub status: char,
    #[serde(default)]
    pub added: Option<u64>,
    #[serde(default)]
    pub removed: Option<u64>,
}

/// How far an agent says it has got through the plan it announced. The agent's own word: it says
/// nothing about what git shows, and a plan the agent never revises reads as no progress.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanProgress {
    /// Steps the agent marks done.
    #[serde(default)]
    pub done: u32,
    /// Steps in the plan.
    #[serde(default)]
    pub total: u32,
    /// The step in progress, or the first not yet done, in the agent's words (cut short).
    #[serde(default)]
    pub now: Option<String>,
}

/// What one turn changed in the agent's folder, with paths relative to that folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnChanges {
    /// The first [`MAX_FILES`] files, by path.
    #[serde(default)]
    pub files: Vec<ChangedFile>,
    /// Files changed beyond the ones listed.
    #[serde(default)]
    pub more: usize,
    /// Lines added and removed over every changed file, listed or not.
    #[serde(default)]
    pub added: u64,
    #[serde(default)]
    pub removed: u64,
    /// Commits made on the way: how far HEAD moved during the turn.
    #[serde(default)]
    pub commits: u32,
    /// Files the agent's edit tools said they edited that git shows no change for.
    #[serde(default)]
    pub claimed_unchanged: Vec<String>,
    /// Changed files none of its edit reports named (a shell command, a generator).
    #[serde(default)]
    pub unreported: Vec<String>,
}

impl TurnChanges {
    /// Nothing changed, no commit was made and the agent claimed nothing.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
            && self.more == 0
            && self.commits == 0
            && self.claimed_unchanged.is_empty()
    }

    /// How many files changed in all.
    pub fn total_files(&self) -> usize {
        self.files.len() + self.more
    }
}
