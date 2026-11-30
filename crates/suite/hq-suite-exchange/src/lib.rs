//! Spreadsheet exchange, the part with no I/O: what HQ publishes, the marker that says a file is
//! HQ's, the snapshot taken from the published bytes, and the check that an existing file is one
//! HQ published.
//!
//! Read back compares a returned workbook with the snapshot (`read_back`). Nothing in this crate touches a file, the clock or
//! the network; the adapter does that. A snapshot holds the text of the rows, so no type here
//! prints it through `Debug` and no error carries it.

mod diff;
mod error;
mod marker;
mod publish;
mod snapshot;

pub use diff::{Change, MAX_CHANGES, ReadBack, normalise_formula, read_back};
pub use error::{ExchangeError, ReadError};
pub use marker::{MARKER_MAGIC, MARKER_SHEET, Marker, layout_sha256};
pub use publish::{ColumnSpec, ExchangeRow, ExchangeSpec, Owner, write_exchange};
pub use snapshot::{
    SCHEMA_VERSION, SnapCell, SnapRow, Snapshot, exchange_limits, recognise, sha256_hex,
    snapshot_of,
};
