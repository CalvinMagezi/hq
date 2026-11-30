//! Failure modes found in review: set-up order, discarding drafts, removal after hand edits, the
//! file lock, counters, symlinks and owner edits that must survive.

mod common;

use common::*;
use hq_books::{Books, Currency, CustomerId, Error, Kind, NewRow, RowId, Status};

fn books() -> (tempfile::TempDir, Books) {
    let dir = tempfile::tempdir().unwrap();
    let b = Books::new(dir.path());
    b.init(&Currency::default()).unwrap();
    (dir, b)
}

fn path(d: &tempfile::TempDir, name: &str) -> std::path::PathBuf {
    d.path().join("_data/books").join(name)
}

fn edit(d: &tempfile::TempDir, name: &str, f: impl FnOnce(String) -> String) {
    let p = path(d, name);
    let text = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, f(text)).unwrap();
}

#[test]
fn nothing_but_init_creates_the_notes_and_init_never_changes_a_currency() {
    let dir = tempfile::tempdir().unwrap();
    let b = Books::new(dir.path());
    assert!(matches!(b.add_customer("A"), Err(Error::NotInitialised)));
    let row = new_row(CustomerId(1), Kind::Agreed, 5, Status::Draft);
    assert!(matches!(b.add_row(row), Err(Error::NotInitialised)));
    assert!(
        !dir.path().join("_data").exists(),
        "a refused write creates nothing"
    );
    let ugx = Currency::new("ugx", 0).unwrap();
    b.init(&ugx).unwrap();
    b.init(&ugx).unwrap();
    assert!(matches!(
        b.init(&Currency::default()),
        Err(Error::BadInput("currency"))
    ));
    let text = std::fs::read_to_string(path(&dir, "ledger.md")).unwrap();
    assert!(text.contains("books_currency: ugx") && text.contains("books_minor_digits: 0"));
}

#[test]
fn a_folder_with_only_one_note_is_an_error_for_init_and_for_writes() {
    let (d, b) = books();
    b.add_customer("A").unwrap();
    std::fs::remove_file(path(&d, "ledger.md")).unwrap();
    assert!(matches!(
        b.init(&Currency::default()),
        Err(Error::BadNote { .. })
    ));
    assert!(matches!(b.add_customer("B"), Err(Error::NotInitialised)));
    let row = new_row(CustomerId(1), Kind::Agreed, 5, Status::Draft);
    assert!(matches!(b.add_row(row), Err(Error::NotInitialised)));
}

#[test]
fn discarding_drafts_removes_only_drafts_nothing_points_at() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    let agreed = b
        .seed(new_row(c, Kind::Agreed, 1_000, Status::Confirmed))
        .unwrap();
    let wrong = b
        .add_row(new_row(c, Kind::Agreed, 77, Status::Draft))
        .unwrap();
    let pay = b.add_row(payment(c, 5, wrong, Status::Draft)).unwrap();
    assert!(matches!(
        b.discard_draft(&[agreed]),
        Err(Error::NotDraft(_))
    ));
    assert!(matches!(
        b.discard_draft(&[wrong]),
        Err(Error::HasDependents(_))
    ));
    assert!(matches!(
        b.discard_draft(&[RowId(99)]),
        Err(Error::UnknownRow(_))
    ));
    assert_eq!(b.rows().unwrap().len(), 3);
    assert_eq!(b.discard_draft(&[wrong, pay]).unwrap(), 2);
    assert_eq!(b.rows().unwrap().len(), 1);
    assert_eq!(
        b.add_row(new_row(c, Kind::Agreed, 5, Status::Draft))
            .unwrap(),
        RowId(4)
    );
    assert!(text_has_row(&d, "r1"));
    // A wrong draft correction no longer blocks the right one.
    let orig = b.rows().unwrap().remove(0);
    let bad = b.add_row(correction(&orig, -900, Status::Draft)).unwrap();
    b.discard_draft(&[bad]).unwrap();
    b.seed(correction(&orig, -100, Status::Confirmed)).unwrap();
}

