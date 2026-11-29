mod common;

use common::*;
use hq_books::{Books, Currency, CustomerId, Error, Kind, RowId, Status};

fn books() -> (tempfile::TempDir, Books) {
    let dir = tempfile::tempdir().unwrap();
    let b = Books::new(dir.path());
    b.init(&Currency::default()).unwrap();
    (dir, b)
}

#[test]
fn instalments_against_one_agreed_amount_and_a_correction() {
    let (_d, b) = books();
    let c = b.add_customer("Example Customer").unwrap();
    let agreed = b
        .seed(new_row(c, Kind::Agreed, 100_000, Status::Confirmed))
        .unwrap();
    b.seed(payment(c, 40_000, agreed, Status::Confirmed))
        .unwrap();
    b.add_row(payment(c, 25_000, agreed, Status::Draft))
        .unwrap();
    let rows = b.rows().unwrap();
    assert_eq!(rows.len(), 3);
    let fix = correction(&rows[0], -5_000, Status::Draft);
    b.add_row(fix).unwrap();
    assert_eq!(b.drafts().unwrap().len(), 2);
}

#[test]
fn ids_are_never_reused_even_after_a_removal() {
    let (_d, b) = books();
    let c1 = b.add_customer("One").unwrap();
    let c2 = b.add_customer("Two").unwrap();
    let r1 = b
        .add_row(new_row(c1, Kind::Agreed, 100, Status::Draft))
        .unwrap();
    let r2 = b
        .add_row(new_row(c2, Kind::Agreed, 100, Status::Draft))
        .unwrap();
    assert_eq!((r1, r2), (RowId(1), RowId(2)));
    let gone = b.remove_customer(c2).unwrap();
    assert_eq!((gone.rows, gone.customers), (1, 1));
    assert_eq!(b.add_customer("Three").unwrap(), CustomerId(3));
    assert_eq!(
        b.add_row(new_row(c1, Kind::Agreed, 100, Status::Draft))
            .unwrap(),
        RowId(3)
    );
}

#[test]
fn removing_a_customer_leaves_no_trace_of_them_and_keeps_the_others() {
    let (d, b) = books();
    let keep = b.add_customer("Keeper").unwrap();
    let gone = b.add_customer("Zebra Quux").unwrap();
    let a = b
        .seed(new_row(gone, Kind::Agreed, 5_000, Status::Confirmed))
        .unwrap();
    b.seed(payment(gone, 1_000, a, Status::Confirmed)).unwrap();
    b.seed(new_row(keep, Kind::Agreed, 7_000, Status::Confirmed))
        .unwrap();
    b.remove_customer(gone).unwrap();
    assert_eq!(b.rows().unwrap().len(), 1);
    assert_eq!(b.customers().unwrap().len(), 1);
    for rel in ["_data/books/ledger.md", "_data/books/customers.md"] {
        let text = std::fs::read_to_string(d.path().join(rel)).unwrap();
        assert!(!text.contains("Zebra"), "{rel}");
    }
    assert!(
        b.remove_customer(gone).unwrap().rows == 0,
        "running it again is harmless"
    );
}

fn text_of(d: &tempfile::TempDir, name: &str) -> String {
    std::fs::read_to_string(d.path().join("_data/books").join(name)).unwrap()
}

