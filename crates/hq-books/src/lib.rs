//! Local-only small business ledger. No network, no model, no index: see the manifest.

pub mod error;
pub mod model;
pub mod money;
pub mod review;
pub mod rules;
pub mod store;

mod cell;
mod note;

pub use error::Error;
pub use model::{Customer, CustomerId, Kind, NewRow, Row, RowId, Status};
pub use money::Currency;
pub use review::{Confirmed, DraftPatch, DraftView, MAX_BULK, ReviewList, Skip};
pub use store::{Books, EXCHANGE_REL, Removal, RemovalStage};
