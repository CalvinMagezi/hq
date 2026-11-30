//! Reads a returned workbook against the snapshot of its publish and turns the person's edits into
//! ledger drafts. Nothing calls this yet: no command, tool or daemon task reaches it.
//!
//! What an apply guarantees:
//! - A confirmed row is never edited or removed, nothing is confirmed, and no customer is guessed:
//!   a typed name must equal exactly one customer's name. Formula text from the file never reaches
//!   the ledger. A formula in the customer, amount or date column holds the change, since its
//!   cached value is whatever the program that wrote the file left there.
//! - A publish is used once. Every publish has its own random id. Before the first row is written
//!   the id and the file's hash are recorded in the book's state file. The same bytes may resume an
//!   unfinished run; any other file carrying a used id (a re-saved copy, a second person's copy) is
//!   refused (`Unfinished` while a run is interrupted, `PublishUsed` after one finished), and the
//!   person publishes again. Once a run finishes, the same bytes give `AlreadyApplied`. A run with
//!   nothing to add or edit records nothing and uses nothing up. The state is a file per workbook
//!   that `publish` removes when it writes a new snapshot; an unreadable state refuses the current
//!   file (`Io`) until then. The hash is of the exact bytes, so a cloud client that rewrites the
//!   same file after a crash makes it a different file.
//! - Each row an apply adds carries the source tag `xl:<16 hex of the file's sha256>:<n>`, with
//!   `n` the change's place in the read, and is added by its own all-or-nothing write. After a crash
//!   the same file resumes: a row whose tag is already in the ledger is skipped, the rest are
//!   added, and draft edits (which set values) are repeated harmlessly.
//! - A row is applied only when the ledger's row is still, whole, what was published. If any change
//!   on a row is held, or a cell HQ owns moved on it, every change on that row is held and the row
//!   is reported once. A file in which, in the customer, date or amount column, two or more changed
//!   rows took what another changed row had published (a sort of one column) is blocked. An amount
//!   edit on an original with any correction, draft or confirmed, is held.
//! - Only the ledger's rule rejections count as `refused`. Any other error (an unreadable note, a
//!   full ledger, a failed disk write) stops the run, leaves it resumable and records nothing as
//!   finished.
//! - The plan is made inside `apply`, under the lock `publish` uses, from the live ledger and the
//!   live snapshot, so a plan cannot be stale or hand built. Not covered: the owner changing a
//!   draft in HQ in the instant between that read and its write, and two processes applying at the
//!   same moment (`docs/techdebt/exchange-apply-cross-process.md`). After a crash, a correction
//!   draft the owner then deleted is added again on resume: its tag is gone with its row.
//!
//! A new row is always a draft of kind `agreed`; a payment is entered in HQ, not here (filling the
//! `kind` cell holds the row). Errors, `Debug` output and reports carry counts and ids, never a
//! name, cell text or amount. The `NewRow` and `DraftPatch` values behind `new_rows()` and
//! `draft_edits()` are `hq-books` types whose own `Debug` shows amounts: do not print those.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use chrono::NaiveDate;
use hq_books::money::{MAX_MINOR, parse_minor};
use hq_books::{
    Books, Currency, Customer, CustomerId, DraftPatch, Kind, NewRow, Row, RowId, Status,
};
use hq_suite_exchange::{
    Change, ColumnSpec, Owner, ReadBack, ReadError, SnapCell, SnapRow, Snapshot, read_back,
    recognise, sha256_hex,
};
use hq_suite_store::SuitePaths;

use crate::exchange::{LOCK, SNAP_DIR, private_dir, row_cells, stage_private};

/// Why a returned file could not be read or applied. Fixed wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnError {
    Read(ReadError),
    /// HQ has no snapshot for this workbook (it came from another book or the record is gone).
    NoRecord,
    /// This very file was applied before.
    AlreadyApplied,
    /// Another copy of this publish was already applied. A publish is used once; publish again
    /// to get a new file.
    PublishUsed,
    /// A run of this publish was interrupted and only the file it started with can finish it.
    Unfinished,
    /// The file has changes that make applying any of it unsafe (copied rows, a sorted column,
    /// or too many changes).
    Blocked,
    /// The ledger is not set up or could not be read.
    Books,
    Io,
}

