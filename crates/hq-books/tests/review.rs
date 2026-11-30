//! The review list, bulk confirm, confirm one and edit draft.

mod common;

use chrono::NaiveDate;
use common::*;
use hq_books::{
    Books, Currency, CustomerId, DraftPatch, Error, Kind, MAX_BULK, NewRow, RowId, Skip, Status,
};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::HashSet;

fn books() -> (tempfile::TempDir, Books, CustomerId) {
    let d = tempfile::tempdir().unwrap();
    let b = Books::new(d.path());
    b.init(&Currency::default()).unwrap();
    let c = b.add_customer("Zed Example").unwrap();
    (d, b, c)
}

fn ledger(d: &tempfile::TempDir) -> String {
    std::fs::read_to_string(d.path().join("_data/books/ledger.md")).unwrap()
}

fn flagged(c: CustomerId, amount: i64) -> NewRow {
    NewRow {
        unsure: true,
        ..new_row(c, Kind::Agreed, amount, Status::Draft)
    }
}

fn status_of(b: &Books, id: RowId) -> Status {
    b.rows()
        .unwrap()
        .iter()
        .find(|r| r.id == id)
        .unwrap()
        .status
}

/// Drafts with payments and corrections hanging off flagged and clear rows, in random shapes.
fn seed_tree(rng: &mut StdRng, b: &Books, c: CustomerId) {
    let flag = |rng: &mut StdRng| rng.gen_bool(0.4);
    let mut bases = Vec::new();
    for _ in 0..rng.gen_range(1..6) {
        let n = NewRow {
            unsure: flag(rng),
            ..new_row(c, Kind::Agreed, rng.gen_range(100..9_999), Status::Draft)
        };
        bases.push(b.add_row(n).unwrap());
    }
    for _ in 0..rng.gen_range(0..6) {
        let against = bases[rng.gen_range(0..bases.len())];
        let n = NewRow {
            unsure: flag(rng),
            ..payment(c, rng.gen_range(100..500), against, Status::Draft)
        };
        b.add_row(n).unwrap();
    }
    // Small deltas, at most three per original, so no set can overdraw and fail as a whole.
    for _ in 0..rng.gen_range(0..6) {
        let rows = b.rows().unwrap();
        let originals: Vec<&hq_books::Row> = rows.iter().filter(|r| r.corrects.is_none()).collect();
        let target = originals[rng.gen_range(0..originals.len())];
        let fixes = rows
            .iter()
            .filter(|r| r.corrects == Some(target.id))
            .count();
        if fixes >= 3 {
            continue;
        }
        let n = NewRow {
            unsure: flag(rng),
            ..correction(target, -rng.gen_range(1..=10), Status::Draft)
        };
        b.add_row(n).unwrap();
    }
}

#[test]
fn bulk_confirm_never_confirms_a_flagged_draft_or_a_dependent_of_an_unconfirmed_row() {
    for seed in 0..500u64 {
        let mut rng = StdRng::seed_from_u64(seed);
        let (_d, b, c) = books();
        seed_tree(&mut rng, &b, c);
        let rows = b.rows().unwrap();
        let mut ids: Vec<RowId> = rows
            .iter()
            .filter(|_| rng.gen_bool(0.7))
            .map(|r| r.id)
            .collect();
        ids.push(RowId(900));
        if let Some(first) = ids.first().copied() {
            ids.push(first);
        }
        // Every flagged id is always asked for.
        ids.extend(rows.iter().filter(|r| r.unsure).map(|r| r.id));
        let out = b.confirm_bulk(&ids).unwrap();
        let after = b.rows().unwrap();
        let state: std::collections::HashMap<RowId, Status> =
            after.iter().map(|r| (r.id, r.status)).collect();
        for r in &after {
            if r.unsure {
                assert_eq!(r.status, Status::Draft, "seed {seed}");
            }
            if r.status == Status::Confirmed {
                for dep in [r.corrects, r.against].into_iter().flatten() {
                    assert_eq!(state[&dep], Status::Confirmed, "seed {seed}: {}", r.id);
                }
            }
        }
        let asked: HashSet<RowId> = ids.iter().copied().collect();
        for id in &out.confirmed {
            let before = rows.iter().find(|r| r.id == *id).unwrap();
            assert!(asked.contains(id) && !before.unsure && before.status == Status::Draft);
        }
        assert_eq!(
            out.confirmed.len() + out.skipped.len(),
            ids.len(),
            "seed {seed}"
        );
    }
}