fn text_has_row(d: &tempfile::TempDir, id: &str) -> bool {
    std::fs::read_to_string(path(d, "ledger.md"))
        .unwrap()
        .lines()
        .any(|l| l.trim_start().starts_with(&format!("| {id} |")))
}

#[test]
fn removal_works_through_hand_edits_and_indented_rows_and_cleans_both_temp_files() {
    let (d, b) = books();
    let one = b.add_customer("One Person").unwrap();
    let two = b.add_customer("Two Person").unwrap();
    for c in [one, two, one] {
        b.add_row(new_row(c, Kind::Agreed, 500, Status::Draft))
            .unwrap();
    }
    edit(&d, "ledger.md", |t| {
        // Another customer's row is broken twice over, and one of ours is indented.
        t.replace(
            "| r2 | draft | agreed | c2 | 2026-03-01 |",
            "| r2 | confirmed | agreed | c2 | 2026-13-40 |",
        )
        .replace("| r3 | draft", "    | r3 | draft")
    });
    assert!(b.rows().is_err(), "the ledger is broken for reading");
    std::fs::write(path(&d, ".ledger.md.tmp"), "One Person").unwrap();
    std::fs::write(path(&d, ".customers.md.tmp"), "One Person").unwrap();
    let gone = b.remove_customer(one).unwrap();
    assert_eq!((gone.rows, gone.customers), (2, 1));
    for f in [
        "ledger.md",
        "customers.md",
        ".ledger.md.tmp",
        ".customers.md.tmp",
    ] {
        let exists = path(&d, f).exists();
        assert_eq!(exists, !f.ends_with(".tmp"), "{f}");
    }
    let text = std::fs::read_to_string(path(&d, "customers.md")).unwrap();
    assert!(!text.contains("One Person") && text.contains("Two Person"));
    assert!(!text_has_row(&d, "r1") && !text_has_row(&d, "r3") && text_has_row(&d, "r2"));
    // Ids stay retired.
    edit(&d, "ledger.md", |t| {
        t.replace("2026-13-40", "2026-03-01")
            .replace("| confirmed |", "| draft |")
    });
    assert_eq!(b.add_customer("Three").unwrap(), CustomerId(3));
    assert_eq!(
        b.add_row(new_row(two, Kind::Agreed, 5, Status::Draft))
            .unwrap(),
        RowId(4)
    );
}

#[test]
fn a_customer_id_that_never_existed_changes_nothing() {
    let (d, b) = books();
    let c = b.add_customer("Example Customer").unwrap();
    std::fs::write(path(&d, ".customers.md.tmp"), "A Name").unwrap();
    let ex = d.path().join(hq_books::EXCHANGE_REL);
    std::fs::create_dir_all(&ex).unwrap();
    std::fs::write(ex.join("a.snap.json"), "Example Customer").unwrap();
    let ledger = std::fs::read(path(&d, "ledger.md")).unwrap();
    let people = std::fs::read(path(&d, "customers.md")).unwrap();
    for never in [CustomerId(c.0 + 1), CustomerId(9), CustomerId(0)] {
        assert_eq!(b.remove_customer(never).unwrap(), Default::default());
    }
    assert_eq!(std::fs::read(path(&d, "ledger.md")).unwrap(), ledger);
    assert_eq!(std::fs::read(path(&d, "customers.md")).unwrap(), people);
    assert!(path(&d, ".customers.md.tmp").exists());
    assert!(ex.join("a.snap.json").exists());
}

#[test]
fn a_broken_counter_does_not_block_removing_a_listed_customer() {
    let (d, b) = books();
    let c = b.add_customer("Example Customer").unwrap();
    edit(&d, "customers.md", |t| {
        t.replace("books_next_customer:", "books_next_customer: x #")
    });
    assert_eq!(b.remove_customer(c).unwrap().customers, 1);
    // Unlisted and no readable counter: refused, nothing changed.
    assert!(b.remove_customer(CustomerId(7)).is_err());
}

