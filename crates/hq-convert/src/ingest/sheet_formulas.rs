//! Reads an `.xlsx` workbook as cells with their formula text, under hard limits.
//!
//! Made for exchange: HQ publishes a workbook, a person edits it elsewhere, and the file that comes
//! back is hostile input. The reader streams cells (no dense grid is ever built, so a far-off stray
//! cell costs nothing), refuses what could carry code or reach outside the file before the sheets
//! are opened, and never evaluates or follows a reference: formula text is returned as written.
//! Only `.xlsx` is read. Old `.xls` formulas are unusable and `.ods` stores another dialect, so
//! both are refused with a plain line. Every error is a fixed wording that carries no content.

use std::io::Cursor;

use calamine::{DataRef, Reader, Xlsx, XlsxFormulaMetadata};

use super::package::{Limits, Package};
use super::sniff::{Kind, sniff};

/// Caps on what is read from the sheets.
#[derive(Debug, Clone)]
pub struct FormulaCaps {
    /// Rows are numbered from 0; a cell at or past this row is refused.
    pub max_rows: u32,
    pub max_cols: u32,
    /// Cells with a value or a formula, over all sheets.
    pub max_cells: usize,
    pub max_sheets: usize,
    /// Longest one cell's value or formula, in characters (Excel's own limit).
    pub max_cell_chars: usize,
    /// Bytes of value and formula text over all sheets, checked before each copy, so one long
    /// shared string used by many cells cannot multiply.
    pub max_text_bytes: usize,
}

impl Default for FormulaCaps {
    fn default() -> Self {
        Self {
            max_rows: 20_000,
            max_cols: 100,
            max_cells: 500_000,
            max_sheets: 64,
            max_cell_chars: 32_767,
            max_text_bytes: 32 * 1024 * 1024,
        }
    }
}

/// One sheet, hidden ones included (the exchange marker is a hidden sheet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaSheet {
    pub name: String,
    pub visible: bool,
    /// In file order. Positions are absolute and zero based.
    pub cells: Vec<FormulaCell>,
}

/// What kind of value a cell stores, so a caller can tell the text `123` from the number 123.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    Empty,
    Number,
    Text,
    Bool,
    /// A date or date and time; `value` is `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM:SS`.
    Date,
    Error,
}

#[derive(Clone, PartialEq, Eq)]
pub struct FormulaCell {
    pub row: u32,
    pub col: u32,
    /// The stored value as text; a formula's cached result.
    pub value: String,
    pub kind: ValueKind,
    /// The formula without its leading `=`. A cell that continues a shared formula holds an empty
    /// string: it is a formula, and its text is the anchor cell's, not expanded.
    pub formula: Option<String>,
    /// Part of a shared formula (its anchor or a cell that continues it, an orphan follower
    /// included). The text of such a cell is a template, so a caller must not trust it to compare.
    pub shared: bool,
}

// A cell can hold a person's text, so it stays out of `{:?}`.
impl std::fmt::Debug for FormulaCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FormulaCell")
            .field("row", &self.row)
            .field("col", &self.col)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FormulaReadError {
    #[error("Only .xlsx files can be read. Save the file as .xlsx and try again.")]
    NotXlsx,
    #[error("The file contains macros, which HQ does not open.")]
    Macros,
    #[error("The file links to other workbooks, which HQ does not follow.")]
    ExternalLinks,
    #[error("The file contains embedded objects, which HQ does not open.")]
    EmbeddedObjects,
    #[error("The file is too large to read safely.")]
    TooLarge,
    #[error("The file has too many rows.")]
    TooManyRows,
    #[error("The file has too many columns.")]
    TooManyColumns,
    #[error("The file could not be read.")]
    Malformed,
}

/// `[1]Sheet1!A1` style: an index into the external link list.
fn has_external_ref(formula: &str) -> bool {
    let b = formula.as_bytes();
    let mut i = 0;
    while let Some(open) = formula[i..].find('[') {
        let start = i + open + 1;
        let digits = b[start..].iter().take_while(|c| c.is_ascii_digit()).count();
        let after = start + digits;
        if digits > 0
            && b.get(after) == Some(&b']')
            && b.get(after + 1)
                .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'\'' | b'!'))
        {
            return true;
        }
        i = start;
    }
    false
}

fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

fn value_kind(v: &DataRef<'_>) -> ValueKind {
    match v {
        DataRef::Empty => ValueKind::Empty,
        DataRef::Int(_) | DataRef::Float(_) => ValueKind::Number,
        DataRef::String(_) | DataRef::SharedString(_) => ValueKind::Text,
        DataRef::Bool(_) => ValueKind::Bool,
        DataRef::DateTime(_) | DataRef::DateTimeIso(_) => ValueKind::Date,
        DataRef::DurationIso(_) => ValueKind::Text,
        DataRef::Error(_) => ValueKind::Error,
    }
}

fn value_text(v: &DataRef<'_>) -> String {
    match v {
        DataRef::Empty => String::new(),
        DataRef::Int(i) => i.to_string(),
        DataRef::Float(f) => number_text(*f),
        DataRef::String(s) | DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => s.clone(),
        DataRef::SharedString(s) => (*s).to_string(),
        DataRef::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        DataRef::DateTime(d) if !super::sheet::is_a_time(d) => number_text(d.as_f64()),
        DataRef::DateTime(d) => match d.as_datetime() {
            Some(t) if t.time() == chrono::NaiveTime::MIN => t.format("%Y-%m-%d").to_string(),
            Some(t) => t.format("%Y-%m-%dT%H:%M:%S").to_string(),
            None => number_text(d.as_f64()),
        },
        DataRef::Error(e) => e.to_string(),
    }
}

