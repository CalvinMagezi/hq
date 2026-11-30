//! Applying a returned workbook to the books ledger. Synthetic data only. The returned files are
//! the published workbook with single cells rewritten, the way a spreadsheet program would.

use std::fs;
use std::io::{Read, Write};

use chrono::NaiveDate;
use hq_books::{Books, Currency, Kind, NewRow, RowId, Status};
use hq_suite_adapter::exchange::publish;
use hq_suite_adapter::exchange_apply::{
    ApplyPlan, Reason, ReturnError, apply, plan_apply, read_returned, was_applied,
};
use hq_suite_exchange::ReadError;
use hq_suite_store::SuitePaths;

const ID: &str = "0123456789abcdef0123456789abcdef";

struct Env {
    vault: tempfile::TempDir,
    out: tempfile::TempDir,
    paths: SuitePaths,
    books: Books,
    cur: Currency,
}

fn draft(c: hq_books::CustomerId, amount: i64) -> NewRow {
    NewRow {
        source: "manual".into(),
        status: Status::Draft,
        kind: Kind::Agreed,
        customer: c,
        date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
        amount,
        against: None,
        corrects: None,
        unsure: false,
    }
}

/// r1 confirmed (Ada, 1500), r2 confirmed (Bo, 2500), r3 draft (Ada, 700).
fn env() -> Env {
    let vault = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let books = Books::new(vault.path());
    let cur = Currency::new("ugx", 0).unwrap();
    books.init(&cur).unwrap();
    let ada = books.add_customer("Ada Example").unwrap();
    let bo = books.add_customer("Bo Sample").unwrap();
    books.add_row(draft(ada, 1500)).unwrap();
    books.add_row(draft(bo, 2500)).unwrap();
    books.confirm_one(RowId(1)).unwrap();
    books.confirm_one(RowId(2)).unwrap();
    books.add_row(draft(ada, 700)).unwrap();
    let paths = SuitePaths::new(vault.path());
    Env {
        vault,
        out,
        paths,
        books,
        cur,
    }
}

fn published(e: &Env) -> Vec<u8> {
    let t = e.out.path().join("ledger.xlsx");
    publish(&e.paths, &e.books, &e.cur, &t, || ID.to_string()).unwrap();
    fs::read(t).unwrap()
}

