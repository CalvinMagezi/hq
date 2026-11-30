//! The ledger's types. A row is never edited once confirmed: a mistake is a new row that points at
//! it through `corrects`.

use crate::error::Error;
use chrono::NaiveDate;
use std::fmt;

macro_rules! numbered_id {
    ($name:ident, $prefix:literal) => {
        /// A stable number with a letter in front. Never reused, even after a removal.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u64);

        impl $name {
            /// `r12` style text; leading zeros, signs and a zero are refused so one id has one spelling.
            pub fn parse(text: &str) -> Option<Self> {
                let digits = text.strip_prefix($prefix)?;
                let ok = !digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit());
                if !ok {
                    return None;
                }
                digits.parse().ok().map(Self)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}{}", $prefix, self.0)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(self, f)
            }
        }
    };
}

numbered_id!(RowId, "r");
numbered_id!(CustomerId, "c");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Waiting for the owner. Never counted.
    Draft,
    Confirmed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Draft => "draft",
            Status::Confirmed => "confirmed",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "draft" => Some(Status::Draft),
            "confirmed" => Some(Status::Confirmed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An amount a customer owes, for example the price of a job. Instalments are paid against it.
    Agreed,
    /// Money received, normally one instalment `against` an agreed row.
    Payment,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Agreed => "agreed",
            Kind::Payment => "payment",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "agreed" => Some(Kind::Agreed),
            "payment" => Some(Kind::Payment),
            _ => None,
        }
    }
}

/// One line of the ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: RowId,
    /// Where the row came from, such as `manual`. A short tag, never a name.
    pub source: String,
    pub status: Status,
    pub kind: Kind,
    pub customer: CustomerId,
    pub date: NaiveDate,
    /// Minor units. An original is above zero. A correction is a signed change to its target.
    pub amount: i64,
    /// The agreed row an instalment is paid against.
    pub against: Option<RowId>,
    /// Set on a correction: the original row it fixes.
    pub corrects: Option<RowId>,
    /// The row was read with doubt (for example a blurry source). An unsure row cannot be confirmed.
    pub unsure: bool,
}

/// What a caller supplies; the id is assigned on write. Every row enters as a draft: a row with
/// `Status::Confirmed` is refused, and `confirm_bulk` or `confirm_one` is the only way to confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRow {
    pub source: String,
    pub status: Status,
    pub kind: Kind,
    pub customer: CustomerId,
    pub date: NaiveDate,
    pub amount: i64,
    pub against: Option<RowId>,
    pub corrects: Option<RowId>,
    /// Defaults to false; see [`Row::unsure`].
    pub unsure: bool,
}

impl NewRow {
    /// A row must be a draft. A source is 1 to 40 of `a-z 0-9 _ . : -`, so it can never carry a person's text.
    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.status == Status::Confirmed {
            return Err(Error::BadInput("status"));
        }
        let ok = (1..=40).contains(&self.source.len())
            && self
                .source
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.:-".contains(&b));
        if ok {
            Ok(())
        } else {
            Err(Error::BadInput("source"))
        }
    }
}

/// A customer the ledger links to. The name is the only personal text the crate stores.
#[derive(Clone, PartialEq, Eq)]
pub struct Customer {
    pub id: CustomerId,
    pub name: String,
}

// A name must not reach a log through `{:?}`.
impl fmt::Debug for Customer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Customer")
            .field("id", &self.id)
            .field("name", &"<redacted>")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_have_one_spelling() {
        assert_eq!(RowId::parse("r12"), Some(RowId(12)));
        for bad in [
            "r0",
            "r012",
            "r-1",
            "r+1",
            "c1",
            "r",
            "r1 ",
            "R1",
            "r99999999999999999999",
        ] {
            assert_eq!(RowId::parse(bad), None, "{bad}");
        }
        assert_eq!(CustomerId(3).to_string(), "c3");
    }

    #[test]
    fn a_customer_name_stays_out_of_debug_output() {
        let c = Customer {
            id: CustomerId(1),
            name: "Secret Name".into(),
        };
        assert!(!format!("{c:?}").contains("Secret"));
    }
}
