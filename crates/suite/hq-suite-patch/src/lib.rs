//! Changing Excel, Word and PowerPoint files made somewhere else, in place: only what a change
//! names is written again, and every other part of the file is copied byte for byte. Bytes in,
//! bytes out; files and the vault come in through the adapter (`crates/suite/CLAUDE.md`).

mod opc;
mod recalc;
mod runs;
mod text;
mod xlsx;

pub use text::{
    MAX_TEXT_CHANGES, PatchedText, TextBlock, TextChange, TextFile, patch_text, read_text,
};
pub use xlsx::{CellChange, MAX_CHANGES, NewValue, Patched, parse_cell, patch_workbook};

/// Why a change was not made. Nothing is written when one is returned.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PatchError {
    #[error("that file cannot be changed here: {0}")]
    Unreadable(String),
    #[error("there is no tab called `{0}`")]
    NoSheet(String),
    #[error("`{0}` is not a cell, write it like B7")]
    BadCell(String),
    #[error("{0}")]
    Refused(String),
}