// Columns: A _id, B status, C kind, D customer, E date, F source, G against, H corrects,
// I review, J amount. Row 1 is the header, so ledger row n is sheet row n + 1.
enum V<'a> {
    T(&'a str),
    N(&'a str),
    F(&'a str, &'a str),
    /// A formula whose cached value is text.
    FS(&'a str, &'a str),
}

fn cell_xml(r: &str, v: &V) -> String {
    match v {
        V::T(s) => format!(r#"<c r="{r}" t="inlineStr"><is><t>{s}</t></is></c>"#),
        V::N(n) => format!(r#"<c r="{r}"><v>{n}</v></c>"#),
        V::F(f, c) => format!(r#"<c r="{r}"><f>{f}</f><v>{c}</v></c>"#),
        V::FS(f, c) => format!(r#"<c r="{r}" t="str"><f>{f}</f><v>{c}</v></c>"#),
    }
}

fn edit_sheet(bytes: &[u8], f: impl Fn(String) -> String) -> Vec<u8> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for i in 0..z.len() {
        let mut e = z.by_index(i).unwrap();
        let name: String = e.name_raw().iter().map(|&b| b as char).collect();
        let mut b = Vec::new();
        e.read_to_end(&mut b).unwrap();
        if name == "xl/worksheets/sheet1.xml" {
            b = f(String::from_utf8(b).unwrap()).into_bytes();
        }
        out.start_file(&name, o).unwrap();
        out.write_all(&b).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn set(bytes: &[u8], edits: &[(&str, V)]) -> Vec<u8> {
    edit_sheet(bytes, |mut s| {
        for (r, v) in edits {
            let a = s.find(&format!(r#"<c r="{r}""#)).expect("cell exists");
            let tag_end = s[a..].find('>').unwrap() + a;
            let end = if s.as_bytes()[tag_end - 1] == b'/' {
                tag_end + 1
            } else {
                s[tag_end..].find("</c>").unwrap() + tag_end + 4
            };
            s.replace_range(a..end, &cell_xml(r, v));
        }
        s
    })
}

fn add_row(bytes: &[u8], row: u32, cells: &[(&str, V)]) -> Vec<u8> {
    edit_sheet(bytes, |s| {
        let xml: String = cells
            .iter()
            .map(|(c, v)| cell_xml(&format!("{c}{row}"), v))
            .collect();
        s.replace(
            "</sheetData>",
            &format!(r#"<row r="{row}">{xml}</row></sheetData>"#),
        )
    })
}

fn plan(e: &Env, bytes: &[u8]) -> ApplyPlan {
    let r = read_returned(&e.paths, bytes).unwrap();
    plan_apply(
        &e.books.rows().unwrap(),
        &e.books.customers().unwrap(),
        &e.cur,
        &r,
    )
}

fn run(
    e: &Env,
    bytes: &[u8],
) -> Result<hq_suite_adapter::exchange_apply::ApplyReport, ReturnError> {
    let r = read_returned(&e.paths, bytes).unwrap();
    apply(&e.paths, &e.books, &e.cur, &r)
}

fn ledger_text(e: &Env) -> String {
    fs::read_to_string(e.vault.path().join("_data/books/ledger.md")).unwrap()
}

#[test]
fn confirmed_amount_edit_becomes_signed_correction_draft() {
    let e = env();
    let b = set(&published(&e), &[("J2", V::N("1200"))]);
    let p = plan(&e, &b);
    assert_eq!((p.new_rows().len(), p.held().len()), (1, 0));
    let r = run(&e, &b).unwrap();
    assert_eq!((r.added, r.refused), (1, 0));
    let rows = e.books.rows().unwrap();
    let fix = rows.iter().find(|r| r.corrects == Some(RowId(1))).unwrap();
    assert_eq!((fix.amount, fix.status), (-300, Status::Draft));
    assert!(fix.source.starts_with("xl:"));
    // The confirmed row itself is untouched, and nothing was confirmed.
    let orig = rows.iter().find(|r| r.id == RowId(1)).unwrap();
    assert_eq!((orig.amount, orig.status), (1500, Status::Confirmed));
    assert_eq!(
        rows.iter()
            .filter(|r| r.status == Status::Confirmed)
            .count(),
        2
    );
    // Raising the amount is a positive correction.
    let e2 = env();
    let b = set(&published(&e2), &[("J3", V::N("2600"))]);
    run(&e2, &b).unwrap();
    let rows = e2.books.rows().unwrap();
    assert_eq!(
        rows.iter()
            .find(|r| r.corrects == Some(RowId(2)))
            .unwrap()
            .amount,
        100
    );
}

#[test]
fn correction_does_not_count_until_the_owner_confirms_it() {
    let e = env();
    let b = set(&published(&e), &[("J2", V::N("1000"))]);
    run(&e, &b).unwrap();
    let list = e.books.review_list().unwrap();
    assert!(list.total() >= 2, "the correction waits in the review list");
    let confirmed: i64 = e
        .books
        .rows()
        .unwrap()
        .iter()
        .filter(|r| r.status == Status::Confirmed)
        .map(|r| r.amount)
        .sum();
    assert_eq!(confirmed, 4000);
}

#[test]
fn new_row_becomes_draft_and_an_unknown_customer_is_held() {
    let e = env();
    let good = [
        ("D", V::T("Bo Sample")),
        ("E", V::T("2026-04-02")),
        ("J", V::N("900")),
    ];
    let b = add_row(&published(&e), 5, &good);
    let b = add_row(
        &b,
        6,
        &[
            ("D", V::T("Nobody Known")),
            ("E", V::T("2026-04-02")),
            ("J", V::N("5")),
        ],
    );
    let b = add_row(
        &b,
        7,
        &[
            ("D", V::T("Bo Sample")),
            ("E", V::T("2026-04-02")),
            ("J", V::N("-5")),
        ],
    );
    let b = add_row(
        &b,
        8,
        &[
            ("B", V::T("confirmed")),
            ("D", V::T("Bo Sample")),
            ("E", V::T("2026-04-02")),
            ("J", V::N("5")),
        ],
    );
    let p = plan(&e, &b);
    assert_eq!(p.new_rows().len(), 1);
    let reasons: Vec<_> = p.held().iter().map(|h| h.reason).collect();
    assert_eq!(
        reasons,
        vec![Reason::Customer, Reason::Amount, Reason::HqCellFilled]
    );
    run(&e, &b).unwrap();
    let rows = e.books.rows().unwrap();
    assert_eq!(rows.len(), 4);
    let new = rows.last().unwrap();
    assert_eq!(
        (new.amount, new.status, new.kind),
        (900, Status::Draft, Kind::Agreed)
    );
}

#[test]
fn a_name_that_matches_two_customers_is_never_guessed() {
    let e = env();
    e.books.add_customer("Bo Sample").unwrap();
    let b = add_row(
        &published(&e),
        5,
        &[
            ("D", V::T("Bo Sample")),
            ("E", V::T("2026-04-02")),
            ("J", V::N("9")),
        ],
    );
    let p = plan(&e, &b);
    assert!(p.new_rows().is_empty());
    assert_eq!(p.held()[0].reason, Reason::Customer);
}

#[test]
fn draft_edits_change_the_draft_only_and_a_stale_one_is_held() {
    let e = env();
    let b = set(
        &published(&e),
        &[
            ("J4", V::N("750")),
            ("E4", V::T("2026-05-05")),
            ("D4", V::T("Bo Sample")),
        ],
    );
    let p = plan(&e, &b);
    assert_eq!((p.draft_edits().len(), p.held().len()), (1, 0));
    let r = run(&e, &b).unwrap();
    assert_eq!(r.edited, 1);
    let row = e
        .books
        .rows()
        .unwrap()
        .into_iter()
        .find(|r| r.id == RowId(3))
        .unwrap();
    assert_eq!(row.amount, 750);
    assert_eq!(row.date, NaiveDate::from_ymd_opt(2026, 5, 5).unwrap());
    assert_eq!(row.customer.0, 2);
    // The owner changes the draft after the publish: the person's edit is held, not applied.
    let e = env();
    let b = set(&published(&e), &[("J4", V::N("750"))]);
    e.books
        .edit_draft(
            RowId(3),
            hq_books::DraftPatch {
                amount: Some(710),
                ..Default::default()
            },
        )
        .unwrap();
    let p = plan(&e, &b);
    assert!(p.draft_edits().is_empty());
    assert_eq!(p.held()[0].reason, Reason::Stale);
}

#[test]
fn a_confirmed_date_or_customer_edit_is_held_and_nothing_is_removed() {
    let e = env();
    let mut b = set(
        &published(&e),
        &[
            ("E2", V::T("2026-06-01")),
            ("D3", V::T("Ada Example")),
            ("B2", V::T("draft")),
        ],
    );
    // Row 3 (r2) is deleted by dropping it: keep only the others.
    b = edit_sheet(&b, |s| {
        let a = s.find(r#"<row r="3">"#).unwrap();
        let z = s[a..].find("</row>").unwrap() + a + 6;
        format!("{}{}", &s[..a], &s[z..])
    });
    let p = plan(&e, &b);
    assert!(p.new_rows().is_empty() && p.draft_edits().is_empty());
    let reasons: Vec<_> = p.held().iter().map(|h| h.reason).collect();
    assert!(reasons.contains(&Reason::ConfirmedField));
    assert!(reasons.contains(&Reason::NeverApplied));
    let before = ledger_text(&e);
    let r = run(&e, &b).unwrap();
    assert_eq!((r.added, r.edited), (0, 0));
    assert_eq!(
        ledger_text(&e),
        before,
        "the ledger is byte for byte the same"
    );
}

#[test]
fn amounts_out_of_range_or_not_numbers_are_held() {
    let e = env();
    for v in ["10000000000001", "99999999999999999999", "1.5", "abc"] {
        let v: &'static str = Box::leak(v.to_string().into_boxed_str());
        let cell = if v == "abc" { V::T(v) } else { V::N(v) };
        let b = set(&published(&e), &[("J2", cell)]);
        let p = plan(&e, &b);
        assert!(p.new_rows().is_empty(), "{v}");
        assert_eq!(p.held()[0].reason, Reason::Amount, "{v}");
    }
    // Zero would be a correction that wipes the row: refused as well.
    let b = set(&published(&e), &[("J2", V::N("0"))]);
    assert_eq!(plan(&e, &b).held()[0].reason, Reason::Amount);
}

#[test]
fn formula_text_never_reaches_the_ledger() {
    let e = env();
    // A formula in the amount column is held, whatever its cached value says.
    let b = set(&published(&e), &[("J2", V::F("1000+100", "1100"))]);
    let p = plan(&e, &b);
    assert!(p.new_rows().is_empty());
    assert_eq!(p.held()[0].reason, Reason::Formula);
    run(&e, &b).unwrap();
    assert!(e.books.rows().unwrap().iter().all(|r| r.corrects.is_none()));
    // An unsafe one holds the change.
    let e2 = env();
    let b = set(
        &published(&e2),
        &[("J3", V::F(r#"HYPERLINK("http://example.com","x")"#, "2600"))],
    );
    let p = plan(&e2, &b);
    assert!(p.new_rows().is_empty());
    assert_eq!(p.held()[0].reason, Reason::Formula);
    for e in [&e, &e2] {
        let t = ledger_text(e);
        assert!(!t.contains("HYPERLINK") && !t.contains("1000+100"));
    }
    // A text cell that looks like a formula is a name that matches nobody, not a formula.
    let e3 = env();
    let b = add_row(
        &published(&e3),
        5,
        &[
            ("D", V::T("=1+1")),
            ("E", V::T("2026-04-02")),
            ("J", V::N("5")),
        ],
    );
    assert_eq!(plan(&e3, &b).held()[0].reason, Reason::Customer);
}

#[test]
fn same_file_applies_once_and_an_interrupted_run_completes_without_duplicates() {
    let e = env();
    let b = add_row(
        &set(&published(&e), &[("J2", V::N("1200"))]),
        5,
        &[
            ("D", V::T("Bo Sample")),
            ("E", V::T("2026-04-02")),
            ("J", V::N("900")),
        ],
    );
    let r = read_returned(&e.paths, &b).unwrap();
    assert!(!was_applied(&e.paths, &r));
    let first = run(&e, &b).unwrap();
    assert_eq!(first.added, 2);
    assert!(was_applied(&e.paths, &r));
    assert_eq!(run(&e, &b).unwrap_err(), ReturnError::AlreadyApplied);
    assert_eq!(e.books.rows().unwrap().len(), 5);

    // A crash after the rows were written but before the hash was recorded.
    fs::remove_file(
        e.vault
            .path()
            .join(format!("_data/books/exchange/{ID}.state.json")),
    )
    .unwrap();
    let again = run(&e, &b).unwrap();
    assert_eq!((again.added, again.already_there), (0, 2));
    assert_eq!(e.books.rows().unwrap().len(), 5);
}

#[test]
fn copied_rows_block_the_whole_file() {
    let e = env();
    let b = add_row(
        &set(&published(&e), &[("J2", V::N("1200"))]),
        5,
        &[
            ("A", V::T("1")),
            ("D", V::T("Ada Example")),
            ("J", V::N("1500")),
        ],
    );
    let p = plan(&e, &b);
    assert!(p.blocked() && p.new_rows().is_empty());
    let before = ledger_text(&e);
    assert_eq!(run(&e, &b).unwrap_err(), ReturnError::Blocked);
    assert_eq!(ledger_text(&e), before);
}

#[test]
fn a_file_of_another_book_or_an_older_publish_is_refused() {
    let e = env();
    let old = published(&e);
    // The ledger changes and is published again: the first file is now an older publish.
    let ada = e.books.customers().unwrap()[0].id;
    e.books.add_row(draft(ada, 11)).unwrap();
    let t = e.out.path().join("ledger.xlsx");
    publish(&e.paths, &e.books, &e.cur, &t, || ID.to_string()).unwrap();
    assert_eq!(
        read_returned(&e.paths, &old).unwrap_err(),
        ReturnError::Read(ReadError::OlderPublish)
    );
    // Another vault knows nothing of this workbook.
    let other = env();
    assert_eq!(
        read_returned(&other.paths, &fs::read(&t).unwrap()).unwrap_err(),
        ReturnError::NoRecord
    );
    assert_eq!(
        read_returned(&e.paths, b"junk").unwrap_err(),
        ReturnError::Read(ReadError::NotXlsx)
    );
}

#[cfg(unix)]
#[test]
fn the_state_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let e = env();
    let b = set(&published(&e), &[("J2", V::N("1200"))]);
    run(&e, &b).unwrap();
    let p = e
        .vault
        .path()
        .join(format!("_data/books/exchange/{ID}.state.json"));
    assert_eq!(fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn errors_and_debug_output_carry_no_names_or_amounts() {
    let e = env();
    let b = set(
        &published(&e),
        &[("J2", V::N("1357")), ("D4", V::T("Zed Secret"))],
    );
    let r = read_returned(&e.paths, &b).unwrap();
    let p = plan(&e, &b);
    let rep = run(&e, &b).unwrap();
    let text = format!(
        "{r:?} {p:?} {:?} {rep:?} {} {} {}",
        p.held(),
        ReturnError::Blocked,
        ReturnError::NoRecord,
        ReturnError::Read(ReadError::OlderPublish)
    );
    for s in ["Ada Example", "Bo Sample", "Zed Secret", "1357"] {
        assert!(!text.contains(s), "{s} in {text}");
    }
}

// ---- findings from the review: each test names the finding it locks ----

fn current_ledger_rows(e: &Env) -> usize {
    e.books.rows().unwrap().len()
}

/// The same workbook with different bytes: a program re-saved it, or a sync client touched it.
fn resaved(bytes: &[u8]) -> Vec<u8> {
    edit_sheet(bytes, |s| s.replace("</sheetData>", "</sheetData> "))
}

#[test]
fn h1_a_resaved_copy_of_an_applied_file_is_refused() {
    let e = env();
    let a = add_row(
        &set(&published(&e), &[("J2", V::N("1200"))]),
        5,
        &[
            ("D", V::T("Bo Sample")),
            ("E", V::T("2026-04-02")),
            ("J", V::N("900")),
        ],
    );
    run(&e, &a).unwrap();
    let n = current_ledger_rows(&e);
    let copy = resaved(&a);
    assert_ne!(copy, a);
    assert_eq!(run(&e, &copy).unwrap_err(), ReturnError::PublishUsed);
    assert_eq!(current_ledger_rows(&e), n, "no correction and no row twice");
    // The very same file is still told apart, and a third try with the first file stays refused.
    assert_eq!(run(&e, &a).unwrap_err(), ReturnError::AlreadyApplied);
    assert_eq!(run(&e, &copy).unwrap_err(), ReturnError::PublishUsed);
}

#[test]
fn h1_a_second_copy_of_one_publish_is_refused_even_with_other_edits() {
    let e = env();
    let base = published(&e);
    let first = set(&base, &[("J2", V::N("1200"))]);
    let second = set(&base, &[("J3", V::N("2000"))]);
    run(&e, &first).unwrap();
    let n = current_ledger_rows(&e);
    assert_eq!(run(&e, &second).unwrap_err(), ReturnError::PublishUsed);
    assert_eq!(current_ledger_rows(&e), n);
}

#[test]
fn h1_publishing_again_gives_a_new_id_so_the_new_file_applies() {
    let e = env();
    let first = set(&published(&e), &[("J2", V::N("1200"))]);
    run(&e, &first).unwrap();
    // Publish again with the rows unchanged since: still a new publish.
    let before = published(&e);
    let again = set(&before, &[("J3", V::N("2000"))]);
    assert!(run(&e, &again).is_ok());
    // And the earlier file is now an older publish.
    assert_eq!(
        read_returned(&e.paths, &first).unwrap_err(),
        ReturnError::Read(ReadError::OlderPublish)
    );
}

#[test]
fn h1_two_publishes_of_unchanged_rows_have_different_ids() {
    let e = env();
    let a = read_returned(&e.paths, &published(&e)).unwrap();
    let b = read_returned(&e.paths, &published(&e)).unwrap();
    assert_ne!(a.publish_id(), b.publish_id());
}

#[test]
fn m1_sorting_the_amount_column_alone_blocks_the_file() {
    let e = env();
    // The visible amounts of the two confirmed rows are swapped; the ids stay where they were.
    let b = set(
        &published(&e),
        &[("J2", V::N("2500")), ("J3", V::N("1500"))],
    );
    let p = plan(&e, &b);
    assert!(p.blocked());
    assert!(p.new_rows().is_empty());
    let before = ledger_text(&e);
    assert_eq!(run(&e, &b).unwrap_err(), ReturnError::Blocked);
    assert_eq!(ledger_text(&e), before);
    // Two honest edits that are not a permutation of each other go through.
    let ok = set(
        &published(&e),
        &[("J2", V::N("1200")), ("J3", V::N("3000"))],
    );
    assert!(!plan(&e, &ok).blocked());
}

#[test]
fn m1_a_row_with_a_moved_hq_cell_has_all_its_changes_held_once() {
    let e = env();
    // The status of the draft changed too (a sort that left the id column out, or a bypass).
    let b = set(
        &published(&e),
        &[("J4", V::N("750")), ("B4", V::T("confirmed"))],
    );
    let p = plan(&e, &b);
    assert!(p.draft_edits().is_empty() && p.new_rows().is_empty());
    assert_eq!(p.held().len(), 1, "reported once");
    run(&e, &b).unwrap();
    let r3 = e
        .books
        .rows()
        .unwrap()
        .into_iter()
        .find(|r| r.id == RowId(3))
        .unwrap();
    assert_eq!(r3.amount, 700);
}

#[test]
fn m2_a_held_change_holds_the_whole_row() {
    // A confirmed row retyped as another customer with another amount: no correction is made.
    let e = env();
    let b = set(
        &published(&e),
        &[("D2", V::T("Bo Sample")), ("J2", V::N("800"))],
    );
    let p = plan(&e, &b);
    assert!(p.new_rows().is_empty());
    assert_eq!(p.held().len(), 1);
    assert_eq!(p.held()[0].reason, Reason::ConfirmedField);
    // A draft with a typo in the new name keeps its old customer and its old amount.
    let e = env();
    let b = set(
        &published(&e),
        &[("D4", V::T("Bo Samp1e")), ("J4", V::N("750"))],
    );
    let p = plan(&e, &b);
    assert!(p.draft_edits().is_empty());
    assert_eq!(p.held().len(), 1);
    assert_eq!(p.held()[0].reason, Reason::Customer);
}

#[test]
fn m3_apply_plans_under_the_lock_from_the_live_ledger() {
    let e = env();
    let b = set(&published(&e), &[("J4", V::N("750"))]);
    let r = read_returned(&e.paths, &b).unwrap();
    // The owner edits the same draft between reading the file and applying it.
    e.books
        .edit_draft(
            RowId(3),
            hq_books::DraftPatch {
                amount: Some(710),
                ..Default::default()
            },
        )
        .unwrap();
    let rep = apply(&e.paths, &e.books, &e.cur, &r).unwrap();
    assert_eq!((rep.edited, rep.held), (0, 1));
    let row = e
        .books
        .rows()
        .unwrap()
        .into_iter()
        .find(|r| r.id == RowId(3))
        .unwrap();
    assert_eq!(row.amount, 710, "the owner's newer value stays");
}

#[test]
fn m3_a_file_read_before_a_newer_publish_is_not_applied() {
    let e = env();
    let b = set(&published(&e), &[("J2", V::N("1200"))]);
    let r = read_returned(&e.paths, &b).unwrap();
    let _newer = published(&e);
    assert_eq!(
        apply(&e.paths, &e.books, &e.cur, &r).unwrap_err(),
        ReturnError::Read(ReadError::OlderPublish)
    );
    assert!(e.books.rows().unwrap().iter().all(|r| r.corrects.is_none()));
}

#[test]
fn m4_formulas_in_the_amount_and_date_columns_are_held() {
    let e = env();
    // The cached value says 9999; the sheet shows 1100.
    let b = set(&published(&e), &[("J2", V::F("1000+100", "9999"))]);
    assert_eq!(plan(&e, &b).held()[0].reason, Reason::Formula);
    run(&e, &b).unwrap();
    assert!(e.books.rows().unwrap().iter().all(|r| r.corrects.is_none()));
    // A draft's date as a formula.
    let e = env();
    let b = set(
        &published(&e),
        &[("E4", V::FS(r#""2026-05-05""#, "2026-05-05"))],
    );
    let p = plan(&e, &b);
    assert!(p.draft_edits().is_empty());
    assert_eq!(p.held()[0].reason, Reason::Formula);
    // A new row with a formula amount.
    let e = env();
    let b = add_row(
        &published(&e),
        5,
        &[
            ("D", V::T("Bo Sample")),
            ("E", V::T("2026-04-02")),
            ("J", V::F("400+500", "900")),
        ],
    );
    let p = plan(&e, &b);
    assert!(p.new_rows().is_empty());
    assert_eq!(p.held()[0].reason, Reason::Formula);
}

#[test]
fn l2_an_original_with_confirmed_corrections_is_not_edited_by_amount() {
    let e = env();
    let id = e
        .books
        .add_row(NewRow {
            source: "manual".into(),
            status: Status::Draft,
            kind: Kind::Agreed,
            customer: e.books.customers().unwrap()[0].id,
            date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
            amount: -300,
            against: None,
            corrects: Some(RowId(1)),
            unsure: false,
        })
        .unwrap();
    e.books.confirm_one(id).unwrap();
    let b = set(&published(&e), &[("J2", V::N("1200"))]);
    let p = plan(&e, &b);
    assert!(p.new_rows().is_empty());
    assert_eq!(p.held()[0].reason, Reason::HasCorrections);
}

#[test]
fn l3_the_whole_row_must_still_be_what_was_published() {
    // A draft whose date changed in HQ keeps its new date and takes no amount edit either.
    let e = env();
    let b = set(&published(&e), &[("J4", V::N("750"))]);
    e.books
        .edit_draft(
            RowId(3),
            hq_books::DraftPatch {
                date: Some(NaiveDate::from_ymd_opt(2026, 9, 9).unwrap()),
                ..Default::default()
            },
        )
        .unwrap();
    let p = plan(&e, &b);
    assert!(p.draft_edits().is_empty());
    assert_eq!(p.held()[0].reason, Reason::Stale);
    // A draft confirmed since the publish is not quietly turned into a correction.
    let e = env();
    let b = set(&published(&e), &[("J4", V::N("750"))]);
    e.books.confirm_one(RowId(3)).unwrap();
    let p = plan(&e, &b);
    assert!(p.new_rows().is_empty() && p.draft_edits().is_empty());
    assert_eq!(p.held()[0].reason, Reason::Stale);
}

/// Two more drafts with their own dates and customers, so a column sort has something to move.
fn env_with_spread() -> Env {
    let e = env();
    let (ada, bo) = (
        e.books.customers().unwrap()[0].id,
        e.books.customers().unwrap()[1].id,
    );
    for (c, d, a) in [(bo, (2026, 3, 5), 300), (ada, (2026, 3, 9), 400)] {
        let mut r = draft(c, a);
        r.date = NaiveDate::from_ymd_opt(d.0, d.1, d.2).unwrap();
        e.books.add_row(r).unwrap();
    }
    e
}

fn blocked_untouched(e: &Env, b: &[u8]) {
    let before = ledger_text(e);
    assert!(plan(e, b).blocked());
    assert_eq!(run(e, b).unwrap_err(), ReturnError::Blocked);
    assert_eq!(ledger_text(e), before);
}

#[test]
fn m1_sorting_the_customer_column_alone_blocks_the_file() {
    let e = env_with_spread();
    let b = set(
        &published(&e),
        &[("D4", V::T("Bo Sample")), ("D5", V::T("Ada Example"))],
    );
    blocked_untouched(&e, &b);
}

#[test]
fn m1_sorting_the_date_column_alone_blocks_the_file() {
    let e = env_with_spread();
    let b = set(
        &published(&e),
        &[("E5", V::T("2026-03-09")), ("E6", V::T("2026-03-05"))],
    );
    blocked_untouched(&e, &b);
}

#[test]
fn m2_a_sort_plus_one_extra_edit_still_blocks() {
    let e = env_with_spread();
    // Three drafts rotate their amounts (700, 300, 400) and a fourth cell gets a new value.
    let b = set(
        &published(&e),
        &[
            ("J4", V::N("300")),
            ("J5", V::N("400")),
            ("J6", V::N("700")),
            ("J2", V::N("1234")),
        ],
    );
    blocked_untouched(&e, &b);
}

#[test]
fn m1_two_unrelated_honest_edits_do_not_block() {
    let e = env_with_spread();
    let b = set(
        &published(&e),
        &[
            ("J4", V::N("710")),
            ("J5", V::N("310")),
            ("D5", V::T("Ada Example")),
            ("E6", V::T("2026-03-20")),
        ],
    );
    let p = plan(&e, &b);
    assert!(!p.blocked());
    assert_eq!(p.draft_edits().len(), 3);
}

#[test]
fn m3_a_run_with_nothing_to_do_does_not_use_up_the_publish() {
    let e = env();
    let base = published(&e);
    let state = e
        .vault
        .path()
        .join(format!("_data/books/exchange/{ID}.state.json"));
    let r = run(&e, &base).unwrap();
    assert_eq!((r.added, r.edited, r.refused), (0, 0, 0));
    assert!(!state.exists());
    // Everything held: still nothing written.
    let held = set(&base, &[("D2", V::T("Bo Sample")), ("J3", V::N("-5"))]);
    let r = run(&e, &held).unwrap();
    assert_eq!((r.added, r.edited), (0, 0));
    assert!(!state.exists());
    // The real edited copy of the same publish still applies.
    let real = set(&base, &[("J2", V::N("1200"))]);
    assert_eq!(run(&e, &real).unwrap().added, 1);
}

#[test]
fn m4_publishing_again_replaces_an_unreadable_state_but_it_still_refuses_the_current_file() {
    let e = env();
    let first = set(&published(&e), &[("J2", V::N("1200"))]);
    run(&e, &first).unwrap();
    let state = e
        .vault
        .path()
        .join(format!("_data/books/exchange/{ID}.state.json"));
    fs::write(&state, "").unwrap();
    assert_eq!(run(&e, &first).unwrap_err(), ReturnError::Io);
    let again = set(&published(&e), &[("J3", V::N("2000"))]);
    assert_eq!(run(&e, &again).unwrap().added, 1);
}

#[test]
fn m5_a_draft_correction_on_the_original_holds_its_amount_edit() {
    let e = env();
    let mut c = draft(e.books.customers().unwrap()[0].id, -200);
    c.corrects = Some(RowId(1));
    e.books.add_row(c).unwrap();
    let p = plan(&e, &set(&published(&e), &[("J2", V::N("1400"))]));
    assert!(p.new_rows().is_empty());
    assert_eq!(p.held()[0].reason, Reason::HasCorrections);
}

#[test]
fn l1_a_formula_in_the_customer_column_is_held() {
    let e = env();
    let b = set(&published(&e), &[("D4", V::FS("B7", "Bo Sample"))]);
    let p = plan(&e, &b);
    assert!(p.draft_edits().is_empty());
    assert_eq!(p.held()[0].reason, Reason::Formula);
    let b = add_row(
        &published(&e),
        5,
        &[
            ("D", V::FS("B7", "Bo Sample")),
            ("E", V::T("2026-04-02")),
            ("J", V::N("900")),
        ],
    );
    let p = plan(&e, &b);
    assert!(p.new_rows().is_empty());
    assert_eq!(p.held()[0].reason, Reason::Formula);
}
