use hq_convert::ingest::FormulaSheet;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ReadError;
use crate::publish::ColumnSpec;

/// The hidden sheet that says a workbook is one HQ published.
pub const MARKER_SHEET: &str = "_hq";
/// First line of the marker sheet; the number changes when the layout rules do.
pub const MARKER_MAGIC: &str = "hq-exchange/1";

/// What the hidden sheet holds: which published file this is and which columns it was published with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    /// 32 lowercase hex characters, chosen by the caller.
    pub file_id: String,
    /// See [`layout_sha256`].
    pub layout_sha256: String,
}

pub(crate) fn valid_file_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A hash of the header, type and owner of every column in order, so a renamed, moved or
/// re-owned column is a different layout.
pub fn layout_sha256(columns: &[ColumnSpec]) -> String {
    let mut h = Sha256::new();
    h.update(MARKER_MAGIC.as_bytes());
    for c in columns {
        h.update(b"\n");
        h.update(c.header.as_bytes());
        h.update([0]);
        h.update(c.ty.as_bytes());
        h.update([0]);
        h.update(match c.owner {
            crate::Owner::Hq => b"hq".as_slice(),
            crate::Owner::Person => b"person".as_slice(),
        });
    }
    hex::encode(h.finalize())
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The marker on the hidden sheet, or `NotOurs` when the sheet is missing, visible or malformed.
pub(crate) fn marker_of(sheets: &[FormulaSheet]) -> Result<Marker, ReadError> {
    let sheet = sheets
        .iter()
        .find(|s| s.name == MARKER_SHEET && !s.visible)
        .ok_or(ReadError::NotOurs)?;
    let line = |row: u32| {
        sheet
            .cells
            .iter()
            .find(|c| c.row == row && c.col == 0)
            .map(|c| c.value.as_str())
    };
    if line(0) != Some(MARKER_MAGIC) {
        return Err(ReadError::NotOurs);
    }
    match (line(1), line(2)) {
        (Some(id), Some(layout)) if valid_file_id(id) && is_sha256_hex(layout) => Ok(Marker {
            file_id: id.to_string(),
            layout_sha256: layout.to_string(),
        }),
        _ => Err(ReadError::NotOurs),
    }
}

/// The publish id on the hidden sheet (line four), if there is one.
pub(crate) fn publish_id_of(sheets: &[FormulaSheet]) -> Option<String> {
    let sheet = sheets
        .iter()
        .find(|s| s.name == MARKER_SHEET && !s.visible)?;
    sheet
        .cells
        .iter()
        .find(|c| c.row == 3 && c.col == 0)
        .map(|c| c.value.clone())
        .filter(|v| valid_file_id(v))
}
