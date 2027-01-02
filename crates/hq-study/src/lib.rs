//! A layout study: what was measured, what is proposed, what it would take and what it would cost.
//!
//! The study is one JSON document ([`REFERENCE`]). Everything else is worked out from it: each
//! alternative's quantities and costs ([`compute`]), the boards that draw it ([`canvas_markup`]),
//! the comparison note ([`comparison_note`]) and the list that ties model nodes to entities
//! ([`binding`]). Two rules hold everywhere. A number nobody measured or quoted stays unknown, and
//! a total with an unknown line is never shown as the whole cost. Every output carries the
//! revision it was worked out from, so an old one can be told from a current one.
//!
//! Nothing here reads a file, a socket or a clock: the date comes in from the caller.

mod bind;
mod calc;
mod change;
mod draw;
mod ekifo;
mod explain;
mod formula;
mod model;
mod report;

pub use bind::{Frame, binding};
pub use calc::{Computed, Line, Totals, Unpriced, compute, compute_all, study_revision};
pub use change::{Change, apply, record_decision, record_published, record_task, stale};
pub use draw::{canvas_markup, model_canvas};
pub use ekifo::{Export, Reading, Readings, readings};
pub use explain::{days_between, explain, inspect, task_proposal};
pub use model::{Alternative, Element, Entry, Expr, Item, Measurement, Price, Study};
pub use report::comparison_note;

/// The study's fields, for whoever writes one. Read on demand.
pub const REFERENCE: &str = include_str!("../assets/REFERENCE.md");

/// A small made-up study that uses every field.
pub const EXAMPLE: &str = include_str!("../assets/example.json");

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum StudyError {
    #[error("the study does not read: {0}")]
    Read(String),
    #[error("{0}")]
    Invalid(String),
}

impl StudyError {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        StudyError::Invalid(message.into())
    }
}

#[cfg(test)]
mod tests;