#[test]
fn bulk_confirm_reports_every_skip_with_a_reason() {
    let (_d, b, c) = books();
    let clear = b
        .add_row(new_row(c, Kind::Agreed, 10, Status::Draft))
        .unwrap();
    let done = b
        .seed(new_row(c, Kind::Agreed, 20, Status::Confirmed))
        .unwrap();
    let flag = b.add_row(flagged(c, 30)).unwrap();
    let out = b
        .confirm_bulk(&[flag, RowId(99), done, clear, clear])
        .unwrap();
    assert_eq!(out.confirmed, vec![clear]);
    assert_eq!(
        out.skipped,
        vec![
            (flag, Skip::Unsure),
            (RowId(99), Skip::Unknown),
            (done, Skip::AlreadyConfirmed),
            (clear, Skip::Duplicate),
        ]
    );
}

#[test]
fn bulk_confirm_is_all_or_nothing() {
    let (d, b, c) = books();
    let orig = b
        .seed(new_row(c, Kind::Agreed, 100, Status::Confirmed))
        .unwrap();
    let o = b.rows().unwrap().remove(0);
    let a = b.add_row(correction(&o, -80, Status::Draft)).unwrap();
    let a2 = b.add_row(correction(&o, -50, Status::Draft)).unwrap();
    let other = b
        .add_row(new_row(c, Kind::Agreed, 5, Status::Draft))
        .unwrap();
    let _ = orig;
    let before = ledger(&d);
    assert!(matches!(
        b.confirm_bulk(&[a, a2, other]),
        Err(Error::NegativeResult(_))
    ));
    assert_eq!(ledger(&d), before);
    assert_eq!(status_of(&b, other), Status::Draft);
}

#[test]
fn too_many_ids_is_refused_before_any_read() {
    let d = tempfile::tempdir().unwrap();
    let ids = vec![RowId(1); MAX_BULK + 1];
    assert!(matches!(
        Books::new(d.path()).confirm_bulk(&ids),
        Err(Error::TooMany)
    ));
    assert!(Books::new(d.path()).confirm_bulk(&ids[..MAX_BULK]).is_ok());
}

#[test]
fn bulk_confirm_orders_a_correction_after_its_target() {
    let (_d, b, c) = books();
    // The correction is added first in the batch, so it has the lower id.
    let o = hq_books::Row {
        id: RowId(2),
        source: "manual".into(),
        status: Status::Draft,
        kind: Kind::Agreed,
        customer: c,
        date: date(),
        amount: 100,
        against: None,
        corrects: None,
        unsure: false,
    };
    let ids = b
        .add_rows(&[
            correction(&o, -10, Status::Draft),
            new_row(c, Kind::Agreed, 100, Status::Draft),
        ])
        .unwrap();
    let out = b.confirm_bulk(&[ids[0], ids[1]]).unwrap();
    assert_eq!(out.confirmed, ids);
}

#[test]
fn a_dependent_of_an_unconfirmed_row_is_skipped_never_written() {
    let (_d, b, c) = books();
    let flag = b.add_row(flagged(c, 100)).unwrap();
    let o = b.rows().unwrap().remove(0);
    let fix = b.add_row(correction(&o, -10, Status::Draft)).unwrap();
    let pay = b.add_row(payment(c, 5, flag, Status::Draft)).unwrap();
    let clear = b
        .add_row(new_row(c, Kind::Agreed, 7, Status::Draft))
        .unwrap();
    let out = b.confirm_bulk(&[flag, fix, pay, clear]).unwrap();
    assert_eq!(out.confirmed, vec![clear]);
    assert_eq!(
        out.skipped,
        vec![
            (flag, Skip::Unsure),
            (fix, Skip::TargetNotConfirmed),
            (pay, Skip::AgreementNotConfirmed)
        ]
    );
    // A payment and its draft agreement in one batch go together.
    let ag = b
        .add_row(new_row(c, Kind::Agreed, 50, Status::Draft))
        .unwrap();
    let p2 = b.add_row(payment(c, 5, ag, Status::Draft)).unwrap();
    assert_eq!(b.confirm_bulk(&[p2, ag]).unwrap().confirmed, vec![ag, p2]);
}