impl std::fmt::Display for ReturnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(e) => e.fmt(f),
            Self::NoRecord => f.write_str("HQ has no record of publishing this workbook."),
            Self::AlreadyApplied => f.write_str("This file was already applied."),
            Self::PublishUsed => f.write_str(
                "Another copy of this workbook was already applied. Publish again to get a new one.",
            ),
            Self::Unfinished => f.write_str(
                "An apply of this workbook was interrupted. Apply the first file you used to finish it, or publish again.",
            ),
            Self::Blocked => f.write_str(
                "This file has copied rows, a sorted column or too many changes to apply. Nothing was changed.",
            ),
            Self::Books => f.write_str("The ledger could not be read."),
            Self::Io => f.write_str("The changes could not be saved."),
        }
    }
}

impl std::error::Error for ReturnError {}

impl From<ReadError> for ReturnError {
    fn from(e: ReadError) -> Self {
        Self::Read(e)
    }
}

/// A returned file, read against its snapshot. Only `read_returned` makes one, so a caller cannot
/// hand `apply` changes the file never had.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Returned {
    pub(crate) file_id: String,
    /// SHA-256 (hex) of the returned file's bytes.
    pub(crate) file_sha256: String,
    pub(crate) read: ReadBack,
    /// What was published, row by row, so a row can be compared whole with the ledger's now.
    pub(crate) snapshot: Snapshot,
}

impl Returned {
    pub fn file_id(&self) -> &str {
        &self.file_id
    }
    pub fn file_sha256(&self) -> &str {
        &self.file_sha256
    }
    pub fn publish_id(&self) -> &str {
        &self.read.publish_id
    }
}

impl std::fmt::Debug for Returned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Returned")
            .field("file_id", &self.file_id)
            .field("read", &self.read)
            .finish_non_exhaustive()
    }
}

/// Reads a returned workbook. The snapshot is found by the file's own marker, so a file from
/// another book has no record here and is refused.
pub fn read_returned(paths: &SuitePaths, bytes: &[u8]) -> Result<Returned, ReturnError> {
    let marker = recognise(bytes, None)?;
    let snap = load_snapshot(paths, &marker.file_id)?;
    let read = read_back(bytes, &snap)?;
    Ok(Returned {
        file_id: marker.file_id,
        file_sha256: sha256_hex(bytes),
        read,
        snapshot: snap,
    })
}

fn load_snapshot(paths: &SuitePaths, file_id: &str) -> Result<Snapshot, ReturnError> {
    let dir = paths.resolve(SNAP_DIR).map_err(|_| ReturnError::Io)?;
    let recorded =
        fs::read(dir.join(format!("{file_id}.snap.json"))).map_err(|_| ReturnError::NoRecord)?;
    Snapshot::from_json(&recorded).map_err(|_| ReturnError::NoRecord)
}

/// Why a change was not turned into ledger work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Removed rows, unknown ids, copied rows and edits to HQ's columns are only listed.
    NeverApplied,
    /// The row is not in the ledger any more.
    NoSuchRow,
    /// The ledger's row is not what was published (it changed since).
    Stale,
    /// The column is not one HQ applies.
    Column,
    /// A formula that is unsafe or shared, so only the person can say what it means.
    Formula,
    /// The amount is empty, not a number, not positive, or out of range.
    Amount,
    Date,
    /// The name matches no customer or more than one.
    Customer,
    /// A confirmed row's date or customer: the ledger has no correction for it.
    ConfirmedField,
    /// A correction row is not corrected again.
    CorrectionRow,
    /// A cell HQ owns is filled on a new row.
    HqCellFilled,
    /// An original with a correction, draft or confirmed: its amount column is not the effective
    /// amount.
    HasCorrections,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Held {
    pub change: Change,
    pub reason: Reason,
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Held")
            .field("change", &self.change)
            .field("reason", &self.reason)
            .finish()
    }
}

