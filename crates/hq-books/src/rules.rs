//! What makes a set of rows a legal ledger. Run on the whole set before every write, so a bad batch
//! changes nothing. Totals for display are the Suite's job; this only refuses what cannot add up.
//!
//! Corrections:
//! - A correction is a new row with `corrects` set. Its amount is a signed change to the target,
//!   and it has the target's kind, customer and agreement.
//! - A correction of a correction is refused: correct the original again instead.
//! - A draft correction is allowed anywhere and counts for nothing until confirmed. A confirmed
//!   correction needs a confirmed target.
//! - An original may have any number of corrections. It plus all its confirmed corrections stays
//!   at or above zero.
//! - A confirmed payment may not point at an agreement that is still a draft.
//! - A missing target, a self-pointing row and any cycle are refused.

use crate::error::Error;
use crate::model::{Kind, Row, RowId, Status};
use crate::money::{MAX_MINOR, MAX_TOTAL};
use std::collections::HashMap;

pub fn validate(rows: &[Row]) -> Result<(), Error> {
    let mut by_id: HashMap<RowId, &Row> = HashMap::with_capacity(rows.len());
    for r in rows {
        if by_id.insert(r.id, r).is_some() {
            return Err(Error::DuplicateId(r.id));
        }
    }
    for r in rows {
        if r.unsure && r.status == Status::Confirmed {
            return Err(Error::UnsureConfirmed(r.id));
        }
        check_amount(r)?;
    }
    for r in rows {
        check_cycle(r, &by_id, rows.len())?;
    }
    let confirmed_fixes = confirmed_fix_sums(rows)?;
    for r in rows {
        if let Some(t) = r.corrects {
            check_correction(r, t, &by_id, &confirmed_fixes)?;
        }
        check_against(r, &by_id)?;
    }
    check_total(rows)
}

/// What the confirmed corrections add up to, per original.
fn confirmed_fix_sums(rows: &[Row]) -> Result<HashMap<RowId, i64>, Error> {
    let mut sums: HashMap<RowId, i64> = HashMap::new();
    for r in rows.iter().filter(|r| r.status == Status::Confirmed) {
        if let Some(t) = r.corrects {
            let sum = sums.entry(t).or_insert(0);
            *sum = sum.checked_add(r.amount).ok_or(Error::Overflow)?;
        }
    }
    Ok(sums)
}

fn check_amount(r: &Row) -> Result<(), Error> {
    let in_range = r.amount.unsigned_abs() <= MAX_MINOR.unsigned_abs();
    let ok = if r.corrects.is_some() {
        r.amount != 0 && in_range
    } else {
        r.amount > 0 && in_range
    };
    if ok {
        Ok(())
    } else {
        Err(Error::BadInput("amount"))
    }
}

fn check_cycle(r: &Row, by_id: &HashMap<RowId, &Row>, limit: usize) -> Result<(), Error> {
    let mut cur = r;
    for _ in 0..=limit {
        let Some(t) = cur.corrects else {
            return Ok(());
        };
        if t == r.id {
            return Err(Error::Cycle(r.id));
        }
        match by_id.get(&t) {
            Some(next) => cur = next,
            None => return Ok(()),
        }
    }
    Err(Error::Cycle(r.id))
}

fn check_correction(
    r: &Row,
    target: RowId,
    by_id: &HashMap<RowId, &Row>,
    confirmed_fixes: &HashMap<RowId, i64>,
) -> Result<(), Error> {
    let t = by_id
        .get(&target)
        .ok_or(Error::MissingTarget { row: r.id, target })?;
    if t.corrects.is_some() {
        return Err(Error::CorrectsCorrection(r.id));
    }
    if (t.kind, t.customer, t.against) != (r.kind, r.customer, r.against) {
        return Err(Error::Mismatch(r.id));
    }
    if r.status == Status::Confirmed && t.status != Status::Confirmed {
        return Err(Error::UnconfirmedTarget(r.id));
    }
    // A draft counts here too, so a confirm that would break the rule is caught when it is written.
    let draft_delta = if r.status == Status::Draft {
        r.amount
    } else {
        0
    };
    let total = t
        .amount
        .checked_add(confirmed_fixes.get(&target).copied().unwrap_or(0))
        .and_then(|v| v.checked_add(draft_delta));
    match total {
        Some(v) if v >= 0 => Ok(()),
        Some(_) => Err(Error::NegativeResult(r.id)),
        None => Err(Error::Overflow),
    }
}

