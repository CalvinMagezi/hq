//! Every place a copy of a customer's name can be. `docs/data-rights/README.md` lists the same
//! keys; `tests/places.rs` fails when the two drift.

use serde::Serialize;

macro_rules! places {
    ($($variant:ident),+ $(,)?) => {
        /// One place a copy can be. The key is stable: documents and screens refer to it.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Place {
            $($variant),+
        }

        impl Place {
            /// Every variant, built from the same list as the enum so none can be left out.
            pub const ALL: &'static [Place] = &[$(Place::$variant),+];
        }
    };
}

places! {
    Database,
    SearchState,
    EmbeddingDbs,
    BooksLedger,
    BooksTemp,
    BooksExchange,
    BooksOriginals,
    Notes,
    BrandKits,
    Threads,
    SystemNotes,
    Graph,
    Archive,
    Trash,
    Spill,
    Mailboxes,
    Exports,
    Media,
    Suite,
    VaultOther,
    ServiceLogs,
    HomeLogs,
    HomeRun,
    HomeOther,
    Backups,
    BackupKeys,
    UpdateSnapshots,
    SuiteCopies,
    PairedMachines,
    PhoneFiles,
    PhoneStorage,
    BrowserCaches,
    ModelProviders,
    OtherTools,
    SyncTools,
    DiskRemnants,
    PushServices,
    TempFolders,
    OsCopies,
    OtherSpellings,
}

/// Whether the scan can count a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// The scan reads it and counts the name.
    Counted,
    /// The scan cannot see it. `reach` says why and what the owner can do.
    NotSeen,
}

/// What one place is, in words a person can read.
#[derive(Debug, Clone, Copy)]
pub struct PlaceInfo {
    pub place: Place,
    pub key: &'static str,
    pub title: &'static str,
    pub reach: Reach,
    /// One sentence: what it holds and what the scan does or cannot do about it.
    pub words: &'static str,
}

const fn p(
    place: Place,
    key: &'static str,
    title: &'static str,
    reach: Reach,
    words: &'static str,
) -> PlaceInfo {
    PlaceInfo {
        place,
        key,
        title,
        reach,
        words,
    }
}

use Reach::{Counted, NotSeen};

