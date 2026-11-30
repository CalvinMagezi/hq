//! Publishes the books ledger as a workbook a person can open and edit. Publish only: reading the
//! file back and applying edits come later, and nothing calls this yet.
//!
//! What a publish guarantees. A file HQ did not publish is never replaced: a file is replaced only
//! when it carries HQ's marker, a snapshot is on record for that marker, and the snapshot names this
//! very path (a copy of a published file elsewhere is not replaced). A new file is created
//! exclusively, so a file that appears at the path meanwhile is kept and the publish reports
//! `Changed`. An existing file is compared (same file, size and time) right before it is swapped; a
//! save landing in the few microseconds between that check and the rename is not detected
//! (`docs/techdebt/exchange-publish-race.md`). The snapshot is staged first and renamed into place
//! only after the workbook swap succeeded, so a refused or failed publish leaves the old snapshot
//! as it was and no snapshot behind. A crash between the two renames leaves a snapshot whose
//! `workbook_sha256` does not match the file, which a reader can see. The books write lock is held
//! from reading the rows to the last rename, so a customer removal cannot interleave.
//! Callers must restrict `target` (for example to the vault or a configured exchange folder): outside
//! the vault only the checks above apply.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use hq_books::{Books, Currency, EXCHANGE_REL, money::format_minor};
use hq_suite_exchange::{
    ColumnSpec, ExchangeRow, ExchangeSpec, Marker, Owner, Snapshot, layout_sha256, recognise,
    snapshot_of, write_exchange,
};
use hq_suite_store::{SuitePaths, fsx};

const SHEET: &str = "Ledger";
pub(crate) const SNAP_DIR: &str = EXCHANGE_REL;
const MAX_EXISTING: u64 = 16 * 1024 * 1024;

pub(crate) static LOCK: Mutex<()> = Mutex::new(());

/// Why a publish was refused. Fixed wording: no paths and no names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishError {
    /// The target folder is missing, inside a private part of the vault, or not usable.
    BadTarget,
    /// Something is already at the target that HQ did not publish (or is not a plain file).
    WontOverwrite,
    /// The target carries HQ's marker but was published to a different path (a copy).
    OtherFile,
    /// HQ has no record of publishing the file at the target (its snapshot is gone or unreadable).
    NoRecord,
    /// The target changed while publishing.
    Changed,
    /// The ledger could not be read or the workbook could not be built.
    Build,
    /// A file could not be written.
    Io,
}

impl std::fmt::Display for PublishError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BadTarget => "The folder for the workbook cannot be used.",
            Self::WontOverwrite => {
                "A file is already there that HQ did not publish. Nothing was changed."
            }
            Self::OtherFile => {
                "That file was published to a different place, so it is a copy. Nothing was changed."
            }
            Self::NoRecord => {
                "HQ has no record of publishing that file. Nothing was changed."
            }
            Self::Changed => "The file changed while publishing. Nothing was changed.",
            Self::Build => "The ledger could not be turned into a workbook.",
            Self::Io => "The workbook could not be written.",
        })
    }
}

impl std::error::Error for PublishError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishReport {
    pub file_id: String,
    pub rows: usize,
    pub bytes: usize,
}

/// The text of one ledger row's cells, in the column order of [`books_spec`]. Also what a row
/// would be published as now, which apply compares with what was published.
pub(crate) fn row_cells(
    r: &hq_books::Row,
    names: &HashMap<u64, String>,
    digits: u8,
) -> Vec<String> {
    vec![
        r.status.as_str().into(),
        r.kind.as_str().into(),
        names
            .get(&r.customer.0)
            .cloned()
            .unwrap_or_else(|| r.customer.0.to_string()),
        r.date.format("%Y-%m-%d").to_string(),
        r.source.clone(),
        r.against.map(|a| a.0.to_string()).unwrap_or_default(),
        r.corrects.map(|a| a.0.to_string()).unwrap_or_default(),
        if r.unsure { "unsure" } else { "ok" }.into(),
        format_minor(r.amount, digits),
    ]
}

/// The ledger as an exchange sheet. HQ owns what the books rules decide; the person edits who,
/// when and how much.
pub fn books_spec(books: &Books, currency: &Currency) -> Result<ExchangeSpec, PublishError> {
    let names: HashMap<u64, String> = books
        .customers()
        .map_err(|_| PublishError::Build)?
        .into_iter()
        .map(|c| (c.id.0, c.name))
        .collect();
    let col = |header: &str, ty: &str, owner| ColumnSpec {
        header: header.into(),
        ty: ty.into(),
        owner,
    };
    let columns = vec![
        col("status", "text", Owner::Hq),
        col("kind", "text", Owner::Hq),
        col("customer", "text", Owner::Person),
        col("date", "date", Owner::Person),
        col("source", "text", Owner::Hq),
        col("against", "text", Owner::Hq),
        col("corrects", "text", Owner::Hq),
        col("review", "text", Owner::Hq),
        col("amount", currency.code(), Owner::Person),
    ];
    let digits = currency.digits();
    let rows = books
        .rows()
        .map_err(|_| PublishError::Build)?
        .into_iter()
        .map(|r| ExchangeRow {
            id: r.id.0.to_string(),
            cells: row_cells(&r, &names, digits),
        })
        .collect();
    Ok(ExchangeSpec {
        sheet: SHEET.into(),
        columns,
        rows,
    })
}