/// What applying a returned file would do. New rows are drafts (new entries and corrections of
/// confirmed amounts); `draft_edits` change drafts only. Only `plan_apply` makes one.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApplyPlan {
    pub(crate) file_id: String,
    pub(crate) file_sha256: String,
    pub(crate) new_rows: Vec<NewRow>,
    pub(crate) draft_edits: Vec<(RowId, DraftPatch)>,
    pub(crate) held: Vec<Held>,
    /// The file has copied rows, a sorted column or was cut at the change cap: nothing is applied.
    pub(crate) blocked: bool,
}

impl ApplyPlan {
    pub fn new_rows(&self) -> &[NewRow] {
        &self.new_rows
    }
    pub fn draft_edits(&self) -> &[(RowId, DraftPatch)] {
        &self.draft_edits
    }
    pub fn held(&self) -> &[Held] {
        &self.held
    }
    pub fn blocked(&self) -> bool {
        self.blocked
    }
}

impl std::fmt::Debug for ApplyPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApplyPlan")
            .field("new_rows", &self.new_rows.len())
            .field("draft_edits", &self.draft_edits.len())
            .field("held", &self.held.len())
            .field("blocked", &self.blocked)
            .finish_non_exhaustive()
    }
}

fn tag_prefix(sha: &str) -> String {
    format!("xl:{}:", sha.get(..16).unwrap_or(sha))
}

struct Ctx<'a> {
    rows: &'a [Row],
    customers: &'a [Customer],
    names: HashMap<u64, String>,
    digits: u8,
    cols: HashMap<&'a str, usize>,
    columns: &'a [ColumnSpec],
    published: HashMap<&'a str, &'a SnapRow>,
    /// Source tag prefix of this file's own rows.
    prefix: String,
}

impl Ctx<'_> {
    fn customer_named(&self, name: &str) -> Option<CustomerId> {
        let name = name.trim();
        let mut it = self.customers.iter().filter(|c| c.name == name);
        match (it.next(), it.next()) {
            (Some(c), None) if !name.is_empty() => Some(c.id),
            _ => None,
        }
    }

    /// Whether the ledger's row differs, in any column, from what was published.
    fn stale(&self, row: &Row) -> bool {
        let Some(snap) = self.published.get(row.id.0.to_string().as_str()) else {
            return true;
        };
        let live = row_cells(row, &self.names, self.digits);
        snap.cells.len() != live.len()
            || self
                .columns
                .iter()
                .zip(snap.cells.iter().zip(&live))
                .any(|(col, (was, now))| !self.same_text(&col.header, &was.value, now))
    }

    fn same_text(&self, header: &str, was: &str, now: &str) -> bool {
        match header {
            "amount" => {
                let (a, b) = (amount_of(was, self.digits), amount_of(now, self.digits));
                a.is_some() && a == b
            }
            "date" => {
                let (a, b) = (date_of(was), date_of(now));
                a.is_some() && a == b
            }
            _ => was == now,
        }
    }

    /// Any correction of this row, draft or confirmed (a discarded one is no row), other than one
    /// this same file added before an interruption.
    fn has_corrections(&self, id: RowId) -> bool {
        self.rows
            .iter()
            .any(|r| r.corrects == Some(id) && !r.source.starts_with(&self.prefix))
    }
}

fn amount_of(text: &str, digits: u8) -> Option<i64> {
    let v = parse_minor(text, digits).ok()?;
    (v.unsigned_abs() <= MAX_MINOR.unsigned_abs()).then_some(v)
}

fn date_of(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()
}

/// A cell whose customer, number or date must be what the person typed, never a formula's cached
/// result.
fn literal(c: &SnapCell) -> Option<&str> {
    c.formula.is_none().then_some(c.value.as_str())
}

/// A cell's value as the ledger would read it, so `1,500` and `1500` are one value.
fn normal(header: &str, text: &str, digits: u8) -> String {
    let parsed = match header {
        "amount" => amount_of(text, digits).map(|v| v.to_string()),
        "date" => date_of(text).map(|d| d.to_string()),
        _ => None,
    };
    parsed.unwrap_or_else(|| text.trim().to_string())
}