/// The text a cell would copy, measured in place so a cap can refuse before the copy.
fn text_of<'a>(v: &'a DataRef<'_>) -> Option<&'a str> {
    match v {
        DataRef::String(s) | DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => Some(s.as_str()),
        DataRef::SharedString(s) => Some(s),
        _ => None,
    }
}

/// Counts `text` against the caps. Bytes are checked first, so a long string is never scanned
/// character by character unless it fits the byte budget.
fn charge(text: &str, spent: &mut usize, caps: &FormulaCaps) -> Result<(), FormulaReadError> {
    if text.len() > caps.max_cell_chars.saturating_mul(4) {
        return Err(FormulaReadError::TooLarge);
    }
    *spent = spent.saturating_add(text.len());
    if *spent > caps.max_text_bytes {
        return Err(FormulaReadError::TooLarge);
    }
    if text.len() > caps.max_cell_chars && text.chars().count() > caps.max_cell_chars {
        return Err(FormulaReadError::TooLarge);
    }
    Ok(())
}

/// Reads every sheet of an `.xlsx` file. Nothing is evaluated; nothing leaves the bytes.
pub fn read_formulas(
    bytes: &[u8],
    limits: &Limits,
    caps: &FormulaCaps,
) -> Result<Vec<FormulaSheet>, FormulaReadError> {
    if bytes.len() as u64 > limits.max_input_bytes {
        return Err(FormulaReadError::TooLarge);
    }
    if sniff(bytes, "").kind != Kind::Xlsx {
        return Err(FormulaReadError::NotXlsx);
    }
    let too_large_or_bad = |e| match e {
        crate::types::ConvertError::TooLarge(_) => FormulaReadError::TooLarge,
        _ => FormulaReadError::Malformed,
    };
    let mut pkg = Package::open(bytes, limits).map_err(too_large_or_bad)?;
    pkg.check_sizes().map_err(too_large_or_bad)?;
    // Nothing reaches calamine before this: see `sheet_guard`.
    super::sheet_guard::scan(&mut pkg, caps)?;
    // The scan bounds what can abort the process; a panic is still turned into a plain refusal.
    hq_panics::catch(|| read_sheets(bytes, caps)).unwrap_or(Err(FormulaReadError::Malformed))
}

fn read_sheets(bytes: &[u8], caps: &FormulaCaps) -> Result<Vec<FormulaSheet>, FormulaReadError> {
    let mut book: Xlsx<_> =
        Xlsx::new(Cursor::new(bytes.to_vec())).map_err(|_| FormulaReadError::Malformed)?;
    let metas: Vec<(String, bool)> = book
        .sheets_metadata()
        .iter()
        .map(|s| (s.name.clone(), s.visible == calamine::SheetVisible::Visible))
        .collect();
    if metas.len() > caps.max_sheets {
        return Err(FormulaReadError::TooLarge);
    }
    let mut out = Vec::new();
    let mut total = 0usize;
    let mut spent = 0usize;
    for (name, visible) in metas {
        let mut reader = book
            .worksheet_cells_reader(&name)
            .map_err(|_| FormulaReadError::Malformed)?;
        let mut cells = Vec::new();
        // The metadata form never expands a shared formula, so no index from the file sizes memory.
        while let Some(c) = reader
            .next_cell_with_formula_metadata()
            .map_err(|_| FormulaReadError::Malformed)?
        {
            if c.pos.0 >= caps.max_rows {
                return Err(FormulaReadError::TooManyRows);
            }
            if c.pos.1 >= caps.max_cols {
                return Err(FormulaReadError::TooManyColumns);
            }
            let shared = matches!(
                c.formula,
                Some(XlsxFormulaMetadata::Shared { .. })
                    | Some(XlsxFormulaMetadata::SharedDerived { .. })
            );
            let formula = match c.formula {
                Some(XlsxFormulaMetadata::Normal { formula })
                | Some(XlsxFormulaMetadata::Shared { formula, .. }) => Some(formula),
                // A derived cell of a shared formula: a formula whose text is not expanded.
                Some(_) => Some(String::new()),
                None => None,
            };
            if matches!(c.value, DataRef::Empty) && formula.is_none() {
                continue;
            }
            if formula.as_deref().is_some_and(has_external_ref) {
                return Err(FormulaReadError::ExternalLinks);
            }
            total += 1;
            if total > caps.max_cells {
                return Err(FormulaReadError::TooLarge);
            }
            // Before value_text copies a shared string once for every cell that uses it.
            charge(text_of(&c.value).unwrap_or(""), &mut spent, caps)?;
            charge(formula.as_deref().unwrap_or(""), &mut spent, caps)?;
            cells.push(FormulaCell {
                row: c.pos.0,
                col: c.pos.1,
                value: value_text(&c.value),
                kind: value_kind(&c.value),
                formula,
                shared,
            });
        }
        out.push(FormulaSheet {
            name,
            visible,
            cells,
        });
    }
    Ok(out)
}