#[cfg(unix)]
fn same_inode(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}
#[cfg(not(unix))]
fn same_inode(_: &fs::Metadata, _: &fs::Metadata) -> bool {
    true
}

fn unchanged(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    same_inode(a, b) && a.len() == b.len() && a.modified().ok() == b.modified().ok()
}

/// Opens without following a link and without waiting on a pipe, so a file swapped for a link or a
/// FIFO after the first look cannot redirect the read or block it.
fn open_plain(target: &Path) -> std::io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    o.open(target)
}

/// Reads the existing target if it is a plain file we can trust, never following a link.
fn read_existing(target: &Path) -> Result<Option<(Vec<u8>, fs::Metadata)>, PublishError> {
    let before = match fs::symlink_metadata(target) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(PublishError::BadTarget),
    };
    if !before.file_type().is_file() || before.len() == 0 || before.len() > MAX_EXISTING {
        return Err(PublishError::WontOverwrite);
    }
    let mut f = open_plain(target).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => PublishError::Io,
        _ => PublishError::Changed,
    })?;
    let opened = f.metadata().map_err(|_| PublishError::Io)?;
    if !opened.file_type().is_file() || !same_inode(&before, &opened) {
        return Err(PublishError::Changed);
    }
    let mut bytes = Vec::new();
    f.by_ref()
        .take(MAX_EXISTING + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| PublishError::Io)?;
    if bytes.len() as u64 > MAX_EXISTING {
        return Err(PublishError::WontOverwrite);
    }
    Ok(Some((bytes, before)))
}

/// The snapshot folder, made if missing and always `0700`, even when it already existed wider.
pub(crate) fn private_dir(path: &Path) -> Result<(), PublishError> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(PublishError::Io);
    }
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(path).map_err(|_| PublishError::Io)?;
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .map_err(|_| PublishError::Io)?;
    Ok(())
}

/// Writes a new private file (`0600`, forced) next to where it will be renamed to. A stale one from
/// a crash is removed first, so its mode and content never carry over.
pub(crate) fn stage_private(path: &Path, bytes: &[u8]) -> Result<(), PublishError> {
    use std::io::Write;
    let _ = fs::remove_file(path);
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(path).map_err(|_| PublishError::Io)?;
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
        .map_err(|_| PublishError::Io)?;
    f.write_all(bytes).map_err(|_| PublishError::Io)?;
    f.sync_all().map_err(|_| PublishError::Io)
}

/// The folder for `target`, canonical, and refused when it is a private part of the vault. A vault
/// that cannot be resolved refuses too: the check never fails open.
fn checked_parent(paths: &SuitePaths, target: &Path) -> Result<PathBuf, PublishError> {
    let name = target.file_name().ok_or(PublishError::BadTarget)?;
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty());
    let parent =
        fs::canonicalize(parent.unwrap_or(Path::new("."))).map_err(|_| PublishError::BadTarget)?;
    let vault = fs::canonicalize(paths.vault()).map_err(|_| PublishError::BadTarget)?;
    if parent.starts_with(&vault)
        && !hq_convert::vault_guard::readable_in_vault(&vault, &parent.join(name))
    {
        return Err(PublishError::BadTarget);
    }
    Ok(parent.join(name))
}

/// A fresh random id for one publish: a publish is single use, so even unchanged rows get a new one.
fn new_publish_id() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

/// Writes the ledger to `target` as a workbook. See the module notes for what is guaranteed.
pub fn publish(
    paths: &SuitePaths,
    books: &Books,
    currency: &Currency,
    target: &Path,
    new_file_id: impl FnOnce() -> String,
) -> Result<PublishReport, PublishError> {
    publish_with_hook(paths, books, currency, target, new_file_id, || {})
}

/// [`publish`] with a call made after the workbook is built and before it is swapped in. Tests use
/// it to change the target at the one moment that matters; nothing else should.
#[doc(hidden)]
pub fn publish_with_hook(
    paths: &SuitePaths,
    books: &Books,
    currency: &Currency,
    target: &Path,
    new_file_id: impl FnOnce() -> String,
    before_swap: impl FnOnce(),
) -> Result<PublishReport, PublishError> {
    let _guard = LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let target = checked_parent(paths, target)?;
    let snap_dir = paths.resolve(SNAP_DIR).map_err(|_| PublishError::Io)?;
    books
        .with_write_lock(|| {
            publish_locked(
                books,
                currency,
                &target,
                &snap_dir,
                new_file_id,
                before_swap,
            )
        })
        .map_err(|_| PublishError::Io)?
}