/// A sort of one column: in customer, date or amount, two or more of the rows whose value changed
/// took on what another changed row had published. Each column is judged on its changed rows
/// alone, so an extra edit in the same column does not hide a sort.
fn column_sorted(ctx: &Ctx<'_>, read: &ReadBack) -> bool {
    ["customer", "date", "amount"].iter().any(|header| {
        let Some(&ci) = ctx.cols.get(header) else {
            return false;
        };
        let changed: Vec<(&str, String, String)> = read
            .changes
            .iter()
            .filter_map(|c| match c {
                Change::Edited {
                    id, col, from, to, ..
                } if *col == ci => Some((
                    id.as_str(),
                    normal(header, &from.value, ctx.digits),
                    normal(header, &to.value, ctx.digits),
                )),
                _ => None,
            })
            .collect();
        changed
            .iter()
            .filter(|(id, _, to)| {
                changed
                    .iter()
                    .any(|(other, was, _)| other != id && was == to)
            })
            .count()
            >= 2
    })
}

fn row_of(change: &Change) -> Option<&str> {
    match change {
        Change::Edited { id, .. } | Change::HqColumnTouched { id, .. } => Some(id),
        _ => None,
    }
}

/// Turns the changes of a returned file into ledger work, without touching the ledger. Pure: the
/// ledger's rows and customers come in as values.
pub fn plan_apply(
    rows: &[Row],
    customers: &[Customer],
    currency: &Currency,
    returned: &Returned,
) -> ApplyPlan {
    let read = &returned.read;
    let ctx = Ctx {
        rows,
        customers,
        names: customers.iter().map(|c| (c.id.0, c.name.clone())).collect(),
        digits: currency.digits(),
        cols: read
            .columns
            .iter()
            .enumerate()
            .map(|(i, c)| (c.header.as_str(), i))
            .collect(),
        columns: &read.columns,
        published: returned
            .snapshot
            .rows
            .iter()
            .map(|r| (r.id.as_str(), r))
            .collect(),
        prefix: tag_prefix(&returned.file_sha256),
    };
    let mut plan = ApplyPlan {
        file_id: returned.file_id.clone(),
        file_sha256: returned.file_sha256.clone(),
        new_rows: Vec::new(),
        draft_edits: Vec::new(),
        held: Vec::new(),
        blocked: read.truncated
            || read
                .changes
                .iter()
                .any(|c| matches!(c, Change::Duplicate { .. }))
            || column_sorted(&ctx, read),
    };
    if plan.blocked {
        return plan;
    }
    let prefix = tag_prefix(&returned.file_sha256);
    let outcomes: Vec<Result<Work, Reason>> = read
        .changes
        .iter()
        .enumerate()
        .map(|(n, change)| match change {
            Change::Edited {
                id,
                col,
                to,
                formula_unsure,
                unsafe_formula,
                ..
            } => {
                if *formula_unsure || *unsafe_formula {
                    Err(Reason::Formula)
                } else {
                    edit(&ctx, id, *col, to, read, &prefix, n)
                }
            }
            Change::NewRow { cells, .. } => new_row(&ctx, cells, read, &prefix, n).map(Work::New),
            _ => Err(Reason::NeverApplied),
        })
        .collect();

    // A row with one change held, or an HQ cell moved, is held whole and reported once.
    let mut held_rows: HashMap<&str, (usize, Reason)> = HashMap::new();
    for (i, (change, outcome)) in read.changes.iter().zip(&outcomes).enumerate() {
        if let (Some(id), Err(reason)) = (row_of(change), outcome)
            && !matches!(change, Change::HqColumnTouched { .. })
        {
            held_rows.entry(id).or_insert((i, *reason));
        }
    }
    for (i, change) in read.changes.iter().enumerate() {
        if let (Some(id), Change::HqColumnTouched { .. }) = (row_of(change), change) {
            held_rows.entry(id).or_insert((i, Reason::NeverApplied));
        }
    }

    let mut patches: Vec<(RowId, DraftPatch)> = Vec::new();
    for (i, (change, outcome)) in read.changes.iter().zip(outcomes).enumerate() {
        if let Some(&(first, reason)) = row_of(change).and_then(|id| held_rows.get(id)) {
            if first == i {
                plan.held.push(Held {
                    change: change.clone(),
                    reason,
                });
            }
            continue;
        }
        match outcome {
            Ok(Work::New(r)) => plan.new_rows.push(r),
            Ok(Work::Patch(id, p)) => match patches.iter_mut().find(|(i, _)| *i == id) {
                Some((_, q)) => merge(q, p),
                None => patches.push((id, p)),
            },
            Ok(Work::Nothing) => {}
            Err(reason) => plan.held.push(Held {
                change: change.clone(),
                reason,
            }),
        }
    }
    plan.draft_edits = patches;
    plan
}

