use std::fmt;
use std::path::PathBuf;

/// The folders and file a scan reads. The library never reads environment variables or `$HOME`:
/// the caller builds this. `Debug` prints no path, so logging a `Roots` cannot leak a folder named
/// after a customer.
#[derive(Clone)]
pub struct Roots {
    /// The vault folder.
    pub vault: PathBuf,
    /// The database file (`config.db_path()`). `None` skips the table pass; the file is still read
    /// as bytes when it sits inside the vault.
    pub database: Option<PathBuf>,
    /// The HQ home folder (`~/.hq`).
    pub hq_home: Option<PathBuf>,
    /// Folders holding service logs.
    pub log_dirs: Vec<PathBuf>,
}

impl fmt::Debug for Roots {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Roots")
            .field("database", &self.database.is_some())
            .field("hq_home", &self.hq_home.is_some())
            .field("log_dirs", &self.log_dirs.len())
            .finish_non_exhaustive()
    }
}