#[test]
fn bad_input_is_refused_and_changes_nothing() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    let before = text_of(&d, "ledger.md");
    let agreed = b
        .seed(new_row(c, Kind::Agreed, 1_000, Status::Confirmed))
        .unwrap();
    let after_one = text_of(&d, "ledger.md");
    assert_ne!(before, after_one);
    let row = b.rows().unwrap().remove(0);
    type Check = fn(&Error) -> bool;
    let bad: Vec<(hq_books::NewRow, Check)> = vec![
        (new_row(c, Kind::Agreed, 0, Status::Draft), |e| {
            matches!(e, Error::BadInput(_))
        }),
        (
            new_row(CustomerId(99), Kind::Agreed, 5, Status::Draft),
            |e| matches!(e, Error::UnknownCustomer(_)),
        ),
        (payment(c, 5, RowId(42), Status::Draft), |e| {
            matches!(e, Error::BadAgreement(_))
        }),
        (
            hq_books::NewRow {
                corrects: Some(RowId(42)),
                ..new_row(c, Kind::Agreed, 5, Status::Draft)
            },
            |e| matches!(e, Error::MissingTarget { .. }),
        ),
        (
            hq_books::NewRow {
                source: "Bad Source!".into(),
                ..new_row(c, Kind::Agreed, 5, Status::Draft)
            },
            |e| matches!(e, Error::BadInput("source")),
        ),
        (correction(&row, -2_000, Status::Draft), |e| {
            matches!(e, Error::NegativeResult(_))
        }),
    ];
    for (n, check) in bad {
        let e = b.add_row(n).unwrap_err();
        assert!(check(&e), "{e}");
    }
    let _ = agreed;
    assert_eq!(text_of(&d, "ledger.md"), after_one, "nothing was written");
}

#[test]
fn an_original_can_be_corrected_again_but_a_correction_cannot_be_corrected() {
    let (_d, b) = books();
    let c = b.add_customer("A").unwrap();
    b.seed(new_row(c, Kind::Agreed, 1_000, Status::Confirmed))
        .unwrap();
    let orig = b.rows().unwrap().remove(0);
    b.seed(correction(&orig, -100, Status::Confirmed)).unwrap();
    b.add_row(correction(&orig, -50, Status::Draft)).unwrap();
    b.seed(correction(&orig, 30, Status::Confirmed)).unwrap();
    assert!(matches!(
        b.add_row(correction(&orig, -931, Status::Draft)),
        Err(Error::NegativeResult(_))
    ));
    let fix = b.rows().unwrap().remove(1);
    assert!(matches!(
        b.add_row(correction(&fix, 10, Status::Draft)),
        Err(Error::CorrectsCorrection(_))
    ));
}

#[test]
fn overpayment_is_allowed_and_a_confirmed_payment_needs_a_confirmed_agreement() {
    let (_d, b) = books();
    let c = b.add_customer("A").unwrap();
    let draft = b
        .add_row(new_row(c, Kind::Agreed, 1_000, Status::Draft))
        .unwrap();
    assert!(matches!(
        b.seed(payment(c, 500, draft, Status::Confirmed)),
        Err(Error::UnconfirmedAgreement(_))
    ));
    let pay = b.add_row(payment(c, 500, draft, Status::Draft)).unwrap();
    assert!(matches!(
        b.confirm_one(pay),
        Err(Error::UnconfirmedAgreement(_))
    ));
    assert_eq!(b.confirm_bulk(&[draft, pay]).unwrap().confirmed.len(), 2);
    b.seed(payment(c, 9_000, draft, Status::Confirmed)).unwrap();
}

#[test]
fn confirming_a_set_works_together_and_unknown_ids_change_nothing() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    let a = b
        .add_row(new_row(c, Kind::Agreed, 1_000, Status::Draft))
        .unwrap();
    let orig = b.rows().unwrap().remove(0);
    let f = b.add_row(correction(&orig, -100, Status::Draft)).unwrap();
    assert!(matches!(b.confirm_one(f), Err(Error::UnconfirmedTarget(_))));
    let before = text_of(&d, "ledger.md");
    assert!(matches!(
        b.confirm_one(RowId(77)),
        Err(Error::UnknownRow(_))
    ));
    assert_eq!(text_of(&d, "ledger.md"), before);
    assert_eq!(b.confirm_bulk(&[a, f]).unwrap().confirmed.len(), 2);
    assert!(b.confirm_bulk(&[a, f]).unwrap().confirmed.is_empty());
    assert!(b.drafts().unwrap().is_empty());
}