#[test]
fn a_customer_that_existed_and_is_gone_sweeps_the_exchange_again() {
    let (d, b) = books();
    let c = b.add_customer("Example Customer").unwrap();
    b.remove_customer(c).unwrap();
    let ex = d.path().join(hq_books::EXCHANGE_REL);
    std::fs::create_dir_all(&ex).unwrap();
    std::fs::write(ex.join("a.snap.json"), "x").unwrap();
    assert_eq!(b.remove_customer(c).unwrap().exchange_files, 1);
    assert!(!ex.join("a.snap.json").exists());
}

#[test]
fn a_crash_between_steps_always_leaves_the_customer_to_prompt_a_rerun() {
    use hq_books::RemovalStage::{Customers, Exchange, Ledger};
    for (stage, snap_gone, rows_gone) in [
        (Exchange, false, false),
        (Ledger, true, false),
        (Customers, true, true),
    ] {
        let (d, b) = books();
        let c = b.add_customer("Example Customer").unwrap();
        b.add_row(new_row(c, Kind::Agreed, 500, Status::Draft))
            .unwrap();
        let ex = d.path().join(hq_books::EXCHANGE_REL);
        std::fs::create_dir_all(&ex).unwrap();
        std::fs::write(ex.join("a.snap.json"), "Example Customer").unwrap();
        assert!(b.remove_customer_failing_before(c, stage).is_err());
        assert_eq!(!ex.join("a.snap.json").exists(), snap_gone, "{stage:?}");
        assert_eq!(b.rows().unwrap().is_empty(), rows_gone, "{stage:?}");
        assert!(
            b.customers().unwrap().iter().any(|x| x.id == c),
            "{stage:?}"
        );
        // A snapshot written after the crash is swept by the rerun.
        std::fs::write(ex.join("b.snap.json"), "Example Customer").unwrap();
        let done = b.remove_customer(c).unwrap();
        assert_eq!(done.customers, 1);
        assert!(b.customers().unwrap().is_empty() && b.rows().unwrap().is_empty());
        assert!(!ex.join("b.snap.json").exists());
    }
}

#[test]
fn a_write_waits_for_another_process_holding_the_file_lock() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let (d, b) = books();
    let other = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path(&d, ".lock"))
        .unwrap();
    other.lock().unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let flag = done.clone();
    let h = std::thread::spawn(move || {
        b.add_customer("A").unwrap();
        flag.store(true, Ordering::SeqCst);
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !done.load(Ordering::SeqCst),
        "the write must wait for the lock"
    );
    other.unlock().unwrap();
    h.join().unwrap();
    assert!(done.load(Ordering::SeqCst));
}

#[test]
fn a_lost_or_unreadable_counter_is_an_error_never_a_default() {
    let (d, b) = books();
    b.add_customer("A").unwrap();
    let original = std::fs::read_to_string(path(&d, "customers.md")).unwrap();
    let broken = [
        original.replacen("---\n", "", 2),
        original.replace("books_next_customer: 2\n", ""),
        original.replace("books_next_customer: 2", "books_next_customer: 2 # note"),
        original.replace("books_next_customer: 2", "books_next_customer: two"),
    ];
    for text in broken {
        std::fs::write(path(&d, "customers.md"), &text).unwrap();
        assert!(
            matches!(b.customers(), Err(Error::BadNote { .. })),
            "{text}"
        );
        assert!(matches!(b.add_customer("B"), Err(Error::BadNote { .. })));
    }
    let ledger = std::fs::read_to_string(path(&d, "ledger.md")).unwrap();
    std::fs::write(
        path(&d, "ledger.md"),
        ledger.replace("books_next_row: 1\n", ""),
    )
    .unwrap();
    assert!(matches!(b.rows(), Err(Error::BadNote { .. })));
}

#[test]
fn a_leading_byte_order_mark_is_ignored() {
    let (d, b) = books();
    b.add_customer("A").unwrap();
    edit(&d, "customers.md", |t| format!("\u{feff}{t}"));
    edit(&d, "ledger.md", |t| format!("\u{feff}{t}"));
    assert_eq!(b.customers().unwrap().len(), 1);
    assert_eq!(b.add_customer("B").unwrap(), CustomerId(2));
    let row = new_row(CustomerId(1), Kind::Agreed, 5, Status::Draft);
    assert_eq!(b.add_row(row).unwrap(), RowId(1));
}

