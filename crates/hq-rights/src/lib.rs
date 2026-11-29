//! Data rights for the books. This first slice is the inventory of places a copy of a customer's
//! name can be ([`PLACES`]) and a read-only [`scan`] that counts where the name appears. It changes
//! nothing: no file or database is opened for writing, and nothing here deletes, renames or
//! redacts. Reports and errors hold counts and place keys only, never a name, a path or a content.
//!
//! No model, network, agent, tool, web or relay dependency (`tests/boundary.rs`). Read
//! `docs/data-rights/README.md` for the list of places.

mod backup_name;
mod db;
mod error;
mod files;
mod needle;
mod places;
mod report;
mod roots;

pub use error::{Error, Result};
pub use needle::Needle;
pub use places::{PLACES, Place, PlaceInfo, Reach};
pub use report::{DatabaseCount, LIMITS, PlaceCount, ScanReport, Skipped};
pub use roots::Roots;

/// For `tests/backup_name.rs` only.
#[doc(hidden)]
pub fn is_backup_name_for_tests(name: &str) -> bool {
    backup_name::is_backup_name(name)
}

/// Counts where `name` appears under `roots`. Read only. Links are met and not followed, files are
/// streamed in fixed-size chunks, and a root nested in another is walked once. Anything it could not
/// look at is counted, and [`ScanReport::complete`] is false then.
pub fn scan(roots: &Roots, name: &str) -> Result<ScanReport> {
    let needle = Needle::new(name)?;
    let counted: Vec<Place> = PLACES
        .iter()
        .filter(|i| i.reach == Reach::Counted)
        .map(|i| i.place)
        .collect();
    let scanned = files::scan_files(roots, &needle, &counted);
    let database = match &roots.database {
        Some(path) => db::scan_database(path, &needle)?,
        None => DatabaseCount::default(),
    };
    Ok(ScanReport {
        places: scanned.counts.into_values().collect(),
        database,
        skipped: scanned.skipped,
        backup_files_skipped: scanned.backups_skipped,
        not_seen: PLACES
            .iter()
            .filter(|i| i.reach == Reach::NotSeen)
            .map(|i| i.place)
            .collect(),
        limits: LIMITS.iter().map(|s| (*s).to_owned()).collect(),
    })
}
