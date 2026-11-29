//! What a scan found. Counts, place keys and nothing typed by a person: no name, no path, no
//! table or column name, no file content.

use serde::Serialize;

use crate::places::Place;

/// What the scan cannot see, said in every report so a zero is never read as "gone".
pub const LIMITS: &[&str] = &[
    "Spellings searched: the name as typed, JSON-escaped, URL-encoded (%20 and +) and slugged (hyphen and underscore), ASCII case-insensitive; in files also UTF-16 little and big endian. Not found: nicknames, typos, other Unicode case, other Unicode normalization (NFC against NFD), a name split across lines, and UTF-16 inside database values.",
    "No word boundary is checked, so a short name also counts inside longer words. Names under 3 characters are refused.",
    "Binary files are searched as raw bytes only: a name in a compressed or encrypted file (a workbook, a PDF, a backup) is not found.",
    "Binary values in database columns are not read.",
    "A database with unreplayed -wal content and no -shm, or with a -journal, is not read as tables, only as bytes.",
    "A file that changes while it is read can be counted once or twice, and reading a file can change its access time (contents and names are never changed).",
    "A very large database value is copied a few times in memory while it is searched.",
    "The places listed as not seen are outside the folders the scan is given.",
    "When `complete` is false something was not looked at: a missing or unreadable folder, entry or file, a cut-off deep folder, a pipe or socket, a database that is missing, linked or unreadable, or a file that changed under the scan. A total of zero then means nothing.",
];

/// Everything the file walk did not look at. Each is a count of times, never a name or a path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Skipped {
    /// A root that does not exist or could not be resolved.
    pub roots_missing: u64,
    /// A folder that could not be listed.
    pub dirs_unreadable: u64,
    /// A folder entry or its type that could not be read.
    pub entries_unreadable: u64,
    /// A folder deeper than the walk goes, not entered.
    pub depth_cut: u64,
    /// A pipe, socket or device: not a regular file, not opened.
    pub not_regular: u64,
}

impl Skipped {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Counts for the files of one place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaceCount {
    pub place: Place,
    pub files_scanned: u64,
    pub text_files_with_name: u64,
    pub text_matches: u64,
    pub binary_files_with_name: u64,
    pub binary_matches: u64,
    /// Files and folders whose own name holds the name.
    pub names_with_name: u64,
    /// Links met and not followed.
    pub links_not_followed: u64,
    /// Files that could not be opened or read.
    pub files_unreadable: u64,
}

impl PlaceCount {
    pub(crate) fn new(place: Place) -> Self {
        Self {
            place,
            files_scanned: 0,
            text_files_with_name: 0,
            text_matches: 0,
            binary_files_with_name: 0,
            binary_matches: 0,
            names_with_name: 0,
            links_not_followed: 0,
            files_unreadable: 0,
        }
    }

    /// Everything in this place that holds the name.
    pub fn hits(&self) -> u64 {
        self.text_matches + self.binary_matches + self.names_with_name
    }
}

/// Counts for the database's tables.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DatabaseCount {
    pub present: bool,
    pub tables_scanned: u64,
    pub columns_scanned: u64,
    pub values_with_name: u64,
    pub matches: u64,
    pub binary_values_not_read: u64,
    /// Tables that could not be read, such as one whose module is not built in.
    pub tables_unreadable: u64,
    /// The table pass was skipped: a -wal holds data but no -shm exists, and reading it would
    /// create one. The raw bytes of the files are still counted by the file pass.
    pub skipped_unreplayed_wal: bool,
    /// The table pass was skipped: a -journal exists, which a read-only open cannot replay.
    pub skipped_hot_journal: bool,
    /// A database path was given and nothing could be examined there.
    pub not_found: bool,
    /// The database path is a link or not a regular file, so it was not opened.
    pub not_regular_file: bool,
    /// A -wal, -shm or -journal appeared, vanished or was replaced between choosing how to open the
    /// file and the end of the scan. Either HQ started or stopped, or the open created one.
    pub side_files_changed: bool,
}

impl DatabaseCount {
    /// Whether the table pass looked at everything it was asked to.
    pub fn complete(&self) -> bool {
        self.tables_unreadable == 0
            && !(self.skipped_unreplayed_wal
                || self.skipped_hot_journal
                || self.not_found
                || self.not_regular_file
                || self.side_files_changed)
    }
}

/// The result of a scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanReport {
    pub places: Vec<PlaceCount>,
    pub database: DatabaseCount,
    /// What the file walk did not look at.
    pub skipped: Skipped,
    /// Backup files met and not opened (named exactly like a scheduled backup).
    pub backup_files_skipped: u64,
    /// Places the scan cannot see.
    pub not_seen: Vec<Place>,
    pub limits: Vec<String>,
}

impl ScanReport {
    /// Every match in files, names and database values. A total of zero means nothing unless
    /// [`ScanReport::complete`] is true: a place that was not looked at adds no hits.
    pub fn total_hits(&self) -> u64 {
        self.places.iter().map(PlaceCount::hits).sum::<u64>() + self.database.matches
    }

    /// True only when every root, folder, entry, file and table was looked at. Backup-named files
    /// are not counted against it: they are encrypted, so there is nothing to find in them.
    pub fn complete(&self) -> bool {
        self.skipped.is_empty()
            && self.places.iter().all(|p| p.files_unreadable == 0)
            && self.database.complete()
    }

    pub fn place(&self, place: Place) -> &PlaceCount {
        self.places
            .iter()
            .find(|c| c.place == place)
            .expect("every counted place has a row")
    }
}