#[test]
fn confirm_changes_only_the_status_text_and_keeps_the_spacing() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    b.add_row(new_row(c, Kind::Agreed, 1_000, Status::Draft))
        .unwrap();
    edit(&d, "ledger.md", |t| {
        t.replace("| r1 | draft | agreed |", "|  r1  |   draft    | agreed |")
    });
    b.confirm_one(RowId(1)).unwrap();
    let text = std::fs::read_to_string(path(&d, "ledger.md")).unwrap();
    assert!(
        text.contains("|  r1  |   confirmed    | agreed |"),
        "{text}"
    );
}

#[test]
fn line_endings_are_normalised_to_the_first_style_found() {
    let (d, b) = books();
    b.add_customer("A").unwrap();
    edit(&d, "customers.md", |t| t.replacen('\n', "\r\n", 1));
    b.add_customer("B").unwrap();
    let text = std::fs::read_to_string(path(&d, "customers.md")).unwrap();
    assert_eq!(text.matches("\r\n").count(), text.matches('\n').count());
}

#[test]
fn a_source_that_starts_like_a_formula_is_guarded_and_reads_back() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    for source in ["-", "-5", "manual"] {
        let row = NewRow {
            source: source.into(),
            ..new_row(c, Kind::Agreed, 5, Status::Draft)
        };
        b.add_row(row).unwrap();
    }
    let sources: Vec<_> = b.rows().unwrap().into_iter().map(|r| r.source).collect();
    assert_eq!(sources, ["-", "-5", "manual"]);
    let text = std::fs::read_to_string(path(&d, "ledger.md")).unwrap();
    assert!(text.contains("| '-5 |") && text.contains("| manual |"));
    assert!(!text.contains("| -5 |"));
}

#[test]
fn a_row_with_an_indent_is_seen_by_the_crate_so_its_id_is_not_reused() {
    let (d, b) = books();
    let c = b.add_customer("A").unwrap();
    b.seed(new_row(c, Kind::Agreed, 900, Status::Confirmed))
        .unwrap();
    edit(&d, "ledger.md", |t| {
        let t = t.replace("| r1 |", "  | r1 |");
        t.replace("books_next_row: 2", "books_next_row: 1")
    });
    assert_eq!(b.rows().unwrap().len(), 1);
    assert_eq!(
        b.add_row(new_row(c, Kind::Agreed, 5, Status::Draft))
            .unwrap(),
        RowId(2)
    );
}

#[cfg(unix)]
#[test]
fn a_symlink_anywhere_on_the_books_path_is_refused() {
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    // A linked books folder.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("_data")).unwrap();
    symlink(outside.path(), dir.path().join("_data/books")).unwrap();
    let b = Books::new(dir.path());
    assert!(matches!(b.init(&Currency::default()), Err(Error::Symlink)));
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    // A linked note.
    let (d, b) = books();
    b.add_customer("A").unwrap();
    let target = outside.path().join("elsewhere.md");
    std::fs::copy(path(&d, "customers.md"), &target).unwrap();
    std::fs::remove_file(path(&d, "customers.md")).unwrap();
    symlink(&target, path(&d, "customers.md")).unwrap();
    assert!(matches!(b.customers(), Err(Error::Symlink)));
    assert!(matches!(b.add_customer("B"), Err(Error::Symlink)));
    assert!(matches!(
        b.remove_customer(CustomerId(1)),
        Err(Error::Symlink)
    ));
}

