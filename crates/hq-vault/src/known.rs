//! What the note index already knows, so a check or a move reads only the notes it must.
//!
//! The index is kept in `vault.db`, which this crate does not open, so whoever has it passes it
//! in (`hq_db::note_index` implements the trait). Every answer may be `None`, and the caller then
//! reads the vault as it always did.

/// One note as the index holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedNote {
    /// Vault-relative, `/`-separated.
    pub path: String,
    /// The file's modified time in seconds when it was read.
    pub modified: i64,
    pub size: u64,
    pub aliases: Vec<String>,
}

pub trait NoteIndex: Send + Sync {
    /// Every note under `Notebooks/`, or `None` until a full pass has finished.
    fn notes(&self) -> Option<Vec<IndexedNote>>;

    /// The notes holding a link that could mean one of `names` (file names or aliases, with or
    /// without `.md`). `None` when it cannot say.
    fn linking_to(&self, names: &[String]) -> Option<Vec<String>>;
}
