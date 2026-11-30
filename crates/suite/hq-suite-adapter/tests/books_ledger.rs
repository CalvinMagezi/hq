//! The books are hqmd notes the Suite computes. This proves the Suite reads exactly what `hq-books`
//! writes: the right totals with corrections applied and drafts left out, an instalment balance,
//! and hostile text that stays inside its cell. Synthetic data only.

use chrono::NaiveDate;
use hq_books::{Books, Currency, CustomerId, Kind, NewRow, Row, RowId, Status};
use hq_suite_adapter::sheets;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

const LEDGER: &str = "_data/books/ledger.md";
const CUSTOMERS: &str = "_data/books/customers.md";

fn row(customer: CustomerId, kind: Kind, amount: i64, status: Status) -> NewRow {
    NewRow {
        source: "manual".into(),
        status,
        kind,
        customer,
        date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
        amount,
        against: None,
        corrects: None,
        unsure: false,
    }
}

/// A row is added as a draft and confirmed the one way the library allows; a refused confirm takes
/// the draft back out.
trait Seed {
    fn seed(&self, n: NewRow) -> Result<RowId, hq_books::Error>;
}

impl Seed for Books {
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

fn books(dir: &tempfile::TempDir) -> Books {
    let b = Books::new(dir.path());
    b.init(&Currency::default()).unwrap();
    b
}

fn tile(dir: &tempfile::TempDir, i: usize) -> String {
    let t = sheets::tile(dir.path(), LEDGER, i).unwrap();
    format!("{}={}", t.label, t.text)
}

/// Tile order: Agreed, Received, Waiting for review, Unsure.
#[test]
fn the_suite_totals_confirmed_rows_with_corrections_and_leaves_drafts_out() {
    let dir = tempfile::tempdir().unwrap();
    let b = books(&dir);
    let c = b.add_customer("Example Customer").unwrap();
    // 1000.00 agreed, 400.00 and 250.00 paid in instalments, one more instalment still a draft.
    let agreed = b
        .seed(row(c, Kind::Agreed, 100_000, Status::Confirmed))
        .unwrap();
    for (amount, status) in [
        (40_000, Status::Confirmed),
        (25_000, Status::Confirmed),
        (10_000, Status::Draft),
    ] {
        b.seed(NewRow {
            against: Some(agreed),
            ..row(c, Kind::Payment, amount, status)
        })
        .unwrap();
    }
    // The price was really 950.00: a confirmed correction of -50.00. A draft one does nothing.
    let rows = b.rows().unwrap();
    let original = &rows[0];
    let fix = |delta, status| NewRow {
        corrects: Some(original.id),
        ..row(c, Kind::Agreed, delta, status)
    };
    b.seed(fix(-5_000, Status::Confirmed)).unwrap();
    assert_eq!(tile(&dir, 0), "Agreed=950");
    assert_eq!(tile(&dir, 1), "Received=650");
    assert_eq!(tile(&dir, 2), "Waiting for review=1");
}

#[test]
fn a_draft_correction_does_not_move_a_total_until_it_is_confirmed() {
    let dir = tempfile::tempdir().unwrap();
    let b = books(&dir);
    let c = b.add_customer("A").unwrap();
    b.seed(row(c, Kind::Agreed, 100_000, Status::Confirmed))
        .unwrap();
    let original = b.rows().unwrap().remove(0);
    let fix = b
        .add_row(NewRow {
            corrects: Some(original.id),
            ..row(c, Kind::Agreed, -5_000, Status::Draft)
        })
        .unwrap();
    assert_eq!(tile(&dir, 0), "Agreed=1000");
    b.confirm_one(fix).unwrap();
    assert_eq!(tile(&dir, 0), "Agreed=950");
}

#[test]
fn the_suite_computes_what_is_left_to_pay_on_one_agreement() {
    let dir = tempfile::tempdir().unwrap();
    let b = books(&dir);
    let c = b.add_customer("A").unwrap();
    let a1 = b
        .seed(row(c, Kind::Agreed, 100_000, Status::Confirmed))
        .unwrap();
    let a2 = b
        .seed(row(c, Kind::Agreed, 30_000, Status::Confirmed))
        .unwrap();
    // More rows than any short fixed range would cover: the 12th row is a payment against a1.
    let more = (0..8).map(|_| (a2, 1));
    for (a, amount) in [(a1, 40_000), (a1, 25_000), (a2, 30_000)]
        .into_iter()
        .chain(more)
    {
        b.seed(NewRow {
            against: Some(a),
            ..row(c, Kind::Payment, amount, Status::Confirmed)
        })
        .unwrap();
    }
    // Two tiles the owner adds to the note: what was agreed and what was paid, for one agreement.
    let path = dir.path().join(LEDGER);
    let note = std::fs::read_to_string(&path).unwrap()
        + &format!(
            "\n```tile from=A1:J100000 fn=sum label=\"Agreed\" format=usd where=\"id={a1}\"\n```\n\n```tile from=A1:J100000 fn=sum label=\"Paid\" format=usd where=\"against={a1}\"\n```\n"
        );
    std::fs::write(&path, note).unwrap();
    assert_eq!(tile(&dir, 4), "Agreed=1000");
    assert_eq!(tile(&dir, 5), "Paid=650");
    b.seed(NewRow {
        against: Some(a1),
        ..row(c, Kind::Payment, 10_000, Status::Confirmed)
    })
    .unwrap();
    assert_eq!(
        tile(&dir, 5),
        "Paid=750",
        "a row past the old range still counts"
    );
}

#[test]
fn hostile_names_stay_in_their_cell_and_the_ledger_reads_back() {
    let dir = tempfile::tempdir().unwrap();
    let b = books(&dir);
    let names = [
        "a | b",
        "=1+1",
        "-5",
        "@SUM(A1)",
        "```tile from=A1:A2 fn=sum\n```",
        "x\n| c9 | injected |",
    ];
    for n in names {
        b.add_customer(n).unwrap();
    }
    let got: Vec<String> = b.customers().unwrap().into_iter().map(|c| c.name).collect();
    let want: Vec<String> = names.iter().map(|n| n.replace('\n', " ")).collect();
    assert_eq!(
        got, want,
        "every name reads back as typed, newlines as spaces"
    );
    let view = sheets::view(dir.path(), CUSTOMERS, 0, 0, 0).unwrap();
    assert_eq!(
        view.row_count as usize,
        names.len() + 1,
        "header plus one row each, nothing injected"
    );
    assert_eq!(view.col_count, 2);
    assert!(
        sheets::tile(dir.path(), CUSTOMERS, 0).is_err(),
        "no tile was injected"
    );
}

#[test]
fn the_suite_agrees_with_the_rows_on_random_ledgers() {
    for seed in 0..8u64 {
        let mut rng = StdRng::seed_from_u64(seed);
        let dir = tempfile::tempdir().unwrap();
        let b = books(&dir);
        let customers: Vec<_> = (0..2)
            .map(|i| b.add_customer(&format!("c{i}")).unwrap())
            .collect();
        for _ in 0..rng.gen_range(6..20) {
            let rows = b.rows().unwrap();
            let status = if rng.gen_bool(0.6) {
                Status::Confirmed
            } else {
                Status::Draft
            };
            let agreed: Vec<&Row> = rows
                .iter()
                .filter(|r| r.kind == Kind::Agreed && r.corrects.is_none())
                .collect();
            let attempt = match rng.gen_range(0..4) {
                2 if !agreed.is_empty() => {
                    let a = agreed[rng.gen_range(0..agreed.len())];
                    NewRow {
                        against: Some(a.id),
                        ..row(a.customer, Kind::Payment, rng.gen_range(1..50_000), status)
                    }
                }
                3 if !rows.is_empty() => {
                    let r = &rows[rng.gen_range(0..rows.len())];
                    NewRow {
                        corrects: Some(r.id),
                        against: r.against,
                        ..row(r.customer, r.kind, rng.gen_range(-30_000..30_000), status)
                    }
                }
                _ => row(
                    customers[rng.gen_range(0..2)],
                    Kind::Agreed,
                    rng.gen_range(1..100_000),
                    status,
                ),
            };
            let _ = b.seed(attempt);
            if rng.gen_bool(0.2) {
                let ids: Vec<RowId> = rows
                    .iter()
                    .filter(|_| rng.gen_bool(0.3))
                    .map(|r| r.id)
                    .collect();
                let _ = b.confirm_bulk(&ids);
            }
        }
        let rows = b.rows().unwrap();
        let sum = |k: Kind| -> i64 {
            rows.iter()
                .filter(|r| r.status == Status::Confirmed && r.kind == k)
                .map(|r| r.amount)
                .sum()
        };
        let waiting = rows.iter().filter(|r| r.status == Status::Draft).count();
        for (i, expect) in [(0, sum(Kind::Agreed)), (1, sum(Kind::Payment))] {
            match sheets::tile(dir.path(), LEDGER, i) {
                Ok(t) => assert_eq!(
                    t.text.parse::<f64>().unwrap(),
                    expect as f64 / 100.0,
                    "seed {seed}"
                ),
                Err(_) => assert_eq!(expect, 0, "an empty sum is the Suite's `no numbers` error"),
            }
        }
        assert_eq!(
            sheets::tile(dir.path(), LEDGER, 2).unwrap().text,
            waiting.to_string(),
            "seed {seed}"
        );
    }
}

#[test]
fn the_books_sit_where_agent_tools_cannot_read_them() {
    for note in [LEDGER, CUSTOMERS] {
        let hit = hq_vault::rel_path::protected_folder(note, hq_vault::rel_path::PRIVATE_FOLDERS);
        assert_eq!(hit.unwrap(), Some("_data"));
    }
}

#[test]
fn the_suite_counts_unsure_drafts_apart_from_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let b = books(&dir);
    let c = b.add_customer("A").unwrap();
    b.add_row(NewRow {
        unsure: true,
        ..row(c, Kind::Agreed, 500, Status::Draft)
    })
    .unwrap();
    b.add_row(row(c, Kind::Agreed, 700, Status::Draft)).unwrap();
    b.seed(row(c, Kind::Agreed, 900, Status::Confirmed))
        .unwrap();
    assert_eq!(tile(&dir, 2), "Waiting for review=2");
    assert_eq!(tile(&dir, 3), "Unsure=1");
}

