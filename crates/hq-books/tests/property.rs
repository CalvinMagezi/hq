//! Totals are the confirmed rows with their corrections applied. A seeded random loop builds legal
//! ledgers through the public API and checks that two independent ways of adding agree.

mod common;

use common::*;
use hq_books::{Books, Currency, Kind, Row, RowId, Status};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::HashMap;

/// The slow way: take each confirmed original and add every confirmed correction of it.
fn effective_total(rows: &[Row], kind: Kind) -> i64 {
    let mut fixes: HashMap<RowId, i64> = HashMap::new();
    for r in rows.iter().filter(|r| r.status == Status::Confirmed) {
        if let Some(t) = r.corrects {
            *fixes.entry(t).or_insert(0) += r.amount;
        }
    }
    rows.iter()
        .filter(|r| r.corrects.is_none() && r.status == Status::Confirmed && r.kind == kind)
        .map(|r| r.amount + fixes.get(&r.id).copied().unwrap_or(0))
        .sum()
}

/// The way the Suite adds: every confirmed row of the kind, corrections included.
fn sheet_total(rows: &[Row], kind: Kind) -> i64 {
    rows.iter()
        .filter(|r| r.status == Status::Confirmed && r.kind == kind)
        .map(|r| r.amount)
        .sum()
}

#[test]
fn totals_are_confirmed_rows_with_corrections_applied() {
    for seed in 0..40u64 {
        let mut rng = StdRng::seed_from_u64(seed);
        let dir = tempfile::tempdir().unwrap();
        let b = Books::new(dir.path());
        b.init(&Currency::default()).unwrap();
        let customers: Vec<_> = (0..3)
            .map(|i| b.add_customer(&format!("c{i}")).unwrap())
            .collect();
        for _ in 0..rng.gen_range(5..30) {
            let rows = b.rows().unwrap();
            let status = if rng.gen_bool(0.6) {
                Status::Confirmed
            } else {
                Status::Draft
            };
            let pick = rng.gen_range(0..4);
            let agreed: Vec<&Row> = rows
                .iter()
                .filter(|r| r.kind == Kind::Agreed && r.corrects.is_none())
                .collect();
            let attempt = match pick {
                0 | 1 => Some(new_row(
                    customers[rng.gen_range(0..3)],
                    Kind::Agreed,
                    rng.gen_range(1..100_000),
                    status,
                )),
                2 if !agreed.is_empty() => {
                    let a = agreed[rng.gen_range(0..agreed.len())];
                    Some(payment(a.customer, rng.gen_range(1..50_000), a.id, status))
                }
                _ if !rows.is_empty() => {
                    let r = &rows[rng.gen_range(0..rows.len())];
                    Some(correction(r, rng.gen_range(-30_000..30_000), status))
                }
                _ => None,
            };
            // Illegal picks are refused by the rules; the loop only keeps what they allow.
            if let Some(n) = attempt {
                let _ = b.seed(n);
            }
            if rng.gen_bool(0.2) && !rows.is_empty() {
                let ids: Vec<RowId> = rows
                    .iter()
                    .filter(|_| rng.gen_bool(0.3))
                    .map(|r| r.id)
                    .collect();
                let _ = b.confirm_bulk(&ids);
            }
        }
        let rows = b.rows().unwrap();
        for kind in [Kind::Agreed, Kind::Payment] {
            assert_eq!(
                effective_total(&rows, kind),
                sheet_total(&rows, kind),
                "seed {seed}"
            );
        }
        assert!(rows.iter().filter(|r| r.status == Status::Draft).all(|d| {
            // A draft never moves a total: removing every draft changes nothing.
            let without: Vec<Row> = rows.iter().filter(|r| r.id != d.id).cloned().collect();
            effective_total(&without, d.kind) == effective_total(&rows, d.kind)
        }));
    }
}