/// The inventory, one row per [`Place`], in the order the variants are declared. A missing, extra
/// or misplaced row does not compile (the `const` check below).
pub const PLACES: &[PlaceInfo] = &[
    p(
        Place::Database,
        "database",
        "The database",
        Counted,
        "Every text column of every table in vault.db, search indexes included, and the raw bytes of the database file, its -wal and its -shm.",
    ),
    p(
        Place::SearchState,
        "search_state",
        "Web search state",
        Counted,
        "The search_state.db file in the HQ home folder, read as bytes. A hit is reported as a binary file.",
    ),
    p(
        Place::EmbeddingDbs,
        "embedding_dbs",
        "Embedding files",
        Counted,
        "Files under the vault's _embeddings folder, read as bytes. A hit is reported as a binary file.",
    ),
    p(
        Place::BooksLedger,
        "books_ledger",
        "The books",
        Counted,
        "The customers and ledger notes under _data/books, including prose typed into them.",
    ),
    p(
        Place::BooksTemp,
        "books_temp",
        "Books lock and temporary files",
        Counted,
        "The books lock file and any half-written temporary copy of a note left by a crash.",
    ),
    p(
        Place::BooksExchange,
        "books_exchange",
        "Published workbooks and their snapshots",
        Counted,
        "Snapshots under _data/books/exchange, and workbooks published into the vault. A workbook is a zip file: its name is checked and its bytes are searched, but a name inside its compressed cells is not found.",
    ),
    p(
        Place::BooksOriginals,
        "books_originals",
        "Original documents",
        Counted,
        "Files kept per customer under _data/books/originals. Every file is searched as bytes; a name inside a compressed or image file, such as a PDF, is not found.",
    ),
    p(
        Place::Notes,
        "notes",
        "Notes",
        Counted,
        "Everything under Notebooks, file and folder names included, insight notes too.",
    ),
    p(
        Place::BrandKits,
        "brand_kits",
        "Brand folders",
        Counted,
        "Notebooks/Projects/<project>/Branding, where letterheads and brand settings live.",
    ),
    p(
        Place::Threads,
        "threads",
        "Chat transcripts",
        Counted,
        "The _threads folder, active and archived, which is never trimmed.",
    ),
    p(
        Place::SystemNotes,
        "system_notes",
        "System notes",
        Counted,
        "The _system folder: memory summary, user model, notification and decision logs, pending email.",
    ),
    p(
        Place::Graph,
        "graph",
        "Concept pages",
        Counted,
        "The _graph folder and its archive, which is never pruned.",
    ),
    p(
        Place::Archive,
        "archive",
        "Archive",
        Counted,
        "The _archive folder: imported originals and archived memories.",
    ),
    p(
        Place::Trash,
        "trash",
        "Trash",
        Counted,
        "The _trash folder, kept for 30 days.",
    ),
    p(
        Place::Spill,
        "spill",
        "Spilled tool output",
        Counted,
        "Full tool outputs under _data/spill, kept for 7 days.",
    ),
    p(
        Place::Mailboxes,
        "mailboxes",
        "Mailboxes and events",
        Counted,
        "The _mailboxes and _events folders.",
    ),
    p(
        Place::Exports,
        "exports",
        "Exports and outputs",
        Counted,
        "The Exports folder and _system/outputs. Every file is searched as bytes; a name inside a compressed or image file, such as a PDF, is not found.",
    ),
    p(
        Place::Media,
        "media",
        "Uploads and media",
        Counted,
        "The _media folder: chat uploads and chat-app media. Every file is searched as bytes and its name is checked; a name inside a compressed or image file is not found.",
    ),
    p(
        Place::Suite,
        "suite",
        "Suite storage",
        Counted,
        "_data/suite and _media/cas. Every file is searched as bytes; a name inside compressed content is not found.",
    ),
    p(
        Place::VaultOther,
        "vault_other",
        "Anything else in the vault",
        Counted,
        "Every other file and folder under the vault root.",
    ),
    p(
        Place::ServiceLogs,
        "service_logs",
        "Service logs",
        Counted,
        "The log folders the caller names (the agent, host and bridge logs). Raw chat text can appear in them.",
    ),
    p(
        Place::HomeLogs,
        "home_logs",
        "HQ home logs",
        Counted,
        "The logs folder under the HQ home folder, such as the web log.",
    ),
    p(
        Place::HomeRun,
        "home_run",
        "HQ home run state",
        Counted,
        "The run folder under the HQ home folder, such as the host session file.",
    ),
    p(
        Place::HomeOther,
        "home_other",
        "Anything else in the HQ home folder",
        Counted,
        "Configuration and other files in the HQ home folder.",
    ),
    p(
        Place::Backups,
        "backups",
        "Backups",
        NotSeen,
        "Backup files are encrypted. A file named exactly like a scheduled backup is not opened by the scan; a renamed or copied backup is read as bytes and shows nothing. Older backups keep a copy until newer ones replace them.",
    ),
    p(
        Place::BackupKeys,
        "backup_keys",
        "Backup key files",
        NotSeen,
        "A key file made from a backup phrase holds a derived key, not the words or any name. It cannot show a name and is not read for one.",
    ),
    p(
        Place::UpdateSnapshots,
        "update_snapshots",
        "Update snapshots",
        NotSeen,
        "A copy of the database taken before an update or a restore lives outside the folders the scan is given.",
    ),
    p(
        Place::SuiteCopies,
        "suite_copies",
        "Suite cold storage and peer copies",
        NotSeen,
        "Copies the Suite sends to a cold-storage folder or a peer are outside the folders the scan is given.",
    ),
    p(
        Place::PairedMachines,
        "paired_machines",
        "Paired machines and phone exports",
        NotSeen,
        "Another machine, a phone export or a safe-mode zip holds its own copy. HQ cannot reach it.",
    ),
    p(
        Place::PhoneFiles,
        "phone_files",
        "Phone capture files",
        NotSeen,
        "The phone app keeps sent.json and outbox.json in its own storage, outside this machine. The scan cannot reach them.",
    ),
    p(
        Place::PhoneStorage,
        "phone_storage",
        "Other phone app storage",
        NotSeen,
        "Saved copies, drafts and exported notes on a phone are outside this machine.",
    ),
    p(
        Place::BrowserCaches,
        "browser_caches",
        "Browser caches",
        NotSeen,
        "Each browser that opened the web app keeps its own offline cache. The scan cannot see a browser.",
    ),
    p(
        Place::ModelProviders,
        "model_providers",
        "Model providers, chat apps and email",
        NotSeen,
        "What was sent to a model provider, a chat app or an email service stays with them.",
    ),
    p(
        Place::OtherTools,
        "other_tools",
        "Other tools' own stores",
        NotSeen,
        "Other coding tools keep their own transcripts and databases. They are not HQ's and are not given to the scan.",
    ),
    p(
        Place::SyncTools,
        "sync_tools",
        "Sync tools",
        NotSeen,
        "A sync tool pointed at the vault copies everything, including the private _data folder. HQ has no sync of its own and cannot see that tool's copies.",
    ),
    p(
        Place::DiskRemnants,
        "disk_remnants",
        "Disk blocks and swap",
        NotSeen,
        "Freed disk blocks and swap can keep old bytes. Full-disk encryption is the answer.",
    ),
    p(
        Place::PushServices,
        "push_services",
        "Push services",
        NotSeen,
        "A notification payload queued for the owner's phone or browser goes through the push service of the platform vendor, which HQ cannot see into or clear.",
    ),
    p(
        Place::TempFolders,
        "temp_folders",
        "System temporary folders",
        NotSeen,
        "Tools run by an agent can leave scratch files in the system temporary folder, which is outside every folder the scan is given.",
    ),
    p(
        Place::OsCopies,
        "os_copies",
        "Copies kept by the operating system",
        NotSeen,
        "Search indexes and previews, the system trash, snapshot and backup history, shell history, and the git history of a vault kept in git hold their own copies, which the scan cannot see or clear.",
    ),
    p(
        Place::OtherSpellings,
        "other_spellings",
        "Other spellings",
        NotSeen,
        "Only the name given is searched, ASCII case-insensitive, as typed and in its JSON, URL and slug spellings (and UTF-16 in files). A nickname, a typo, a differently composed accent (NFC against NFD), a wrapped line or a non-ASCII case variant is not found.",
    ),
];

const _: () = {
    assert!(PLACES.len() == Place::ALL.len());
    let mut i = 0;
    while i < PLACES.len() {
        assert!(PLACES[i].place as usize == i);
        i += 1;
    }
};

impl Place {
    /// The row that describes this place.
    pub fn info(self) -> &'static PlaceInfo {
        &PLACES[self as usize]
    }

    pub fn key(self) -> &'static str {
        self.info().key
    }
}