fn check_against(r: &Row, by_id: &HashMap<RowId, &Row>) -> Result<(), Error> {
    let bad = Error::BadAgreement(r.id);
    match (r.kind, r.against) {
        (Kind::Agreed, None) => Ok(()),
        (Kind::Agreed, Some(_)) => Err(bad),
        (Kind::Payment, None) => Ok(()),
        (Kind::Payment, Some(a)) => match by_id.get(&a) {
            Some(t)
                if t.kind == Kind::Agreed && t.corrects.is_none() && t.customer == r.customer =>
            {
                if r.status == Status::Confirmed && t.status != Status::Confirmed {
                    return Err(Error::UnconfirmedAgreement(r.id));
                }
                Ok(())
            }
            _ => Err(bad),
        },
    }
}

/// Keeps the Suite's float sums exact: the sum of absolute amounts stays within `MAX_TOTAL`.
fn check_total(rows: &[Row]) -> Result<(), Error> {
    let mut sum: u64 = 0;
    for r in rows {
        sum = sum
            .checked_add(r.amount.unsigned_abs())
            .ok_or(Error::Overflow)?;
        if sum > MAX_TOTAL {
            return Err(Error::Overflow);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CustomerId;
    use chrono::NaiveDate;

    fn row(id: u64, kind: Kind, amount: i64) -> Row {
        Row {
            id: RowId(id),
            source: "manual".into(),
            status: Status::Confirmed,
            kind,
            customer: CustomerId(1),
            date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
            amount,
            against: None,
            corrects: None,
            unsure: false,
        }
    }

    fn fix(id: u64, of: u64, delta: i64) -> Row {
        Row {
            corrects: Some(RowId(of)),
            ..row(id, Kind::Agreed, delta)
        }
    }

    #[test]
    fn an_unsure_row_may_be_a_draft_but_never_confirmed() {
        let mut r = row(1, Kind::Agreed, 100);
        r.unsure = true;
        assert!(matches!(
            validate(&[r.clone()]),
            Err(Error::UnsureConfirmed(RowId(1)))
        ));
        r.status = Status::Draft;
        assert!(validate(&[r]).is_ok());
    }

    #[test]
    fn a_plain_correction_is_fine() {
        assert!(validate(&[row(1, Kind::Agreed, 1000), fix(2, 1, -250)]).is_ok());
    }

    #[test]
    fn a_correction_of_a_correction_is_refused() {
        let rows = [row(1, Kind::Agreed, 1000), fix(2, 1, -250), fix(3, 2, 50)];
        assert!(matches!(validate(&rows), Err(Error::CorrectsCorrection(_))));
    }

    #[test]
    fn a_draft_correction_is_legal_and_a_confirmed_one_of_a_draft_is_not() {
        let mut draft_fix = fix(2, 1, -250);
        draft_fix.status = Status::Draft;
        assert!(validate(&[row(1, Kind::Agreed, 1000), draft_fix.clone()]).is_ok());
        let mut draft_target = row(1, Kind::Agreed, 1000);
        draft_target.status = Status::Draft;
        assert!(matches!(
            validate(&[draft_target, fix(2, 1, -250)]),
            Err(Error::UnconfirmedTarget(_))
        ));
    }

    #[test]
    fn a_missing_target_and_cycles_are_refused() {
        assert!(matches!(
            validate(&[fix(2, 9, 5)]),
            Err(Error::MissingTarget { .. })
        ));
        assert!(matches!(validate(&[fix(1, 1, 5)]), Err(Error::Cycle(_))));
        assert!(matches!(
            validate(&[fix(1, 2, 5), fix(2, 1, 5)]),
            Err(Error::Cycle(_))
        ));
        assert!(matches!(
            validate(&[row(1, Kind::Agreed, 5), fix(2, 3, 1), fix(3, 2, 1)]),
            Err(Error::Cycle(_))
        ));
    }

    #[test]
    fn an_original_may_have_many_corrections_while_the_sum_stays_at_or_above_zero() {
        let rows = [
            row(1, Kind::Agreed, 1000),
            fix(2, 1, -50),
            fix(3, 1, -100),
            fix(4, 1, 20),
        ];
        assert!(validate(&rows).is_ok());
        let to_zero = [row(1, Kind::Agreed, 1000), fix(2, 1, -600), fix(3, 1, -400)];
        assert!(validate(&to_zero).is_ok());
        let below = [row(1, Kind::Agreed, 1000), fix(2, 1, -600), fix(3, 1, -401)];
        assert!(matches!(validate(&below), Err(Error::NegativeResult(_))));
        let mut draft = fix(3, 1, -401);
        draft.status = Status::Draft;
        let drafts = [row(1, Kind::Agreed, 1000), fix(2, 1, -600), draft];
        assert!(matches!(validate(&drafts), Err(Error::NegativeResult(_))));
    }

    #[test]
    fn a_confirmed_payment_needs_a_confirmed_agreement_and_overpayment_is_allowed() {
        let mut agreed = row(1, Kind::Agreed, 1000);
        agreed.status = Status::Draft;
        let mut pay = row(2, Kind::Payment, 400);
        pay.against = Some(RowId(1));
        assert!(matches!(
            validate(&[agreed.clone(), pay.clone()]),
            Err(Error::UnconfirmedAgreement(RowId(2)))
        ));
        pay.status = Status::Draft;
        assert!(validate(&[agreed, pay.clone()]).is_ok());
        let mut over = row(3, Kind::Payment, 5000);
        over.against = Some(RowId(1));
        assert!(validate(&[row(1, Kind::Agreed, 1000), pay, over]).is_ok());
    }

    #[test]
    fn a_correction_cannot_take_a_row_below_zero_or_change_its_kind() {
        assert!(matches!(
            validate(&[row(1, Kind::Agreed, 100), fix(2, 1, -101)]),
            Err(Error::NegativeResult(_))
        ));
        let mut wrong_kind = fix(2, 1, 5);
        wrong_kind.kind = Kind::Payment;
        assert!(matches!(
            validate(&[row(1, Kind::Agreed, 100), wrong_kind]),
            Err(Error::Mismatch(_))
        ));
    }

    #[test]
    fn instalments_must_name_an_agreed_original_of_the_same_customer() {
        let agreed = row(1, Kind::Agreed, 1000);
        let mut pay = row(2, Kind::Payment, 400);
        pay.against = Some(RowId(1));
        assert!(validate(&[agreed.clone(), pay.clone()]).is_ok());
        pay.against = Some(RowId(7));
        assert!(matches!(
            validate(&[agreed.clone(), pay.clone()]),
            Err(Error::BadAgreement(_))
        ));
        pay.against = Some(RowId(1));
        pay.customer = CustomerId(2);
        assert!(matches!(
            validate(&[agreed, pay]),
            Err(Error::BadAgreement(_))
        ));
    }

    #[test]
    fn amounts_are_range_and_overflow_checked() {
        assert!(validate(&[row(1, Kind::Agreed, 0)]).is_err());
        assert!(validate(&[row(1, Kind::Agreed, -5)]).is_err());
        assert!(validate(&[row(1, Kind::Agreed, i64::MAX)]).is_err());
        let rows: Vec<Row> = (1..=10).map(|i| row(i, Kind::Agreed, MAX_MINOR)).collect();
        assert!(matches!(validate(&rows), Err(Error::Overflow)));
        assert!(matches!(
            validate(&[row(1, Kind::Agreed, 5), row(1, Kind::Agreed, 5)]),
            Err(Error::DuplicateId(_))
        ));
    }
}
