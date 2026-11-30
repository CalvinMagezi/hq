//! Spreadsheet exchange, the part with no I/O: what HQ publishes, the marker that says a file is
//! HQ's, the snapshot taken from the published bytes, and the check that an existing file is one
//! HQ published.
//!
//! Reading back and the diff are not here yet. Nothing in this crate touches a file, the clock or
//! the network; the adapter does that. A snapshot holds the text of the rows, so no type here
//! prints it through `Debug` and no error carries it.

mod error;
mod marker;
mod publish;
mod snapshot;

pub use error::{ExchangeError, ReadError};
pub use marker::{MARKER_MAGIC, MARKER_SHEET, Marker, layout_sha256};
pub use publish::{ColumnSpec, ExchangeRow, ExchangeSpec, Owner, write_exchange};
pub use snapshot::{
    SCHEMA_VERSION, SnapCell, SnapRow, Snapshot, exchange_limits, recognise, sha256_hex,
    snapshot_of,
};