#[test]
fn owner_edits_in_the_note_survive_a_write() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    b.add_row(new_row(c, Kind::Agreed, 1_000, Status::Draft))
        .unwrap();
    let path = d.path().join("_data/books/ledger.md");
    let edited = std::fs::read_to_string(&path)
        .unwrap()
        .replace("# Ledger\n", "# Ledger\n\nMy own note.\n")
        + "\n```tile from=A1:A2 fn=count\n```\n";
    std::fs::write(&path, &edited).unwrap();
    b.add_row(new_row(c, Kind::Agreed, 2_000, Status::Draft))
        .unwrap();
    b.confirm_one(RowId(1)).unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("My own note.") && after.contains("```tile from=A1:A2 fn=count"));
    assert!(after.contains("from=A1:J100000 fn=sum"));
    assert_eq!(b.rows().unwrap().len(), 2);
}

#[test]
fn hostile_text_cannot_break_or_inject_into_the_tables() {
    let (d, b) = books();
    let names = [
        "a | b | c",
        "=HYPERLINK(\"x\")",
        "+1",
        "-1",
        "@x",
        "x\n| c9 | injected |",
        "```sheet name=Evil\n| id |\n```",
        "\\",
        "ends with backslash \\",
    ];
    for n in names {
        b.add_customer(n).unwrap();
    }
    let got = b.customers().unwrap();
    assert_eq!(
        got.len(),
        names.len(),
        "one row per customer, none injected"
    );
    for (c, n) in got.iter().zip(names) {
        assert_eq!(c.name, n.replace('\n', " "), "the name reads back");
    }
    let text = text_of(&d, "customers.md");
    assert_eq!(
        text.lines().filter(|l| l.starts_with("```")).count(),
        2,
        "one block, opened and closed"
    );
    for line in text.lines().filter(|l| l.starts_with('|')) {
        let first = line.trim_start_matches('|').trim_start();
        assert!(
            !first.starts_with(['=', '+', '-', '@']) || first.starts_with("---"),
            "{line}"
        );
    }
    assert!(
        !text
            .lines()
            .any(|l| l.starts_with('=') || l.starts_with("@x"))
    );
}

#[test]
fn a_hand_broken_note_is_an_error_not_a_guess() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    b.add_row(new_row(c, Kind::Agreed, 1_000, Status::Draft))
        .unwrap();
    let path = d.path().join("_data/books/ledger.md");
    let text = std::fs::read_to_string(&path).unwrap();
    for (from, to) in [
        ("| 10.00 |", "| ten |"),
        ("| draft |", "| maybe |"),
        ("| 2026-03-01 |", "| 2026-13-40 |"),
    ] {
        std::fs::write(&path, text.replace(from, to)).unwrap();
        assert!(matches!(b.rows(), Err(Error::BadNote { .. })), "{to}");
    }
}

#[cfg(unix)]
#[test]
fn files_are_private_and_no_temp_file_is_left() {
    use std::os::unix::fs::PermissionsExt;
    let (d, b) = books();
    b.add_customer("A").unwrap();
    let dir = d.path().join("_data/books");
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o077;
    assert_eq!(mode(&dir), 0);
    assert_eq!(mode(&dir.join("customers.md")), 0);
    assert_eq!(mode(&dir.join("ledger.md")), 0);
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(
        left.iter().all(|n| !n.to_string_lossy().ends_with(".tmp")),
        "{left:?}"
    );
}

