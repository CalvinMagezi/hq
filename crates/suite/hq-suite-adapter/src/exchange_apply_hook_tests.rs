//! Crash tests: they stop an apply after a write through the crate-private hook.

use std::fs;
use std::io::{Read, Write};

use chrono::NaiveDate;
use hq_books::{Books, Currency, Kind, NewRow, RowId, Status};

use super::{ReturnError, apply, apply_with_hook, read_returned, was_applied};
use crate::exchange::publish;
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

/// The amount of sheet row 2 becomes 1200, and two new rows are appended: three rows are due.
fn three_rows_due(bytes: &[u8]) -> Vec<u8> {
    edit_sheet(bytes, |s| {
        let a = s.find(r#"<c r="J2""#).unwrap();
        let end = s[a..].find("</c>").unwrap() + a + 4;
        let mut s = s;
        s.replace_range(a..end, r#"<c r="J2"><v>1200</v></c>"#);
        let new = |r: u32, amount: &str| {
            format!(
                r#"<row r="{r}"><c r="D{r}" t="inlineStr"><is><t>Bo Sample</t></is></c><c r="E{r}" t="inlineStr"><is><t>2026-04-02</t></is></c><c r="J{r}"><v>{amount}</v></c></row>"#
            )
        };
        s.replace(
            "</sheetData>",
            &format!("{}{}</sheetData>", new(5, "900"), new(6, "800")),
        )
    })
}

fn rows(e: &Env) -> usize {
    e.books.rows().unwrap().len()
}

#[test]
fn a_crash_in_the_middle_resumes_with_the_same_file_only() {
    let e = env();
    let b = three_rows_due(&published(&e));
    let r = read_returned(&e.paths, &b).unwrap();
    let crashed = apply_with_hook(&e.paths, &e.books, &e.cur, &r, |n| n < 1);
    assert_eq!(crashed.unwrap_err(), ReturnError::Io);
    assert_eq!(rows(&e), 4);
    assert!(!was_applied(&e.paths, &r));
    // Another file of the same publish cannot step in, and the error says the run is unfinished.
    let copy = edit_sheet(&b, |s| s.replace("</sheetData>", "</sheetData> "));
    let other = read_returned(&e.paths, &copy).unwrap();
    assert_eq!(
        apply(&e.paths, &e.books, &e.cur, &other).unwrap_err(),
        ReturnError::Unfinished
    );
    assert_eq!(rows(&e), 4);
    // The same bytes finish it, with nothing added twice.
    let rep = apply(&e.paths, &e.books, &e.cur, &r).unwrap();
    assert_eq!((rep.added, rep.already_there), (2, 1));
    assert_eq!(rows(&e), 6);
    assert!(was_applied(&e.paths, &r));
    assert_eq!(
        apply(&e.paths, &e.books, &e.cur, &r).unwrap_err(),
        ReturnError::AlreadyApplied
    );
    assert_eq!(
        apply(&e.paths, &e.books, &e.cur, &other).unwrap_err(),
        ReturnError::PublishUsed
    );
}

#[test]
fn a_failure_that_is_not_a_rule_stops_the_run_and_leaves_it_resumable() {
    let e = env();
    let b = three_rows_due(&published(&e));
    let r = read_returned(&e.paths, &b).unwrap();
    let ledger = e.vault.path().join("_data/books/ledger.md");
    let mut after_first = String::new();
    // The ledger note becomes unreadable after the first row.
    let broke = apply_with_hook(&e.paths, &e.books, &e.cur, &r, |n| {
        if n == 1 {
            after_first = fs::read_to_string(&ledger).unwrap();
            fs::write(&ledger, "not a ledger").unwrap();
        }
        true
    });
    assert_eq!(broke.unwrap_err(), ReturnError::Books);
    assert!(!was_applied(&e.paths, &r));
    // The note comes back with the first row in it; the same file finishes the job.
    fs::write(&ledger, &after_first).unwrap();
    let rep = apply(&e.paths, &e.books, &e.cur, &r).unwrap();
    assert_eq!((rep.refused, rep.added, rep.already_there), (0, 2, 1));
    assert!(was_applied(&e.paths, &r));
}

#[test]
fn a_crash_after_the_last_write_is_marked_finished_on_resume() {
    let e = env();
    // Only the draft row changes: sheet row 4 goes from 700 to 650.
    let b = edit_sheet(&published(&e), |mut s| {
        let a = s.find(r#"<c r="J4""#).unwrap();
        let end = s[a..].find("</c>").unwrap() + a + 4;
        s.replace_range(a..end, r#"<c r="J4"><v>650</v></c>"#);
        s
    });
    let r = read_returned(&e.paths, &b).unwrap();
    let crashed = apply_with_hook(&e.paths, &e.books, &e.cur, &r, |_| false);
    assert_eq!(crashed.unwrap_err(), ReturnError::Io);
    assert!(!was_applied(&e.paths, &r));
    let rep = apply(&e.paths, &e.books, &e.cur, &r).unwrap();
    assert_eq!((rep.added, rep.edited), (0, 0));
    assert!(was_applied(&e.paths, &r));
    let copy = edit_sheet(&b, |s| s.replace("</sheetData>", "</sheetData> "));
    let other = read_returned(&e.paths, &copy).unwrap();
    assert_eq!(
        apply(&e.paths, &e.books, &e.cur, &other).unwrap_err(),
        ReturnError::PublishUsed
    );
}