fn publish_locked(
    books: &Books,
    currency: &Currency,
    target: &Path,
    snap_dir: &Path,
    new_file_id: impl FnOnce() -> String,
    before_swap: impl FnOnce(),
) -> Result<PublishReport, PublishError> {
    let target_text = target.to_string_lossy().into_owned();
    let existing = read_existing(target)?;
    let file_id = match &existing {
        None => new_file_id(),
        Some((bytes, _)) => {
            let m = recognise(bytes, None).map_err(|_| PublishError::WontOverwrite)?;
            let recorded = fs::read(snap_dir.join(format!("{}.snap.json", m.file_id)))
                .ok()
                .and_then(|b| Snapshot::from_json(&b).ok())
                .ok_or(PublishError::NoRecord)?;
            if recorded.marker.file_id != m.file_id {
                return Err(PublishError::NoRecord);
            }
            if recorded.target != target_text {
                return Err(PublishError::OtherFile);
            }
            m.file_id
        }
    };

    let spec = books_spec(books, currency)?;
    let marker = Marker {
        file_id: file_id.clone(),
        layout_sha256: layout_sha256(&spec.columns),
    };
    let (bytes, _) =
        write_exchange(&spec, &marker, &new_publish_id()).map_err(|_| PublishError::Build)?;
    let mut snap = snapshot_of(&bytes, &spec.columns).map_err(|_| PublishError::Build)?;
    snap.target = target_text;

    private_dir(snap_dir)?;
    let live = snap_dir.join(format!("{file_id}.snap.json"));
    let staged = snap_dir.join(format!("{file_id}.next.snap.json"));
    stage_private(&staged, &snap.to_json()).inspect_err(|_| {
        let _ = fs::remove_file(&staged);
    })?;
    let swapped = swap_workbook(
        target,
        &bytes,
        existing.as_ref().map(|(_, m)| m),
        before_swap,
    )
    .and_then(|()| {
        fs::rename(&staged, &live).map_err(|_| {
            // A new file with no record could never be published over again, so it goes too.
            if existing.is_none() {
                let _ = fs::remove_file(target);
            }
            PublishError::Io
        })
    });
    if swapped.is_err() {
        let _ = fs::remove_file(&staged);
    }
    swapped?;
    // A new publish starts a new run: the old state (even an unreadable one) must not outlive it.
    let _ = fs::remove_file(snap_dir.join(format!("{file_id}.state.json")));
    Ok(PublishReport {
        file_id,
        rows: spec.rows.len(),
        bytes: bytes.len(),
    })
}

/// Puts the workbook at `target`: exclusively when nothing was there, after a recheck when
/// something was.
fn swap_workbook(
    target: &Path,
    bytes: &[u8],
    before: Option<&fs::Metadata>,
    before_swap: impl FnOnce(),
) -> Result<(), PublishError> {
    before_swap();
    match before {
        None => match fsx::write_new(target, bytes) {
            Ok(true) => Ok(()),
            Ok(false) => Err(PublishError::Changed),
            Err(_) => Err(PublishError::Io),
        },
        Some(before) => {
            match fs::symlink_metadata(target) {
                Ok(now) if unchanged(before, &now) => {}
                _ => return Err(PublishError::Changed),
            }
            fsx::atomic_write(target, bytes).map_err(|_| PublishError::Io)
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_new_workbook_whose_record_cannot_be_saved_is_removed() {
        let d = tempfile::tempdir().unwrap();
        let books = Books::new(d.path());
        books.init(&Currency::default()).unwrap();
        let id = "0123456789abcdef0123456789abcdef";
        let snap_dir = d.path().join("snaps");
        // A non-empty folder where the record belongs makes the final rename fail.
        fs::create_dir_all(snap_dir.join(format!("{id}.snap.json/taken"))).unwrap();
        let target = d.path().join("out.xlsx");
        let result = publish_locked(
            &books,
            &Currency::default(),
            &target,
            &snap_dir,
            || id.to_string(),
            || {},
        );
        assert!(matches!(result, Err(PublishError::Io)));
        assert!(!target.exists());
        assert!(!snap_dir.join(format!("{id}.next.snap.json")).exists());
    }

    #[test]
    fn open_plain_never_follows_a_link_or_waits_on_a_pipe() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        fs::write(&real, b"x").unwrap();
        let link = d.path().join("link");
        symlink(&real, &link).unwrap();
        assert!(open_plain(&link).is_err(), "a link is not followed");

        let fifo = d.path().join("fifo");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let f = open_plain(&fifo).expect("a pipe opens without blocking");
        assert!(!f.metadata().unwrap().file_type().is_file());
        let through = d.path().join("through");
        symlink(&fifo, &through).unwrap();
        assert!(open_plain(&through).is_err());
    }
}
