use std::collections::{BTreeMap, HashSet};

use hq_convert::ingest::{FormulaCaps, FormulaCell, Limits, read_formulas};
use serde::{Deserialize, Serialize};

use crate::marker::{MARKER_SHEET, Marker, marker_of, publish_id_of};
use crate::publish::ColumnSpec;
use crate::{ReadError, layout_sha256};

pub const SCHEMA_VERSION: u32 = 1;

/// The caps for an exchange workbook: 16 MiB in, 200 parts, 32 MiB a part, 96 MiB in all.
pub fn exchange_limits() -> Limits {
    Limits {
        max_input_bytes: 16 * 1024 * 1024,
        max_entries: 200,
        max_entry_bytes: 32 * 1024 * 1024,
        max_total_bytes: 96 * 1024 * 1024,
        max_xml_nodes: 2_000_000,
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapCell {
    pub value: String,
    /// The formula text without its leading `=`.
    pub formula: Option<String>,
    /// Part of a shared formula, whose text is a template that cannot be compared.
    #[serde(default)]
    pub shared: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapRow {
    pub id: String,
    pub cells: Vec<SnapCell>,
}

/// What HQ published, read back from its own bytes with the reader used for read back, so text is
/// compared like with like. It holds the rows' text, so it belongs in a private folder.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema_version: u32,
    pub marker: Marker,
    /// SHA-256 (hex) of the workbook bytes this snapshot describes. A reader compares it with the
    /// file: a mismatch means the snapshot and the file are from different publishes (a crash
    /// between the two writes, or an edit), not that the person changed a cell.
    pub workbook_sha256: String,
    /// The canonical path the workbook was published to. The adapter fills it in; a file at any
    /// other path that carries this marker is a copy, and is not replaced.
    pub target: String,
    /// Names the publish (line four of the hidden sheet); a returned file must carry the same one.
    /// Empty in a snapshot taken before publishes were named: nothing returned matches it.
    #[serde(default)]
    pub publish_id: String,
    pub columns: Vec<ColumnSpec>,
    /// In published order.
    pub rows: Vec<SnapRow>,
}

// Cell text can be a person's name, so none of these print it.
impl std::fmt::Debug for SnapCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapCell")
            .field("formula", &self.formula.is_some())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for SnapRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapRow")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("file_id", &self.marker.file_id)
            .field("rows", &self.rows.len())
            .finish_non_exhaustive()
    }
}

impl Snapshot {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    /// `Malformed` for anything that is not a snapshot of this schema.
    pub fn from_json(bytes: &[u8]) -> Result<Self, ReadError> {
        let snap: Snapshot = serde_json::from_slice(bytes).map_err(|_| ReadError::Malformed)?;
        if snap.schema_version != SCHEMA_VERSION {
            return Err(ReadError::Malformed);
        }
        // read_back indexes a row's cells by column, so a short row must never get that far.
        if snap
            .rows
            .iter()
            .any(|r| r.cells.len() != snap.columns.len())
        {
            return Err(ReadError::Malformed);
        }
        Ok(snap)
    }
}

/// Lowercase hex SHA-256, the form `Snapshot::workbook_sha256` uses.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

/// Whether `existing` is a workbook HQ published, and which one. With `expected_file_id`, a
/// different id is `WrongFile`. Reads under [`exchange_limits`]; nothing is applied or followed.
pub fn recognise(existing: &[u8], expected_file_id: Option<&str>) -> Result<Marker, ReadError> {
    let sheets = read_formulas(existing, &exchange_limits(), &FormulaCaps::default())?;
    let marker = marker_of(&sheets)?;
    match expected_file_id {
        Some(id) if id != marker.file_id => Err(ReadError::WrongFile),
        _ => Ok(marker),
    }
}

/// One data row of a workbook as it stands in the file.
pub(crate) struct FileRow {
    /// Zero based sheet row.
    pub row: u32,
    pub id: String,
    pub cells: Vec<SnapCell>,
}

pub(crate) struct Table {
    pub marker: Marker,
    pub publish_id: Option<String>,
    pub rows: Vec<FileRow>,
}

/// The one table reader, for the snapshot and for read back. The marker's layout must match
/// `columns` and the header row must be `_id` plus the headers. With `strict`, anything right of
/// the last column is an error (HQ wrote the file); without it, extra cells are the person's and
/// are ignored. Rows are in file order and may have empty or repeated ids.
pub(crate) fn table_of(
    bytes: &[u8],
    columns: &[ColumnSpec],
    strict: bool,
) -> Result<Table, ReadError> {
    let sheets = read_formulas(bytes, &exchange_limits(), &FormulaCaps::default())?;
    let marker = marker_of(&sheets)?;
    if marker.layout_sha256 != layout_sha256(columns) {
        return Err(ReadError::LayoutChanged);
    }
    let data = sheets
        .iter()
        .find(|s| s.name != MARKER_SHEET)
        .ok_or(ReadError::Malformed)?;
    let by_row: BTreeMap<u32, Vec<&FormulaCell>> =
        data.cells.iter().fold(BTreeMap::new(), |mut m, c| {
            m.entry(c.row).or_default().push(c);
            m
        });
    let at = |cells: &[&FormulaCell], col: usize| {
        cells
            .iter()
            .find(|c| c.col as usize == col)
            .map(|c| SnapCell {
                value: c.value.clone(),
                formula: c.formula.clone(),
                shared: c.shared,
            })
            .unwrap_or(SnapCell {
                value: String::new(),
                formula: None,
                shared: false,
            })
    };
    let wide =
        |cells: &[&FormulaCell]| strict && cells.iter().any(|c| c.col as usize > columns.len());
    let head = by_row.get(&0).ok_or(ReadError::LayoutChanged)?;
    let head_ok = at(head, 0).value == hq_suite_xlsx::ID_HEADER
        && !wide(head)
        && columns
            .iter()
            .enumerate()
            .all(|(i, c)| at(head, i + 1).value == c.header);
    if !head_ok {
        return Err(ReadError::LayoutChanged);
    }
    let rows = by_row
        .range(1..)
        .map(|(row, cells)| {
            if wide(cells) {
                return Err(ReadError::Malformed);
            }
            Ok(FileRow {
                row: *row,
                id: at(cells, 0).value,
                cells: (1..=columns.len()).map(|i| at(cells, i)).collect(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Table {
        marker,
        publish_id: publish_id_of(&sheets),
        rows,
    })
}

/// Reads the bytes HQ just wrote and records them. `columns` are what the workbook was published
/// with: the file does not say who owns a column, so the caller supplies it and the marker's layout
/// hash must match.
pub fn snapshot_of(published: &[u8], columns: &[ColumnSpec]) -> Result<Snapshot, ReadError> {
    let table = table_of(published, columns, true)?;
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for r in table.rows {
        if r.id.is_empty() || !seen.insert(r.id.clone()) {
            return Err(ReadError::Malformed);
        }
        rows.push(SnapRow {
            id: r.id,
            cells: r.cells,
        });
    }
    Ok(Snapshot {
        schema_version: SCHEMA_VERSION,
        marker: table.marker,
        workbook_sha256: sha256_hex(published),
        target: String::new(),
        publish_id: table.publish_id.ok_or(ReadError::Malformed)?,
        columns: columns.to_vec(),
        rows,
    })
}
