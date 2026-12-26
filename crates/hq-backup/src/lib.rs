//! Encrypted backup and restore of an HQ vault and its database.
//!
//! One file holds the vault's notes, a consistent snapshot of the database and, if asked for, the
//! config file. It is compressed and then sealed with ChaCha20-Poly1305 under a key made from a
//! passphrase (Argon2id) or read from a key file, and it lists its own contents with hashes.
//! Nothing here touches the network or runs another program, so it works the same on a server, a
//! laptop and a phone. See `docs/BACKUP.md`.
//!
//! [`mirror`] is the other kind of copy: one kept current on a standby machine, chunk by chunk.

mod archive;
mod crypto;
mod error;
mod frame_guard;
mod fsutil;
pub mod health;
mod key;
pub mod mirror;
pub mod object;
mod phrase;
#[cfg(test)]
mod phrase_tests;
mod retention;
mod snapshot;
pub mod status;

pub use archive::{
    BackupOptions, BackupReport, DB_RELATIVE, Entry, MANIFEST_FORMAT, Manifest, RestoreOptions,
    RestoreReport, create, free_bytes, restore, verify, verify_limited,
};
pub use error::{BackupError, Result};
pub use key::{Argon2Cost, Secret, read_private_file};
pub use phrase::{PHRASE_WORDS, generate_phrase};
pub use retention::{EXTENSION, file_name, is_backup_name, list, newest, prune, sweep_partials};