enum Work {
    New(NewRow),
    Patch(RowId, DraftPatch),
    Nothing,
}

fn merge(into: &mut DraftPatch, p: DraftPatch) {
    into.date = p.date.or(into.date);
    into.amount = p.amount.or(into.amount);
    into.customer = p.customer.or(into.customer);
}

fn edit(
    ctx: &Ctx<'_>,
    id: &str,
    col: usize,
    to_cell: &SnapCell,
    read: &ReadBack,
    prefix: &str,
    n: usize,
) -> Result<Work, Reason> {
    let header = read.columns.get(col).ok_or(Reason::Column)?;
    if header.owner != Owner::Person {
        return Err(Reason::NeverApplied);
    }
    let row_id = id.parse::<u64>().ok().map(RowId).ok_or(Reason::NoSuchRow)?;
    let row = ctx
        .rows
        .iter()
        .find(|r| r.id == row_id)
        .ok_or(Reason::NoSuchRow)?;
    if ctx.stale(row) {
        return Err(Reason::Stale);
    }
    let confirmed = row.status == Status::Confirmed;
    match header.header.as_str() {
        "amount" => {
            let to = literal(to_cell).ok_or(Reason::Formula)?;
            let new = amount_of(to, ctx.digits).ok_or(Reason::Amount)?;
            if ctx.has_corrections(row.id) {
                return Err(Reason::HasCorrections);
            }
            if confirmed {
                if row.corrects.is_some() {
                    return Err(Reason::CorrectionRow);
                }
                if new <= 0 {
                    return Err(Reason::Amount);
                }
                let delta = new.checked_sub(row.amount).ok_or(Reason::Amount)?;
                if delta == 0 {
                    return Ok(Work::Nothing);
                }
                if delta.unsigned_abs() > MAX_MINOR.unsigned_abs() {
                    return Err(Reason::Amount);
                }
                Ok(Work::New(NewRow {
                    source: format!("{prefix}{n}"),
                    status: Status::Draft,
                    kind: row.kind,
                    customer: row.customer,
                    date: row.date,
                    amount: delta,
                    against: row.against,
                    corrects: Some(row.id),
                    unsure: false,
                }))
            } else {
                let ok = if row.corrects.is_some() {
                    new != 0
                } else {
                    new > 0
                };
                if !ok {
                    return Err(Reason::Amount);
                }
                Ok(Work::Patch(
                    row.id,
                    DraftPatch {
                        amount: Some(new),
                        ..DraftPatch::default()
                    },
                ))
            }
        }
        "date" => {
            let to = literal(to_cell).ok_or(Reason::Formula)?;
            if confirmed {
                return Err(Reason::ConfirmedField);
            }
            let d = date_of(to).ok_or(Reason::Date)?;
            Ok(Work::Patch(
                row.id,
                DraftPatch {
                    date: Some(d),
                    ..DraftPatch::default()
                },
            ))
        }
        "customer" => {
            let to = literal(to_cell).ok_or(Reason::Formula)?;
            if confirmed {
                return Err(Reason::ConfirmedField);
            }
            let c = ctx.customer_named(to).ok_or(Reason::Customer)?;
            Ok(Work::Patch(
                row.id,
                DraftPatch {
                    customer: Some(c),
                    ..DraftPatch::default()
                },
            ))
        }
        _ => Err(Reason::Column),
    }
}

