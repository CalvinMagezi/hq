//! Read back: compares a returned workbook with the snapshot taken when it was published, by row
//! id. Nothing is applied here and nothing is evaluated; the result is a short list of changes.

use std::collections::{HashMap, HashSet};

use hq_convert::ingest::{FormulaCaps, read_formulas};

use crate::ReadError;
use crate::marker::{marker_of, publish_id_of};
use crate::publish::{ColumnSpec, Owner};
use crate::snapshot::{SnapCell, Snapshot, exchange_limits, table_of};

/// Most changes one read returns; `ReadBack::truncated` says when there were more.
pub const MAX_CHANGES: usize = 1_000;

/// One difference. Cell text is a person's, so `Debug` never prints it.
#[derive(Clone, PartialEq, Eq)]
pub enum Change {
    /// A row with no id and something in it. `at_row` is the sheet row, counted from 1.
    NewRow { at_row: u32, cells: Vec<SnapCell> },
    /// A cell in a column the person owns. `to.formula` is `None` when the formula is not safe.
    Edited {
        id: String,
        col: usize,
        from: SnapCell,
        to: SnapCell,
        /// The cell is part of a shared formula, so its formula text cannot be compared.
        formula_unsure: bool,
        /// The formula uses something HQ never keeps (external or DDE syntax, unknown functions).
        unsafe_formula: bool,
    },
    /// A cell in a column HQ owns was changed anyway. Never applied.
    HqColumnTouched {
        id: String,
        col: usize,
        from: SnapCell,
        to: SnapCell,
    },
    /// The row is gone or its id was cleared. Never applied.
    Removed { id: String },
    /// The id appears on more than one row. Blocks apply.
    Duplicate { id: String, at_rows: Vec<u32> },
    /// An id this publish never had. Never applied.
    UnknownId { at_row: u32, id: String },
}

impl std::fmt::Debug for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NewRow { at_row, .. } => {
                f.debug_struct("NewRow").field("at_row", at_row).finish()
            }
            Self::Edited { id, col, .. } => f
                .debug_struct("Edited")
                .field("id", id)
                .field("col", col)
                .finish_non_exhaustive(),
            Self::HqColumnTouched { id, col, .. } => f
                .debug_struct("HqColumnTouched")
                .field("id", id)
                .field("col", col)
                .finish_non_exhaustive(),
            Self::Removed { id } => f.debug_struct("Removed").field("id", id).finish(),
            Self::Duplicate { at_rows, .. } => f
                .debug_struct("Duplicate")
                .field("rows", &at_rows.len())
                .finish_non_exhaustive(),
            // The id here is whatever the person typed.
            Self::UnknownId { at_row, .. } => f
                .debug_struct("UnknownId")
                .field("at_row", at_row)
                .finish_non_exhaustive(),
        }
    }
}

/// What a returned file changed, in file order (removed rows last).
#[derive(Clone, PartialEq, Eq)]
pub struct ReadBack {
    pub file_id: String,
    /// The publish this file came from: the one on record, since a different one is refused.
    pub publish_id: String,
    /// The columns of the publish, so a change's `col` can be named.
    pub columns: Vec<ColumnSpec>,
    pub changes: Vec<Change>,
    /// There were more than [`MAX_CHANGES`]; the rest were dropped.
    pub truncated: bool,
}

impl std::fmt::Debug for ReadBack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadBack")
            .field("file_id", &self.file_id)
            .field("publish_id", &self.publish_id)
            .field("changes", &self.changes.len())
            .field("truncated", &self.truncated)
            .finish_non_exhaustive()
    }
}

/// Formula text in one spelling: no `=`, no `_xlfn.` style prefix, no spaces and upper case outside
/// quotes, so the same formula written by another program compares equal.
pub fn normalise_formula(f: &str) -> String {
    let f = f.strip_prefix('=').unwrap_or(f);
    let mut out = String::with_capacity(f.len());
    let (mut dq, mut sq) = (false, false);
    let mut rest = f;
    while let Some(c) = rest.chars().next() {
        if !dq && !sq {
            let lower = rest.get(..6).map(str::to_ascii_lowercase);
            if matches!(lower.as_deref(), Some("_xlfn.") | Some("_xlws.")) {
                rest = &rest[6..];
                continue;
            }
        }
        rest = &rest[c.len_utf8()..];
        match c {
            '"' if !sq => {
                dq = !dq;
                out.push(c);
            }
            '\'' if !dq => {
                sq = !sq;
                out.push(c);
            }
            _ if dq || sq => out.push(c),
            c if c.is_whitespace() => {}
            c => out.push(c.to_ascii_uppercase()),
        }
    }
    out
}