#[cfg(unix)]
#[test]
fn an_existing_books_folder_with_a_loose_mode_is_tightened_on_write() {
    use std::os::unix::fs::PermissionsExt;
    let (d, b) = books();
    let dir = d.path().join("_data/books");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    b.add_customer("A").unwrap();
    assert_eq!(
        std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

#[test]
fn removal_leaves_a_shifted_line_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let b = Books::new(dir.path());
    b.init(&Default::default()).unwrap();
    let c = b.add_customer("Example Customer").unwrap();
    let path = dir.path().join("_data/books/ledger.md");
    let note = std::fs::read_to_string(&path).unwrap();
    let shifted =
        format!("| r1 | draft | agreed | x | {c} | 2026-03-01 | manual |  |  | ok | 1.00 |");
    let note = note.replacen("\n```\n", &format!("\n{shifted}\n```\n"), 1);
    std::fs::write(&path, note).unwrap();
    let removal = b.remove_customer(c).unwrap();
    assert_eq!(
        (removal.rows, removal.customers, removal.unreadable),
        (0, 1, 1)
    );
    assert!(std::fs::read_to_string(&path).unwrap().contains(&shifted));
}

#[test]
fn removal_deletes_every_exchange_file_and_counts_them() {
    let (d, b) = books();
    let c = b.add_customer("Example Customer").unwrap();
    let ex = d.path().join(hq_books::EXCHANGE_REL);
    std::fs::create_dir_all(ex.join("deeper")).unwrap();
    std::fs::write(ex.join("a.snap.json"), "Example Customer").unwrap();
    std::fs::write(ex.join(".b.snap.json.tmp"), "Example Customer").unwrap();
    std::fs::write(ex.join("deeper/c.json"), "Example Customer").unwrap();
    let removal = b.remove_customer(c).unwrap();
    assert_eq!(removal.exchange_files, 3);
    assert!(ex.is_dir(), "the folder stays");
    assert_eq!(std::fs::read_dir(&ex).unwrap().count(), 0);
    // Nothing to delete is not an error.
    assert_eq!(b.remove_customer(c).unwrap().exchange_files, 0);
}

#[cfg(unix)]
#[test]
fn removal_never_follows_a_link_in_the_exchange_folder() {
    let (d, b) = books();
    let c = b.add_customer("Example Customer").unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("keep.txt"), "keep").unwrap();
    let ex = d.path().join(hq_books::EXCHANGE_REL);
    std::fs::create_dir_all(&ex).unwrap();
    std::os::unix::fs::symlink(outside.path(), ex.join("link")).unwrap();
    b.remove_customer(c).unwrap();
    assert_eq!(
        std::fs::read(outside.path().join("keep.txt")).unwrap(),
        b"keep"
    );
    assert!(!ex.join("link").exists());
}

#[test]
fn a_removal_waits_for_work_done_under_the_write_lock() {
    let (d, b) = books();
    let c = b.add_customer("Example Customer").unwrap();
    let ex = d.path().join(hq_books::EXCHANGE_REL);
    std::fs::create_dir_all(&ex).unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let b2 = b.clone();
    let remover = std::sync::Mutex::new(None);
    b.with_write_lock(|| {
        *remover.lock().unwrap() = Some(std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            b2.remove_customer(c).unwrap()
        }));
        started_rx.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        // The removal is blocked, so a file written now is still there until the lock is released.
        std::fs::write(ex.join("late.snap.json"), "x").unwrap();
        assert!(b.customers().unwrap().iter().any(|x| x.id == c));
    })
    .unwrap();
    let removal = remover.lock().unwrap().take().unwrap().join().unwrap();
    assert_eq!(
        removal.exchange_files, 1,
        "the file written under the lock was swept after it"
    );
}

#[test]
fn a_lenient_lookup_survives_a_hand_edit_on_another_line() {
    let (d, b) = books();
    let one = b.add_customer("One Person").unwrap();
    b.add_customer("Two Person").unwrap();
    edit(&d, "customers.md", |t| t.replace("| c2 |", "| x2 |"));
    assert!(b.customers().is_err(), "the strict read refuses");
    let found = b.customer_lenient(one).unwrap().unwrap();
    assert_eq!(found.name, "One Person");
    assert!(b.customer_lenient(CustomerId(2)).unwrap().is_none());
}

#[test]
fn a_lenient_lookup_refuses_a_line_whose_name_cannot_be_read() {
    let (d, b) = books();
    let one = b.add_customer("One Person").unwrap();
    edit(&d, "customers.md", |t| {
        t.replace("| c1 | One Person |", "| c1 | One Person | extra | cells |")
    });
    assert!(b.customer_lenient(one).is_err());
}

