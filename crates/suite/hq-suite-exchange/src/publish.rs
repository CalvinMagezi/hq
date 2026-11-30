use hq_suite_md::ColType;
use hq_suite_xlsx::{ExchangeSheet, XlsxReport, write_exchange as write_sheet};
use serde::{Deserialize, Serialize};

use crate::marker::{MARKER_MAGIC, MARKER_SHEET, Marker, valid_file_id};
use crate::{ExchangeError, layout_sha256};

/// Most rows and columns a workbook may hold, so HQ can read back what it wrote.
pub(crate) const MAX_ROWS: usize = 19_999;
pub(crate) const MAX_COLUMNS: usize = 99;

/// Who may change a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Owner {
    Hq,
    Person,
}

/// One data column. The id column is added by the writer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub header: String,
    /// A column type as the Suite names it (`text`, `int`, `date`, a lowercase currency code).
    pub ty: String,
    pub owner: Owner,
}

/// A row: its stable id and the text of each cell. Every cell is written as a literal, never a formula.
#[derive(Clone, PartialEq, Eq)]
pub struct ExchangeRow {
    pub id: String,
    pub cells: Vec<String>,
}

// Cells can hold names, so they stay out of `{:?}`.
impl std::fmt::Debug for ExchangeRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExchangeRow")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ExchangeSpec {
    /// The visible sheet, 1 to 31 characters.
    pub sheet: String,
    pub columns: Vec<ColumnSpec>,
    pub rows: Vec<ExchangeRow>,
}

impl std::fmt::Debug for ExchangeSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExchangeSpec")
            .field("columns", &self.columns.len())
            .field("rows", &self.rows.len())
            .finish_non_exhaustive()
    }
}

/// Builds the workbook: a visible sheet with a hidden `_id` column, columns marked as HQ's (locked)
/// or the person's (unlocked), and a hidden marker sheet. `publish_id` names this one publish
/// (32 lowercase hex characters, random, chosen by the caller): a returned file must carry the id
/// of the publish on record, and a caller that records it as used makes a publish single use.
pub fn write_exchange(
    spec: &ExchangeSpec,
    marker: &Marker,
    publish_id: &str,
) -> Result<(Vec<u8>, XlsxReport), ExchangeError> {
    if !valid_file_id(&marker.file_id) {
        return Err(ExchangeError::BadFileId);
    }
    if !valid_file_id(publish_id) {
        return Err(ExchangeError::BadPublishId);
    }
    if marker.layout_sha256 != layout_sha256(&spec.columns) {
        return Err(ExchangeError::BadColumn);
    }
    let name_ok = (1..=hq_suite_xlsx::MAX_SHEET_NAME).contains(&spec.sheet.chars().count())
        && !spec.sheet.eq_ignore_ascii_case(MARKER_SHEET)
        && spec.sheet.trim() == spec.sheet
        && !spec
            .sheet
            .contains(['[', ']', ':', '*', '?', '/', '\\', '\''])
        && !spec.sheet.chars().any(char::is_control);
    if !name_ok {
        return Err(ExchangeError::BadSheetName);
    }
    if spec.columns.len() > MAX_COLUMNS || spec.rows.len() > MAX_ROWS {
        return Err(ExchangeError::TooBig);
    }
    let mut types = Vec::new();
    for c in &spec.columns {
        let ty = ColType::parse(&c.ty).ok_or(ExchangeError::BadColumn)?;
        if c.header.trim().is_empty() || c.header == hq_suite_xlsx::ID_HEADER {
            return Err(ExchangeError::BadColumn);
        }
        types.push(ty);
    }
    let mut seen = std::collections::HashSet::new();
    for r in &spec.rows {
        let id_ok = !r.id.is_empty() && r.id.trim() == r.id && !r.id.chars().any(char::is_control);
        if !id_ok || r.cells.len() != spec.columns.len() || !seen.insert(r.id.as_str()) {
            return Err(ExchangeError::BadRow);
        }
    }
    let sheet = ExchangeSheet {
        name: spec.sheet.clone(),
        header: spec.columns.iter().map(|c| c.header.clone()).collect(),
        types,
        person_cols: spec
            .columns
            .iter()
            .map(|c| c.owner == Owner::Person)
            .collect(),
        ids: spec.rows.iter().map(|r| r.id.clone()).collect(),
        rows: spec.rows.iter().map(|r| r.cells.clone()).collect(),
        marker_sheet: MARKER_SHEET.to_string(),
        marker_lines: vec![
            MARKER_MAGIC.to_string(),
            marker.file_id.clone(),
            marker.layout_sha256.clone(),
            publish_id.to_string(),
        ],
    };
    write_sheet(&sheet).map_err(|_| ExchangeError::Write)
}