fn new_row(
    ctx: &Ctx<'_>,
    cells: &[SnapCell],
    read: &ReadBack,
    prefix: &str,
    n: usize,
) -> Result<NewRow, Reason> {
    for (c, spec) in cells.iter().zip(&read.columns) {
        if spec.owner == Owner::Hq && (!c.value.trim().is_empty() || c.formula.is_some()) {
            return Err(Reason::HqCellFilled);
        }
    }
    let cell = |name: &str| {
        let i = *ctx.cols.get(name).ok_or(Reason::Column)?;
        cells.get(i).ok_or(Reason::Column)
    };
    let customer = ctx
        .customer_named(literal(cell("customer")?).ok_or(Reason::Formula)?)
        .ok_or(Reason::Customer)?;
    let date = date_of(literal(cell("date")?).ok_or(Reason::Formula)?).ok_or(Reason::Date)?;
    let amount = amount_of(literal(cell("amount")?).ok_or(Reason::Formula)?, ctx.digits)
        .filter(|a| *a > 0)
        .ok_or(Reason::Amount)?;
    Ok(NewRow {
        source: format!("{prefix}{n}"),
        status: Status::Draft,
        kind: Kind::Agreed,
        customer,
        date,
        amount,
        against: None,
        corrects: None,
        unsure: false,
    })
}

/// What an apply did, as counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ApplyReport {
    pub added: usize,
    /// Rows whose tag was already in the ledger from an earlier, interrupted run.
    pub already_there: usize,
    pub edited: usize,
    /// The ledger's rules refused the row or edit, or the draft was confirmed meanwhile.
    pub refused: usize,
    pub held: usize,
}

fn state_path(paths: &SuitePaths, file_id: &str) -> Result<PathBuf, ReturnError> {
    Ok(paths
        .resolve(SNAP_DIR)
        .map_err(|_| ReturnError::Io)?
        .join(format!("{file_id}.state.json")))
}

/// What the book remembers of the one publish being applied.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct State {
    publish_id: String,
    file_sha256: String,
    /// Every row and edit was written. Before that the run is unfinished and only these bytes may
    /// resume it.
    done: bool,
}

/// `None` when nothing was applied yet. A state file that is there but unreadable stops the run:
/// guessing could apply a publish twice.
fn read_state(path: &std::path::Path) -> Result<Option<State>, ReturnError> {
    match fs::read(path) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|_| ReturnError::Io),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(ReturnError::Io),
    }
}

fn write_state(path: &std::path::Path, file_id: &str, state: &State) -> Result<(), ReturnError> {
    let dir = path.parent().ok_or(ReturnError::Io)?;
    private_dir(dir).map_err(|_| ReturnError::Io)?;
    let staged = dir.join(format!("{file_id}.state.next.json"));
    let body = serde_json::to_vec(state).map_err(|_| ReturnError::Io)?;
    stage_private(&staged, &body).map_err(|_| ReturnError::Io)?;
    fs::rename(&staged, path).map_err(|_| {
        let _ = fs::remove_file(&staged);
        ReturnError::Io
    })
}

/// Whether this exact file was applied, to the end.
pub fn was_applied(paths: &SuitePaths, returned: &Returned) -> bool {
    state_path(paths, &returned.file_id)
        .ok()
        .and_then(|p| read_state(&p).ok().flatten())
        .is_some_and(|s| {
            s.done
                && s.publish_id == returned.read.publish_id
                && s.file_sha256 == returned.file_sha256
        })
}

/// The ledger's rules said no to this one row or edit, as opposed to the ledger being unable to
/// answer.
fn is_rule_rejection(e: &hq_books::Error) -> bool {
    use hq_books::Error as E;
    matches!(
        e,
        E::BadInput(_)
            | E::MissingTarget { .. }
            | E::Cycle(_)
            | E::CorrectsCorrection(_)
            | E::Mismatch(_)
            | E::UnconfirmedTarget(_)
            | E::NegativeResult(_)
            | E::BadAgreement(_)
            | E::UnconfirmedAgreement(_)
            | E::UnsureConfirmed(_)
            | E::Locked(_)
            | E::UnknownRow(_)
            | E::UnknownCustomer(_)
    )
}

fn stop(e: hq_books::Error) -> ReturnError {
    match e {
        hq_books::Error::Io(_) => ReturnError::Io,
        _ => ReturnError::Books,
    }
}

/// Applies a returned file. See the module notes for exactly what is guaranteed.
pub fn apply(
    paths: &SuitePaths,
    books: &Books,
    currency: &Currency,
    returned: &Returned,
) -> Result<ApplyReport, ReturnError> {
    apply_with_hook(paths, books, currency, returned, |_| true)
}