fn same(a: &SnapCell, b: &SnapCell) -> bool {
    a.value == b.value
        && a.formula.as_deref().map(normalise_formula)
            == b.formula.as_deref().map(normalise_formula)
}

/// Compares a returned workbook with the snapshot of the publish it came from.
///
/// Refused, with a fixed wording: a file that is not an HQ workbook (`NotOurs`), one published for
/// another file (`WrongFile`) or by an earlier publish (`OlderPublish`), and one whose columns are
/// not the published ones (`LayoutChanged`). Rows are matched by id, so sorting changes nothing.
pub fn read_back(bytes: &[u8], snap: &Snapshot) -> Result<ReadBack, ReadError> {
    // Marker first, so another book's file is told apart before its columns are looked at.
    let sheets = read_formulas(bytes, &exchange_limits(), &FormulaCaps::default())?;
    let marker = marker_of(&sheets)?;
    if marker.file_id != snap.marker.file_id {
        return Err(ReadError::WrongFile);
    }
    match publish_id_of(&sheets) {
        Some(p) if !snap.publish_id.is_empty() && p == snap.publish_id => {}
        _ => return Err(ReadError::OlderPublish),
    }
    drop(sheets);
    let table = table_of(bytes, &snap.columns, false)?;

    if snap
        .rows
        .iter()
        .any(|r| r.cells.len() != snap.columns.len())
    {
        return Err(ReadError::Malformed);
    }
    let known: HashMap<&str, usize> = snap
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.id.as_str(), i))
        .collect();
    let mut at: HashMap<&str, Vec<u32>> = HashMap::new();
    for r in &table.rows {
        let id = r.id.trim();
        if !id.is_empty() {
            at.entry(id).or_default().push(r.row + 1);
        }
    }

    let mut changes = Vec::new();
    let mut truncated = false;
    let mut push = |c: Change, changes: &mut Vec<Change>| {
        if changes.len() >= MAX_CHANGES {
            truncated = true;
        } else {
            changes.push(c);
        }
    };
    let mut reported_dup = HashSet::new();
    for r in &table.rows {
        let id = r.id.trim();
        if id.is_empty() {
            if r.cells
                .iter()
                .any(|c| !c.value.trim().is_empty() || c.formula.is_some())
            {
                push(
                    Change::NewRow {
                        at_row: r.row + 1,
                        cells: r.cells.clone(),
                    },
                    &mut changes,
                );
            }
            continue;
        }
        let Some(&i) = known.get(id) else {
            push(
                Change::UnknownId {
                    at_row: r.row + 1,
                    id: id.to_string(),
                },
                &mut changes,
            );
            continue;
        };
        let rows = &at[id];
        if rows.len() > 1 {
            if reported_dup.insert(id) {
                push(
                    Change::Duplicate {
                        id: id.to_string(),
                        at_rows: rows.clone(),
                    },
                    &mut changes,
                );
            }
            continue;
        }
        for (col, spec) in snap.columns.iter().enumerate() {
            let from = &snap.rows[i].cells[col];
            let to = &r.cells[col];
            let is_shared = to.shared || from.shared;
            let differs = if is_shared {
                from.value != to.value || from.formula.is_some() != to.formula.is_some()
            } else {
                !same(from, to)
            };
            if !differs {
                continue;
            }
            let change = match spec.owner {
                Owner::Hq => Change::HqColumnTouched {
                    id: id.to_string(),
                    col,
                    from: from.clone(),
                    to: to.clone(),
                },
                Owner::Person => {
                    let unsafe_formula = to
                        .formula
                        .as_deref()
                        .is_some_and(|f| !hq_suite_xlsx::formula_is_safe(f));
                    let mut to = to.clone();
                    if unsafe_formula {
                        to.formula = None;
                    }
                    Change::Edited {
                        id: id.to_string(),
                        col,
                        from: from.clone(),
                        formula_unsure: is_shared,
                        unsafe_formula,
                        to,
                    }
                }
            };
            push(change, &mut changes);
        }
    }
    for r in &snap.rows {
        if !at.contains_key(r.id.as_str()) {
            push(Change::Removed { id: r.id.clone() }, &mut changes);
        }
    }
    Ok(ReadBack {
        file_id: marker.file_id,
        publish_id: snap.publish_id.clone(),
        columns: snap.columns.clone(),
        changes,
        truncated,
    })
}
