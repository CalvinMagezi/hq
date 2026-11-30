//! Erasing a customer: HQ removes only what it can remove exactly, the customer records in the
//! books, and lists every other place that mentions the person so they can edit or delete it.
//! It never rewrites, renames or deletes free text, notes, other database rows, files or logs.
//!
//! `Remaining` is the normal result, not a failure: a name usually still sits in notes or chats,
//! and the report's [`Located`] says where.

use std::fmt;
use std::fs;
use std::path::Path;

use hq_books::{Books, CustomerId};

use crate::error::{Error, Result};
use crate::locate::{Located, locate};
use crate::report::ScanReport;
use crate::roots::Roots;
use crate::scan;

/// How the publisher in `hq-suite-adapter` names a record that carries a workbook target.
const SNAPSHOT_SUFFIX: &str = ".snap.json";
/// Snapshots larger than this are not parsed.
const MAX_SNAPSHOT_BYTES: u64 = 64 * 1024 * 1024;

/// How the erase ended. There is no "verified clean" outcome: HQ cannot prove a person is gone
/// everywhere (compressed files, other letter case, renamed backups, places it does not see).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The customer records are removed (or were already gone) and everything HQ can open was
    /// looked at. This is the normal result, even when nothing else mentions the person: a screen
    /// must not show it as a failure, and must not say the person is gone everywhere.
    Remaining,
    /// Something could not be looked at or read (an unreadable book line, snapshot, folder or
    /// table, no database root, or a failed second look), so nothing can be said about what remains.
    Incomplete,
}

/// What an erase did. Counts, flags and the in-memory [`Located`] list, which is sensitive. No
/// `Serialize`; `Debug` prints counts only.
pub struct EraseReport {
    /// This call removed customer records or ledger rows. False when the customer was already gone.
    pub changed_books: bool,
    pub rows_removed: usize,
    pub customers_removed: usize,
    /// Ledger or customer lines naming the id that are still there: ones too broken to place, or
    /// rows left behind a customer line someone deleted by hand. Not complete.
    pub books_unreadable_lines: usize,
    /// Exchange snapshot files swept. Erasing one customer sweeps every snapshot, so HQ forgets
    /// all published ledger workbooks, not only this customer's.
    pub snapshots_swept: usize,
    /// Published workbooks named by the snapshots, never deleted, always remaining. Each must be
    /// deleted or published again by hand. A count of 0 does not mean none exist: an earlier erase
    /// or an interrupted run may already have swept the snapshots that named them.
    pub published_workbooks: u64,
    /// Snapshots that could not be read, so their workbook is unknown.
    pub snapshots_unreadable: u64,
    /// Everything found before the removal.
    pub found_before: u64,
    /// Counts from a fresh scan after the removal; `None` when that scan failed.
    pub scan: Option<ScanReport>,
    /// Where the name still is after the removal; `None` when that look failed.
    pub after: Option<Located>,
    pub outcome: Outcome,
}

impl fmt::Debug for EraseReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EraseReport")
            .field("changed_books", &self.changed_books)
            .field("outcome", &self.outcome)
            .field("after", &self.after)
            .finish_non_exhaustive()
    }
}

