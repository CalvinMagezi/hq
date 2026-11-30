#![allow(dead_code)]
use chrono::NaiveDate;
use hq_books::{CustomerId, Kind, NewRow, RowId, Status};

pub fn date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()
}

pub fn new_row(customer: CustomerId, kind: Kind, amount: i64, status: Status) -> NewRow {
    NewRow {
        source: "manual".into(),
        status,
        kind,
        customer,
        date: date(),
        amount,
        against: None,
        corrects: None,
        unsure: false,
    }
}

pub fn payment(customer: CustomerId, amount: i64, against: RowId, status: Status) -> NewRow {
    NewRow {
        against: Some(against),
        ..new_row(customer, Kind::Payment, amount, status)
    }
}

pub fn correction(of: &hq_books::Row, delta: i64, status: Status) -> NewRow {
    NewRow {
        corrects: Some(of.id),
        against: of.against,
        ..new_row(of.customer, of.kind, delta, status)
    }
}

/// Test seeding: a row is added as a draft, then confirmed the only way the library allows. A
/// failed confirm takes the draft back out, so a refused seed leaves the ledger as it was.
pub trait Seed {
    fn seed(&self, n: NewRow) -> Result<RowId, hq_books::Error>;
}

impl Seed for hq_books::Books {
    fn seed(&self, n: NewRow) -> Result<RowId, hq_books::Error> {
        let want = n.status;
        let id = self.add_row(NewRow {
            status: Status::Draft,
            ..n
        })?;
        if want == Status::Confirmed
            && let Err(e) = self.confirm_one(id)
        {
            self.discard_draft(&[id])?;
            return Err(e);
        }
        Ok(id)
    }
}