/// [`apply`] with a call after each write; when it returns `false` the run stops as a crash would,
/// with the rows written so far in the ledger and nothing recorded as finished. Crate tests only.
pub(crate) fn apply_with_hook(
    paths: &SuitePaths,
    books: &Books,
    currency: &Currency,
    returned: &Returned,
    mut after_write: impl FnMut(usize) -> bool,
) -> Result<ApplyReport, ReturnError> {
    let _guard = LOCK.lock().unwrap_or_else(|p| p.into_inner());
    // The publish on record now, not the one the file was read against a moment ago.
    let live = load_snapshot(paths, &returned.file_id)?;
    if live.publish_id.is_empty() || live.publish_id != returned.read.publish_id {
        return Err(ReturnError::Read(ReadError::OlderPublish));
    }
    let state_file = state_path(paths, &returned.file_id)?;
    let mut resuming = false;
    if let Some(s) = read_state(&state_file)?
        && s.publish_id == live.publish_id
    {
        if s.file_sha256 != returned.file_sha256 {
            return Err(if s.done {
                ReturnError::PublishUsed
            } else {
                ReturnError::Unfinished
            });
        }
        if s.done {
            return Err(ReturnError::AlreadyApplied);
        }
        resuming = true;
    }
    let rows = books.rows().map_err(|_| ReturnError::Books)?;
    let customers = books.customers().map_err(|_| ReturnError::Books)?;
    let plan = plan_apply(&rows, &customers, currency, returned);
    if plan.blocked {
        return Err(ReturnError::Blocked);
    }
    if plan.new_rows.is_empty() && plan.draft_edits.is_empty() {
        // Nothing to write uses no publish up, but an interrupted run with nothing left is over.
        if resuming {
            let state = State {
                publish_id: live.publish_id,
                file_sha256: returned.file_sha256.clone(),
                done: true,
            };
            write_state(&state_file, &returned.file_id, &state)?;
        }
        return Ok(ApplyReport {
            held: plan.held.len(),
            ..ApplyReport::default()
        });
    }
    let mut state = State {
        publish_id: live.publish_id,
        file_sha256: returned.file_sha256.clone(),
        done: false,
    };
    // Recorded before the first row: from here on only these bytes may finish the publish.
    write_state(&state_file, &returned.file_id, &state)?;

    let prefix = tag_prefix(&plan.file_sha256);
    let done: HashSet<String> = rows
        .into_iter()
        .filter(|r| r.source.starts_with(&prefix))
        .map(|r| r.source)
        .collect();
    let mut report = ApplyReport {
        held: plan.held.len(),
        ..ApplyReport::default()
    };
    let mut writes = 0usize;
    for row in &plan.new_rows {
        if done.contains(&row.source) {
            report.already_there += 1;
            continue;
        }
        match books.add_row(row.clone()) {
            Ok(_) => report.added += 1,
            Err(e) if is_rule_rejection(&e) => report.refused += 1,
            Err(e) => return Err(stop(e)),
        }
        writes += 1;
        if !after_write(writes) {
            return Err(ReturnError::Io);
        }
    }
    for (id, patch) in &plan.draft_edits {
        match books.edit_draft(*id, patch.clone()) {
            Ok(_) => report.edited += 1,
            Err(e) if is_rule_rejection(&e) => report.refused += 1,
            Err(e) => return Err(stop(e)),
        }
        writes += 1;
        if !after_write(writes) {
            return Err(ReturnError::Io);
        }
    }
    state.done = true;
    write_state(&state_file, &returned.file_id, &state)?;
    Ok(report)
}

#[cfg(test)]
#[path = "exchange_apply_hook_tests.rs"]
mod hook_tests;

#[cfg(test)]
mod tests {
    use super::tag_prefix;

    #[test]
    fn a_tag_prefix_never_panics_on_odd_text() {
        assert_eq!(tag_prefix("abcdef"), "xl:abcdef:");
        // Byte 16 falls inside a multi-byte character here.
        let odd = format!("a{}", "é".repeat(8));
        assert!(!odd.is_char_boundary(16));
        assert_eq!(tag_prefix(&odd), format!("xl:{odd}:"));
        assert_eq!(tag_prefix(""), "xl::");
    }
}