#[test]
fn the_suite_and_the_crate_agree_on_what_an_indented_row_is() {
    let dir = tempfile::tempdir().unwrap();
    let b = books(&dir);
    let c = b.add_customer("A").unwrap();
    for amount in [100, 200, 300] {
        b.seed(row(c, Kind::Agreed, amount, Status::Confirmed))
            .unwrap();
    }
    let path = dir.path().join(LEDGER);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("| r2 |", "   | r2 |")
            .replace("| r3 |", "\t| r3 |"),
    )
    .unwrap();
    let crate_rows = b.rows().unwrap().len();
    let view = sheets::view(dir.path(), LEDGER, 0, 0, 0).unwrap();
    assert_eq!(crate_rows, 3);
    assert_eq!(
        view.row_count as usize,
        crate_rows + 1,
        "header plus every row"
    );
    assert_eq!(tile(&dir, 0), "Agreed=6");
}

#[test]
fn a_total_at_the_bound_comes_through_the_suite_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let b = books(&dir);
    let c = b.add_customer("A").unwrap();
    // 3 x 3_333_333_333_333 = 9_999_999_999_999 minor units: 13 significant digits of float sums.
    for _ in 0..3 {
        b.seed(row(c, Kind::Agreed, 3_333_333_333_333, Status::Confirmed))
            .unwrap();
    }
    assert_eq!(tile(&dir, 0), "Agreed=99999999999.99");
    // The very last unit is the largest total allowed; one more is refused.
    b.seed(row(c, Kind::Agreed, 1, Status::Confirmed)).unwrap();
    assert_eq!(tile(&dir, 0), "Agreed=100000000000");
    assert!(matches!(
        b.add_row(row(c, Kind::Agreed, 1, Status::Draft)),
        Err(hq_books::Error::Overflow)
    ));
}

#[test]
fn a_ledger_filled_to_its_cap_is_still_readable_and_one_more_row_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let b = Books::new(dir.path());
    b.init(&Default::default()).unwrap();
    let c = b.add_customer("Example Customer").unwrap();
    let cap = 100_000 / 10 - 1;
    let one = || row(c, Kind::Agreed, 100, Status::Draft);
    let ids = b
        .add_rows(&(0..cap).map(|_| one()).collect::<Vec<_>>())
        .unwrap();
    for chunk in ids.chunks(hq_books::MAX_BULK) {
        assert_eq!(b.confirm_bulk(chunk).unwrap().confirmed.len(), chunk.len());
    }
    assert!(b.add_row(one()).is_err(), "one row past the cap is refused");
    let view = sheets::view(dir.path(), LEDGER, 0, 0, 0).unwrap();
    assert_eq!(view.row_count as usize, cap + 1);
    assert_eq!(tile(&dir, 0), "Agreed=9999");
}
