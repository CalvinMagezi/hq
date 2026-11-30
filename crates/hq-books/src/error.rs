//! Every way a write can be refused. Variants carry ids and line numbers, never a name or text a
//! person typed, so an error is safe to log or show a model.

use crate::model::{CustomerId, RowId};
use std::fmt;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// A field a caller supplied is not acceptable; the text says which field, never its value.
    BadInput(&'static str),
    /// The note on disk cannot be read as a ledger; nothing is guessed.
    BadNote {
        line: usize,
        reason: &'static str,
    },
    DuplicateId(RowId),
    /// A correction names a row that does not exist.
    MissingTarget {
        row: RowId,
        target: RowId,
    },
    /// A correction points at itself or at a chain that comes back round.
    Cycle(RowId),
    /// A correction points at another correction. Fix the original again instead.
    CorrectsCorrection(RowId),
    /// A correction differs from its target in kind, customer or agreement.
    Mismatch(RowId),
    /// A confirmed correction of a row that is still a draft.
    UnconfirmedTarget(RowId),
    /// The original plus its confirmed corrections would go below zero.
    NegativeResult(RowId),
    /// `against` is missing, is not an agreed original, or belongs to another customer.
    BadAgreement(RowId),
    /// A confirmed payment points at an agreement that is still a draft.
    UnconfirmedAgreement(RowId),
    /// A row that is not a draft cannot be discarded.
    NotDraft(RowId),
    /// A row cannot be discarded while another row points at it.
    HasDependents(RowId),
    /// The books were never set up (`init`), or one of the two notes is missing.
    NotInitialised,
    /// A path under `_data/books` is a symbolic link; nothing is read or written through it.
    Symlink,
    /// A confirmed row marked unsure. The owner clears the doubt before confirming.
    UnsureConfirmed(RowId),
    /// A confirmed row is never edited: make a correction row instead.
    Locked(RowId),
    /// A bulk request named more rows than one call takes.
    TooMany,
    /// Money arithmetic left the range a spreadsheet can add exactly.
    Overflow,
    UnknownRow(RowId),
    UnknownCustomer(CustomerId),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "io: {}", e.kind()),
            Error::BadInput(what) => write!(f, "bad {what}"),
            Error::BadNote { line, reason } => write!(f, "note line {line}: {reason}"),
            Error::DuplicateId(id) => write!(f, "row id {id} is used twice"),
            Error::MissingTarget { row, target } => {
                write!(f, "row {row} corrects {target}, which does not exist")
            }
            Error::Cycle(id) => write!(f, "row {id} is part of a correction cycle"),
            Error::CorrectsCorrection(id) => write!(f, "row {id} corrects another correction"),
            Error::Mismatch(id) => write!(f, "row {id} differs from the row it corrects"),
            Error::UnconfirmedTarget(id) => {
                write!(f, "confirmed row {id} corrects a row that is not confirmed")
            }
            Error::NegativeResult(id) => write!(f, "row {id} would take its original below zero"),
            Error::UnconfirmedAgreement(id) => {
                write!(f, "confirmed payment {id} is against a draft agreement")
            }
            Error::NotDraft(id) => write!(f, "row {id} is not a draft"),
            Error::HasDependents(id) => write!(f, "another row points at row {id}"),
            Error::NotInitialised => write!(f, "the books are not set up: run init first"),
            Error::Symlink => write!(f, "a books path is a symbolic link"),
            Error::BadAgreement(id) => write!(f, "row {id} names an agreement it cannot belong to"),
            Error::UnsureConfirmed(id) => write!(f, "confirmed row {id} is marked unsure"),
            Error::Locked(id) => write!(f, "row {id} is confirmed and cannot be edited"),
            Error::TooMany => write!(f, "too many rows in one request"),
            Error::Overflow => write!(f, "amounts too large to add exactly"),
            Error::UnknownRow(id) => write!(f, "no row {id}"),
            Error::UnknownCustomer(id) => write!(f, "no customer {id}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