#[test]
fn ledger_rows_of_a_hand_deleted_customer_line_are_still_removed() {
    let (d, b) = books();
    let c = b.add_customer("One Person").unwrap();
    b.add_row(new_row(c, Kind::Agreed, 500, Status::Draft))
        .unwrap();
    edit(&d, "customers.md", |t| {
        let t = t.replace("books_next_customer: 2", "books_next_customer: 1");
        t.lines()
            .filter(|l| !l.contains("One Person"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    });
    let gone = b.remove_customer(c).unwrap();
    assert_eq!(gone.rows, 1);
    assert!(b.rows().unwrap().is_empty());
}

#[test]
fn an_id_seen_only_inside_a_broken_ledger_line_does_not_count_as_existing() {
    let (d, b) = books();
    let c = b.add_customer("Example Customer").unwrap();
    let p = path(&d, "ledger.md");
    let note = std::fs::read_to_string(&p).unwrap();
    // More cells than the header, with a stray "c9" outside the customer column.
    let broken = format!("| r1 | draft | agreed | {c} | c9 | 2026-03-01 | m |  | ok |  | 1.00 |");
    std::fs::write(
        &p,
        note.replacen("\n```\n", &format!("\n{broken}\n```\n"), 1),
    )
    .unwrap();
    let ex = d.path().join(hq_books::EXCHANGE_REL);
    std::fs::create_dir_all(&ex).unwrap();
    std::fs::write(ex.join("a.snap.json"), "x").unwrap();
    assert_eq!(
        b.remove_customer(CustomerId(9)).unwrap(),
        Default::default()
    );
    assert!(ex.join("a.snap.json").exists());
    assert_eq!(b.ledger_lines_naming(CustomerId(9)).unwrap(), None);
}

#[test]
fn ledger_rows_are_removed_even_when_the_customers_note_is_gone() {
    let (d, b) = books();
    let c = b.add_customer("Example Customer").unwrap();
    b.add_row(new_row(c, Kind::Agreed, 500, Status::Draft))
        .unwrap();
    std::fs::remove_file(path(&d, "customers.md")).unwrap();
    assert_eq!(b.ledger_lines_naming(c).unwrap(), Some(1));
    assert_eq!(b.remove_customer(c).unwrap().rows, 1);
    assert_eq!(b.ledger_lines_naming(c).unwrap(), None);
}

#[test]
fn a_broken_note_is_refused_before_anything_is_swept_or_deleted() {
    type Breaker = fn(String) -> String;
    let cases: [(&str, &str, Breaker); 4] = [
        ("ledger.md", "no sheet block", |t| {
            t.replace("```sheet", "```text")
        }),
        ("ledger.md", "a column is missing", |t| {
            t.replace("| customer", "| client")
        }),
        ("customers.md", "no sheet block", |t| {
            t.replace("```sheet", "```text")
        }),
        ("customers.md", "a column is missing", |t| {
            t.replace("| id", "| key")
        }),
    ];
    for (file, reason, breaker) in cases {
        let (d, b) = books();
        let c = b.add_customer("Example Customer").unwrap();
        edit(&d, file, breaker);
        let ex = d.path().join(hq_books::EXCHANGE_REL);
        std::fs::create_dir_all(&ex).unwrap();
        std::fs::write(ex.join("a.snap.json"), "Example Customer").unwrap();
        std::fs::write(path(&d, ".ledger.md.tmp"), "tmp one").unwrap();
        std::fs::write(path(&d, ".customers.md.tmp"), "tmp two").unwrap();
        let read = |n: &str| std::fs::read(path(&d, n)).unwrap();
        let before = [
            read("ledger.md"),
            read("customers.md"),
            read(".ledger.md.tmp"),
            read(".customers.md.tmp"),
        ];
        let err = b.remove_customer(c).unwrap_err();
        assert!(
            matches!(&err, Error::BadNote { reason: got, .. } if *got == reason),
            "{file} {reason}: {err:?}"
        );
        assert_eq!(
            std::fs::read(ex.join("a.snap.json")).unwrap(),
            b"Example Customer"
        );
        let after = [
            read("ledger.md"),
            read("customers.md"),
            read(".ledger.md.tmp"),
            read(".customers.md.tmp"),
        ];
        assert_eq!(before, after, "{file} {reason}");
    }
}