#[test]
fn two_writers_at_once_lose_nothing() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let b = Books::new(d.path());
            std::thread::spawn(move || {
                for _ in 0..5 {
                    b.add_row(new_row(c, Kind::Agreed, 100, Status::Draft))
                        .unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let rows = b.rows().unwrap();
    let mut ids: Vec<_> = rows.iter().map(|r| r.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!((rows.len(), ids.len()), (40, 40));
}

#[test]
fn unsure_is_kept_in_the_note_and_blocks_confirming() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    let id = b
        .add_row(hq_books::NewRow {
            unsure: true,
            ..new_row(c, Kind::Agreed, 500, Status::Draft)
        })
        .unwrap();
    assert!(b.rows().unwrap()[0].unsure);
    assert!(text_of(&d, "ledger.md").contains("| unsure | 5.00 |"));
    assert_eq!(
        b.confirm_bulk(&[id]).unwrap().skipped,
        vec![(id, hq_books::Skip::Unsure)]
    );
    assert!(matches!(
        b.add_row(hq_books::NewRow {
            unsure: true,
            ..new_row(c, Kind::Agreed, 5, Status::Confirmed)
        }),
        Err(Error::BadInput("status"))
    ));
    let path = d.path().join("_data/books/ledger.md");
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("| unsure |", "| ok |");
    std::fs::write(&path, text).unwrap();
    assert_eq!(b.confirm_bulk(&[id]).unwrap().confirmed, vec![id]);
}

#[test]
fn a_ledger_whose_columns_moved_or_are_missing_is_refused_even_with_no_rows() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    let path = d.path().join("_data/books/ledger.md");
    let text = std::fs::read_to_string(&path).unwrap();
    for (from, to) in [
        ("| corrects ", ""),
        ("| id | status ", "| status | id "),
        ("| review | amount |", "| amount | review |"),
    ] {
        std::fs::write(&path, text.replace(from, to)).unwrap();
        assert!(matches!(b.rows(), Err(Error::BadNote { .. })), "{to}");
        let added = b.add_row(new_row(c, Kind::Agreed, 5, Status::Draft));
        assert!(matches!(added, Err(Error::BadNote { .. })), "{from}");
    }
    let customers = d.path().join("_data/books/customers.md");
    let text = std::fs::read_to_string(&customers).unwrap();
    std::fs::write(&customers, text.replace("| id | name |", "| name | id |")).unwrap();
    assert!(matches!(b.customers(), Err(Error::BadNote { .. })));
    // Extra columns after the canonical ones are fine.
    std::fs::write(
        &customers,
        text.replace("| id | name |", "| id | name | phone |"),
    )
    .unwrap();
    assert_eq!(b.customers().unwrap().len(), 1);
}

#[test]
fn every_row_enters_as_a_draft() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    let before = text_of(&d, "ledger.md");
    let confirmed = new_row(c, Kind::Agreed, 100, Status::Confirmed);
    assert!(matches!(
        b.add_row(confirmed.clone()),
        Err(Error::BadInput("status"))
    ));
    // One confirmed row in a batch refuses the whole batch.
    let draft = new_row(c, Kind::Agreed, 100, Status::Draft);
    assert!(matches!(
        b.add_rows(&[draft.clone(), confirmed]),
        Err(Error::BadInput("status"))
    ));
    assert_eq!(text_of(&d, "ledger.md"), before);
    let ids = b.add_rows(&[draft.clone(), draft]).unwrap();
    assert!(b.rows().unwrap().iter().all(|r| r.status == Status::Draft));
    assert_eq!(ids.len(), 2);
}

#[test]
fn the_rules_the_old_confirmed_inserts_tested_hold_at_confirm_time() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    let agreed = b
        .add_row(new_row(c, Kind::Agreed, 1_000, Status::Draft))
        .unwrap();
    // A payment or a correction cannot be confirmed before what it points at.
    let pay = b.add_row(payment(c, 100, agreed, Status::Draft)).unwrap();
    let o = b.rows().unwrap().remove(0);
    let fix = b.add_row(correction(&o, -100, Status::Draft)).unwrap();
    assert!(matches!(
        b.confirm_one(pay),
        Err(Error::UnconfirmedAgreement(_))
    ));
    assert!(matches!(
        b.confirm_one(fix),
        Err(Error::UnconfirmedTarget(_))
    ));
    b.confirm_one(agreed).unwrap();
    // Drafts count against the original, so confirming one that the others would overdraw is refused.
    let big = b.add_row(correction(&o, -950, Status::Draft)).unwrap();
    let before = text_of(&d, "ledger.md");
    assert!(matches!(b.confirm_one(fix), Err(Error::NegativeResult(_))));
    assert_eq!(text_of(&d, "ledger.md"), before);
    b.discard_draft(&[big]).unwrap();
    b.confirm_one(fix).unwrap();
    b.confirm_one(pay).unwrap();
}