#[test]
fn a_stale_list_cannot_confirm_a_row_flagged_after_listing() {
    let (_d, b, c) = books();
    let id = b
        .add_row(new_row(c, Kind::Agreed, 10, Status::Draft))
        .unwrap();
    let listed: Vec<RowId> = b
        .review_list()
        .unwrap()
        .clear
        .iter()
        .map(|v| v.id)
        .collect();
    b.edit_draft(
        id,
        DraftPatch {
            unsure: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    let out = b.confirm_bulk(&listed).unwrap();
    assert!(out.confirmed.is_empty());
    assert_eq!(out.skipped, vec![(id, Skip::Unsure)]);
}

#[test]
fn a_confirmed_row_is_locked() {
    let (d, b, c) = books();
    let id = b
        .add_row(new_row(c, Kind::Agreed, 10, Status::Draft))
        .unwrap();
    b.confirm_one(id).unwrap();
    let before = ledger(&d);
    let day = NaiveDate::from_ymd_opt(2026, 4, 1).unwrap();
    let c2 = b.add_customer("Other").unwrap();
    let patches = [
        DraftPatch {
            date: Some(day),
            ..Default::default()
        },
        DraftPatch {
            amount: Some(5),
            ..Default::default()
        },
        DraftPatch {
            customer: Some(c2),
            ..Default::default()
        },
        DraftPatch {
            against: Some(None),
            ..Default::default()
        },
        DraftPatch {
            unsure: Some(true),
            ..Default::default()
        },
        DraftPatch {
            unsure: Some(false),
            ..Default::default()
        },
        DraftPatch::default(),
    ];
    for p in patches {
        assert!(matches!(b.edit_draft(id, p), Err(Error::Locked(x)) if x == id));
    }
    assert_eq!(ledger(&d), before);
}

#[test]
fn a_later_change_is_a_correction_row() {
    let (d, b, c) = books();
    let id = b
        .add_row(new_row(c, Kind::Agreed, 1000, Status::Draft))
        .unwrap();
    b.confirm_one(id).unwrap();
    let line = |t: &str| {
        t.lines()
            .find(|l| l.contains("| r1 |"))
            .unwrap()
            .to_string()
    };
    let before = line(&ledger(&d));
    let o = b.rows().unwrap().remove(0);
    let fix = b.add_row(correction(&o, -100, Status::Draft)).unwrap();
    b.confirm_one(fix).unwrap();
    assert_eq!(line(&ledger(&d)), before);
}

#[test]
fn no_public_call_changes_or_unconfirms_a_confirmed_row() {
    let (d, b, c) = books();
    let c2 = b.add_customer("Other").unwrap();
    let agreed = b
        .seed(new_row(c, Kind::Agreed, 1000, Status::Confirmed))
        .unwrap();
    let pay = b.seed(payment(c, 100, agreed, Status::Confirmed)).unwrap();
    let o = b.rows().unwrap().remove(0);
    let fix = b.seed(correction(&o, -10, Status::Confirmed)).unwrap();
    let confirmed = [agreed, pay, fix];
    let snapshot: Vec<hq_books::Row> = b.rows().unwrap();
    let lines = |t: &str| -> Vec<String> {
        confirmed
            .iter()
            .map(|id| {
                t.lines()
                    .find(|l| l.contains(&format!("| {id} |")))
                    .unwrap()
                    .to_string()
            })
            .collect()
    };
    let snap_lines = lines(&ledger(&d));
    let check = |what: &str| {
        let now = b.rows().unwrap();
        for s in &snapshot {
            assert_eq!(now.iter().find(|r| r.id == s.id), Some(s), "{what}");
        }
        assert_eq!(lines(&ledger(&d)), snap_lines, "{what}");
    };
    // Each public mutating call, with the confirmed rows as targets where the call takes one.
    let draft = b
        .add_row(new_row(c, Kind::Agreed, 5, Status::Draft))
        .unwrap();
    let flagged_draft = b.add_row(flagged(c, 6)).unwrap();
    let _ = b.init(&Currency::default());
    check("init");
    let _ = b.init(&Currency::new("xyz", 0).unwrap());
    check("init with another currency");
    b.add_customer("Third").unwrap();
    check("add_customer");
    b.add_row(new_row(c, Kind::Agreed, 7, Status::Draft))
        .unwrap();
    check("add_row");
    let _ = b.add_row(new_row(c, Kind::Agreed, 7, Status::Confirmed));
    check("add_row confirmed");
    b.add_rows(&[correction(&o, -1, Status::Draft)]).unwrap();
    check("add_rows");
    for id in confirmed {
        assert!(b.confirm_one(id).is_err());
        assert!(b.discard_draft(&[id]).is_err());
        assert!(b.edit_draft(id, DraftPatch::default()).is_err());
        let flag = DraftPatch {
            unsure: Some(true),
            ..Default::default()
        };
        assert!(b.edit_draft(id, flag).is_err());
        let amount = DraftPatch {
            amount: Some(1),
            ..Default::default()
        };
        assert!(b.edit_draft(id, amount).is_err());
        let moved = DraftPatch {
            customer: Some(c2),
            ..Default::default()
        };
        assert!(b.edit_draft(id, moved).is_err());
        check("calls aimed at a confirmed row");
    }
    let out = b.confirm_bulk(&[agreed, pay, fix, RowId(99)]).unwrap();
    assert!(out.confirmed.is_empty());
    check("confirm_bulk on confirmed ids");
    b.edit_draft(
        draft,
        DraftPatch {
            amount: Some(9),
            ..Default::default()
        },
    )
    .unwrap();
    check("edit_draft on a draft");
    b.confirm_one(flagged_draft).unwrap();
    check("confirm_one on a flagged draft");
    let all: Vec<RowId> = b.rows().unwrap().iter().map(|r| r.id).collect();
    b.confirm_bulk(&all).unwrap();
    check("confirm_bulk on everything");
    let rest: Vec<RowId> = b.drafts().unwrap().iter().map(|r| r.id).collect();
    assert!(rest.is_empty());
    assert_eq!(b.discard_draft(&[]).unwrap(), 0);
    check("discard_draft with nothing");
    // Only the customer's removal may take a confirmed row, and that is the data-rights path.
    b.remove_customer(c).unwrap();
    assert!(b.rows().unwrap().iter().all(|r| r.customer != c));
}

fn seed(b: &Books, c: CustomerId, n: usize, unsure: usize) {
    for i in 0..n {
        let day = NaiveDate::from_ymd_opt(2026, 1, 1 + (n - i) as u32 % 28).unwrap();
        b.add_row(NewRow {
            date: day,
            unsure: i < unsure,
            ..new_row(c, Kind::Agreed, 100 + i as i64, Status::Draft)
        })
        .unwrap();
    }
}

fn ordered(v: &[hq_books::DraftView]) -> bool {
    v.windows(2)
        .all(|w| (w[0].date, w[0].id) <= (w[1].date, w[1].id))
}

#[test]
fn list_has_zero_rows() {
    let (_d, b, c) = books();
    assert!(b.review_list().unwrap().is_empty());
    b.seed(new_row(c, Kind::Agreed, 1, Status::Confirmed))
        .unwrap();
    assert_eq!(b.review_list().unwrap().total(), 0);
    let none = tempfile::tempdir().unwrap();
    assert!(Books::new(none.path()).review_list().unwrap().is_empty());
}

#[test]
fn list_has_one_row() {
    let (_d, b, c) = books();
    seed(&b, c, 1, 0);
    let l = b.review_list().unwrap();
    assert_eq!((l.unsure.len(), l.clear.len(), l.total()), (0, 1, 1));
}

#[test]
fn list_has_fifty_rows() {
    let (_d, b, c) = books();
    seed(&b, c, 50, 7);
    let l = b.review_list().unwrap();
    assert_eq!((l.unsure.len(), l.clear.len(), l.total()), (7, 43, 50));
    assert!(l.unsure.iter().all(|v| v.unsure) && l.clear.iter().all(|v| !v.unsure));
    assert!(ordered(&l.unsure) && ordered(&l.clear));
}

#[test]
fn list_never_prints_a_name_in_debug() {
    let (_d, b, c) = books();
    seed(&b, c, 3, 1);
    let l = b.review_list().unwrap();
    assert_eq!(l.clear[0].customer_name, "Zed Example");
    let text = format!("{l:?}");
    assert!(!text.contains("Zed") && !text.contains("Example"));
}

#[test]
fn confirm_one_confirms_a_flagged_draft_only_by_exact_id() {
    let (d, b, c) = books();
    let a = b.add_row(flagged(c, 10)).unwrap();
    let other = b.add_row(flagged(c, 20)).unwrap();
    let clear = b
        .add_row(new_row(c, Kind::Agreed, 30, Status::Draft))
        .unwrap();
    assert_eq!(b.confirm_one(a).unwrap(), a);
    assert_eq!(status_of(&b, a), Status::Confirmed);
    assert!(!b.rows().unwrap()[0].unsure);
    assert_eq!(status_of(&b, other), Status::Draft);
    assert_eq!(status_of(&b, clear), Status::Draft);
    assert!(b.rows().unwrap()[1].unsure);
    assert!(ledger(&d).contains("| unsure |"));
}

#[test]
fn edit_draft_changes_cells_and_validates_the_whole_set() {
    let (d, b, c) = books();
    let id = b
        .add_row(new_row(c, Kind::Agreed, 1000, Status::Draft))
        .unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 5, 9).unwrap();
    let row = b
        .edit_draft(
            id,
            DraftPatch {
                date: Some(day),
                amount: Some(2500),
                unsure: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!((row.date, row.amount, row.unsure), (day, 2500, true));
    assert!(ledger(&d).contains("| unsure | 25.00 |"));
    b.edit_draft(
        id,
        DraftPatch {
            unsure: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!b.rows().unwrap()[0].unsure);
    let before = ledger(&d);
    assert!(matches!(
        b.edit_draft(
            id,
            DraftPatch {
                amount: Some(-1),
                ..Default::default()
            }
        ),
        Err(Error::BadInput(_))
    ));
    assert!(matches!(
        b.edit_draft(
            id,
            DraftPatch {
                customer: Some(CustomerId(9)),
                ..Default::default()
            }
        ),
        Err(Error::UnknownCustomer(_))
    ));
    assert!(matches!(
        b.edit_draft(RowId(9), DraftPatch::default()),
        Err(Error::UnknownRow(_))
    ));
    assert_eq!(ledger(&d), before);
}