/// Removes the customer from the books, then looks again.
///
/// 1. The customer must be in the books and `typed_name` must match their name there (trimmed,
///    ASCII case-insensitive), or nothing is changed. The lookup reads the `id` and `name` columns
///    only, so a hand edit on another line does not block it; a name that cannot be read refuses.
///    An id that never existed is [`Error::UnknownCustomer`].
/// 2. Locate, read the published workbook targets from the snapshots, remove the customer (the
///    snapshots go first, the customer line last), then scan and locate again.
///
/// Once the books have changed this returns a report, never an error: a failed second look is
/// [`Outcome::Incomplete`] with `scan` or `after` empty. (`Error::BooksFailed` from the removal
/// itself may leave the books partly changed: rerun.) A `roots.database` of `None` is also
/// `Incomplete`. If the customer is already gone, a call with a typed name only lists and reports;
/// ledger rows still naming the id make it `Incomplete`.
/// Run only against roots the caller owns; HQ and every other writer should be stopped.
pub fn erase_subject(roots: &Roots, id: CustomerId, typed_name: &str) -> Result<EraseReport> {
    let books = Books::new(&roots.vault);
    let listed = books
        .customer_lenient(id)
        .map_err(|_| Error::BooksUnreadable)?;
    let mut left = 0;
    let name = match &listed {
        Some(c) => {
            if !c.name.trim().eq_ignore_ascii_case(typed_name.trim()) {
                return Err(Error::NameMismatch);
            }
            c.name.clone()
        }
        None => {
            left = books
                .ledger_lines_naming(id)
                .map_err(|_| Error::BooksUnreadable)?
                .ok_or(Error::UnknownCustomer)?;
            typed_name.to_owned()
        }
    };
    // Builds the needle first, so a name that cannot be searched refuses before any change.
    crate::needle::Needle::new(&name)?;
    let before = locate(roots, &name)?;
    let (published_workbooks, snapshots_unreadable) = published_targets(&roots.vault);
    let mut removed = hq_books::Removal::default();
    if listed.is_some() {
        removed = books.remove_customer(id).map_err(|_| Error::BooksFailed)?;
    }
    let left = left + removed.unreadable;
    let scan = scan(roots, &name).ok();
    let after = locate(roots, &name).ok();
    let outcome = conclude(
        scan.as_ref(),
        after.as_ref(),
        roots.database.is_some(),
        left > 0 || snapshots_unreadable > 0,
    );
    Ok(EraseReport {
        changed_books: changed(&removed),
        rows_removed: removed.rows,
        customers_removed: removed.customers,
        books_unreadable_lines: left,
        snapshots_swept: removed.exchange_files,
        published_workbooks,
        snapshots_unreadable,
        found_before: before.total_found(),
        scan,
        after,
        outcome,
    })
}

/// What was actually removed, not what was read first.
fn changed(removed: &hq_books::Removal) -> bool {
    removed.rows > 0 || removed.customers > 0
}

fn conclude(
    scan: Option<&ScanReport>,
    after: Option<&Located>,
    has_database: bool,
    unreadable: bool,
) -> Outcome {
    match (scan, after) {
        (Some(scan), Some(after))
            if has_database && !unreadable && scan.complete() && after.looked_everywhere() =>
        {
            Outcome::Remaining
        }
        _ => Outcome::Incomplete,
    }
}

/// Distinct workbook targets named by the snapshots (`*.snap.json`; the read-back state files
/// beside them name none), and how many could not be read. A link of any name, or a linked folder, is
/// never followed and counts as unread, as does a folder that cannot be listed.
fn published_targets(vault: &Path) -> (u64, u64) {
    let mut targets = std::collections::BTreeSet::new();
    let mut unreadable = 0;
    let root = vault.join(hq_books::EXCHANGE_REL);
    if fs::symlink_metadata(&root).is_ok_and(|m| m.file_type().is_symlink()) {
        return (0, 1);
    }
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                unreadable += u64::from(e.kind() != std::io::ErrorKind::NotFound);
                continue;
            }
        };
        for entry in entries {
            let Ok(entry) = entry else {
                unreadable += 1;
                continue;
            };
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                unreadable += 1;
                continue;
            };
            if meta.file_type().is_symlink() {
                unreadable += 1;
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if !entry
                .file_name()
                .to_string_lossy()
                .ends_with(SNAPSHOT_SUFFIX)
            {
                continue;
            }
            match meta.is_file().then(|| read_target(&path, meta.len())) {
                Some(Some(t)) => {
                    targets.insert(t);
                }
                _ => unreadable += 1,
            }
        }
    }
    (targets.len() as u64, unreadable)
}

fn read_target(path: &Path, len: u64) -> Option<String> {
    if len > MAX_SNAPSHOT_BYTES {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    value.get("target")?.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_second_look_is_incomplete_not_an_error() {
        assert_eq!(conclude(None, None, true, false), Outcome::Incomplete);
    }

    #[test]
    fn changed_follows_what_was_removed() {
        let mut r = hq_books::Removal::default();
        assert!(!changed(&r));
        r.customers = 1;
        assert!(changed(&r));
        r.customers = 0;
        r.rows = 2;
        assert!(changed(&r));
    }
}
