//! The exchange workbook: one visible sheet with a hidden id column and a hidden marker sheet.
//!
//! Every cell is literal: nothing in an exchange workbook is a formula, so text from a ledger can
//! never run. Protection is advisory (no password) and exists to stop accidental edits of the
//! columns HQ owns. It is not a security feature.

use crate::cells::{Layout, build_with};
use crate::{SheetSpec, XlsxError, XlsxReport, package};
use hq_suite_md::ColType;

/// Header of the hidden id column.
pub const ID_HEADER: &str = "_id";

/// What to publish. The writer adds the id column in front of the data columns.
#[derive(Clone)]
pub struct ExchangeSheet {
    pub name: String,
    pub header: Vec<String>,
    pub types: Vec<ColType>,
    /// True where the person may edit the column; false where HQ owns it (locked).
    pub person_cols: Vec<bool>,
    /// One id per row.
    pub ids: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub marker_sheet: String,
    /// Written down column A of the hidden marker sheet, first line first.
    pub marker_lines: Vec<String>,
}

// Rows hold a person's text and the id and marker lines name a file, so only counts are printed.
impl std::fmt::Debug for ExchangeSheet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExchangeSheet")
            .field("columns", &self.header.len())
            .field("rows", &self.rows.len())
            .finish_non_exhaustive()
    }
}

/// Writes the exchange workbook. Fails with `Pack` when the rows and ids do not line up.
pub fn write_exchange(spec: &ExchangeSheet) -> Result<(Vec<u8>, XlsxReport), XlsxError> {
    let width = spec.header.len();
    let shaped = spec.ids.len() == spec.rows.len()
        && spec.types.len() == width
        && spec.person_cols.len() == width
        && spec.rows.iter().all(|r| r.len() == width)
        && !spec.marker_lines.is_empty();
    if !shaped {
        return Err(XlsxError::Pack("the exchange sheet is malformed".into()));
    }
    let mut header = vec![ID_HEADER.to_string()];
    header.extend(spec.header.iter().cloned());
    let mut types = vec![ColType::Text];
    types.extend(spec.types.iter().cloned());
    let rows = spec
        .ids
        .iter()
        .zip(&spec.rows)
        .map(|(id, cells)| {
            let mut row = vec![id.clone()];
            row.extend(cells.iter().cloned());
            row
        })
        .collect();
    let data = SheetSpec {
        heading_rows: 0,
        name: spec.name.clone(),
        header,
        types,
        rows,
    };
    let marker = SheetSpec {
        heading_rows: 0,
        name: spec.marker_sheet.clone(),
        header: vec![spec.marker_lines[0].clone()],
        types: vec![ColType::Text],
        rows: spec.marker_lines[1..]
            .iter()
            .map(|l| vec![l.clone()])
            .collect(),
    };
    let mut built = build_with(&[data, marker], false, None);
    built.sheets[0].layout = Some(Layout {
        hidden_cols: vec![0],
        unlocked_cols: spec
            .person_cols
            .iter()
            .enumerate()
            .filter(|(_, p)| **p)
            .map(|(i, _)| i as u32 + 1)
            .collect(),
    });
    built.sheets[1].hidden = true;
    let bytes = package::pack(&built, &[])?;
    Ok((bytes, built.report))
}
