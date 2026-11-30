//! Publishing the books ledger as a workbook. Synthetic data only.

use std::fs;
use std::path::Path;

use chrono::NaiveDate;
use hq_books::{Books, Currency, Kind, NewRow, Status};
use hq_suite_adapter::exchange::{PublishError, books_spec, publish, publish_with_hook};
use hq_suite_exchange::{Snapshot, recognise};
use hq_suite_store::SuitePaths;

const ID_A: &str = "0123456789abcdef0123456789abcdef";
const ID_B: &str = "fedcba9876543210fedcba9876543210";

struct Env {
    _vault: tempfile::TempDir,
    out: tempfile::TempDir,
    paths: SuitePaths,
    books: Books,
    cur: Currency,
}

fn env(names: &[&str]) -> Env {
    let vault = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let books = Books::new(vault.path());
    let cur = Currency::new("ugx", 0).unwrap();
    books.init(&cur).unwrap();
    for (i, n) in names.iter().enumerate() {
        let c = books.add_customer(n).unwrap();
        books
            .add_row(NewRow {
                source: "manual".into(),
                status: Status::Draft,
                kind: Kind::Agreed,
                customer: c,
                date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
                amount: 1500 + i as i64,
                against: None,
                corrects: None,
                unsure: false,
            })
            .unwrap();
    }
    let paths = SuitePaths::new(vault.path());
    Env {
        _vault: vault,
        out,
        paths,
        books,
        cur,
    }
}

fn go(
    e: &Env,
    target: &Path,
    id: &str,
) -> Result<hq_suite_adapter::exchange::PublishReport, PublishError> {
    publish(&e.paths, &e.books, &e.cur, target, || id.to_string())
}

#[test]
fn books_ledger_publishes_with_row_ids() {
    let e = env(&["Ada Example", "Bo Sample"]);
    let t = e.out.path().join("ledger.xlsx");
    let r = go(&e, &t, ID_A).unwrap();
    assert_eq!((r.rows, r.file_id.as_str()), (2, ID_A));
    let bytes = fs::read(&t).unwrap();
    assert_eq!(recognise(&bytes, Some(ID_A)).unwrap().file_id, ID_A);
    let spec = books_spec(&e.books, &e.cur).unwrap();
    let snap = Snapshot::from_json(
        &fs::read(
            e.paths
                .vault()
                .join(format!("_data/books/exchange/{ID_A}.snap.json")),
        )
        .unwrap(),
    )
    .unwrap();
    let ids: Vec<_> = snap.rows.iter().map(|r| r.id.clone()).collect();
    let want: Vec<_> = spec.rows.iter().map(|r| r.id.clone()).collect();
    assert_eq!(ids, want);
    assert_eq!(snap.rows[0].cells[2].value, "Ada Example");
    assert_eq!(snap.rows[1].cells[2].value, "Bo Sample");
    let sha = hq_suite_exchange::sha256_hex(&bytes);
    assert_eq!(
        snap.workbook_sha256, sha,
        "the snapshot names the file it describes"
    );
    assert_eq!(snap.target, fs::canonicalize(&t).unwrap().to_string_lossy());
}

fn new_row(c: hq_books::CustomerId) -> NewRow {
    NewRow {
        source: "manual".into(),
        status: Status::Draft,
        kind: Kind::Agreed,
        customer: c,
        date: NaiveDate::from_ymd_opt(2026, 4, 1).unwrap(),
        amount: 77,
        against: None,
        corrects: None,
        unsure: false,
    }
}

#[test]
fn publish_overwrites_own_previous_file() {
    let e = env(&["a"]);
    let t = e.out.path().join("ledger.xlsx");
    go(&e, &t, ID_A).unwrap();
    let r = go(&e, &t, ID_B).unwrap();
    assert_eq!(r.file_id, ID_A, "the file keeps its id");
}

#[test]
fn publish_refuses_to_overwrite_unknown_file() {
    let e = env(&["a"]);
    let t = e.out.path().join("mine.xlsx");
    fs::write(&t, b"not ours").unwrap();
    assert_eq!(go(&e, &t, ID_A).unwrap_err(), PublishError::WontOverwrite);
    assert_eq!(fs::read(&t).unwrap(), b"not ours");
}

fn snap_path(e: &Env, id: &str) -> std::path::PathBuf {
    e.paths
        .vault()
        .join(format!("_data/books/exchange/{id}.snap.json"))
}

fn exchange_listing(e: &Env) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(e.paths.vault().join("_data/books/exchange"))
        .map(|d| {
            d.flatten()
                .map(|f| f.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn publish_refuses_a_file_with_no_snapshot_on_record() {
    let e = env(&["Ada Example"]);
    let t = e.out.path().join("ledger.xlsx");
    go(&e, &t, ID_A).unwrap();
    fs::remove_file(snap_path(&e, ID_A)).unwrap();
    let before = fs::read(&t).unwrap();
    assert_eq!(go(&e, &t, ID_B).unwrap_err(), PublishError::NoRecord);
    assert_eq!(fs::read(&t).unwrap(), before);
}

#[test]
fn a_copy_of_a_published_file_is_not_replaced() {
    let e = env(&["Ada Example"]);
    let t = e.out.path().join("ledger.xlsx");
    go(&e, &t, ID_A).unwrap();
    // The marker is plain text in every copy: a person's copy of the file, or a marker pasted into
    // another workbook, carries a valid id and still must not be overwritten.
    let copy = e.out.path().join("budget.xlsx");
    fs::copy(&t, &copy).unwrap();
    let snap_before = fs::read(snap_path(&e, ID_A)).unwrap();
    assert_eq!(go(&e, &copy, ID_B).unwrap_err(), PublishError::OtherFile);
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&t).unwrap());
    assert_eq!(fs::read(snap_path(&e, ID_A)).unwrap(), snap_before);
    go(&e, &t, ID_B).unwrap();
}

#[test]
fn a_refused_swap_keeps_the_old_snapshot_and_leaves_nothing_behind() {
    let e = env(&["Ada Example"]);
    let t = e.out.path().join("ledger.xlsx");
    go(&e, &t, ID_A).unwrap();
    let snap_before = fs::read(snap_path(&e, ID_A)).unwrap();
    // New rows make the next snapshot differ, then the person saves while the publish is running.
    let c = e.books.add_customer("Cy Added").unwrap();
    e.books.add_row(new_row(c)).unwrap();
    let personal = e.out.path().join("edit.xlsx");
    let err = publish_with_hook(
        &e.paths,
        &e.books,
        &e.cur,
        &t,
        || ID_B.to_string(),
        || {
            fs::write(&personal, b"their save").unwrap();
            fs::rename(&personal, &t).unwrap();
        },
    )
    .unwrap_err();
    assert_eq!(err, PublishError::Changed);
    assert_eq!(fs::read(&t).unwrap(), b"their save");
    assert_eq!(fs::read(snap_path(&e, ID_A)).unwrap(), snap_before);
    assert_eq!(exchange_listing(&e), vec![format!("{ID_A}.snap.json")]);
}

#[test]
fn a_file_that_appears_at_a_new_target_is_kept() {
    let e = env(&["Ada Example"]);
    let t = e.out.path().join("new.xlsx");
    let err = publish_with_hook(
        &e.paths,
        &e.books,
        &e.cur,
        &t,
        || ID_A.to_string(),
        || {
            fs::write(&t, b"saved by a person").unwrap();
        },
    )
    .unwrap_err();
    assert_eq!(err, PublishError::Changed);
    assert_eq!(fs::read(&t).unwrap(), b"saved by a person");
    assert!(
        exchange_listing(&e).is_empty(),
        "no orphan snapshot: {:?}",
        exchange_listing(&e)
    );
}

#[cfg(unix)]
#[test]
fn old_wide_modes_are_tightened_on_the_next_publish() {
    use std::os::unix::fs::PermissionsExt;
    let e = env(&["Ada Example"]);
    let t = e.out.path().join("ledger.xlsx");
    go(&e, &t, ID_A).unwrap();
    let snap = snap_path(&e, ID_A);
    let dir = snap.parent().unwrap();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&snap, fs::Permissions::from_mode(0o644)).unwrap();
    go(&e, &t, ID_B).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(dir), 0o700);
    assert_eq!(mode(&snap), 0o600);
}

#[cfg(unix)]
#[test]
fn a_linked_snapshot_folder_is_refused() {
    let e = env(&["Ada Example"]);
    let elsewhere = tempfile::tempdir().unwrap();
    let dir = e.paths.vault().join("_data/books/exchange");
    std::os::unix::fs::symlink(elsewhere.path(), &dir).unwrap();
    let t = e.out.path().join("ledger.xlsx");
    assert!(go(&e, &t, ID_A).is_err());
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}

#[test]
fn a_vault_that_cannot_be_resolved_refuses_instead_of_skipping_the_check() {
    let e = env(&["Ada Example"]);
    let lost = SuitePaths::new(e.out.path().join("no-such-vault"));
    let t = e.out.path().join("ledger.xlsx");
    assert_eq!(
        publish(&lost, &e.books, &e.cur, &t, || ID_A.to_string()).unwrap_err(),
        PublishError::BadTarget
    );
    assert!(!t.exists());
}

#[test]
fn removing_a_customer_erases_every_snapshot_and_orphans_the_published_file() {
    let e = env(&["Ada Example"]);
    let t = e.out.path().join("ledger.xlsx");
    go(&e, &t, ID_A).unwrap();
    // A leftover from a crash holds the name too.
    fs::write(
        e.paths.vault().join("_data/books/exchange/.stale.tmp"),
        "Ada Example",
    )
    .unwrap();
    let who = e.books.customers().unwrap()[0].id;
    let removal = e.books.remove_customer(who).unwrap();
    assert_eq!(removal.exchange_files, 2);
    assert!(exchange_listing(&e).is_empty());
    // The workbook outside HQ still holds the name, and HQ will not write over it any more.
    assert!(!fs::read(&t).unwrap().is_empty());
    assert_eq!(go(&e, &t, ID_B).unwrap_err(), PublishError::NoRecord);
}

#[test]
fn a_removal_cannot_interleave_with_a_publish() {
    let e = env(&["Ada Example", "Bo Sample"]);
    let t = e.out.path().join("ledger.xlsx");
    let who = e.books.customers().unwrap()[0].id;
    let books = e.books.clone();
    let remover = std::sync::Mutex::new(None);
    // The removal starts while the publish is between building and swapping: it must wait, then
    // sweep the snapshot the publish wrote, so no name survives either way.
    publish_with_hook(
        &e.paths,
        &e.books,
        &e.cur,
        &t,
        || ID_A.to_string(),
        || {
            *remover.lock().unwrap() = Some(std::thread::spawn(move || books.remove_customer(who)));
            std::thread::sleep(std::time::Duration::from_millis(300));
        },
    )
    .unwrap();
    remover
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .join()
        .unwrap()
        .unwrap();
    for f in exchange_listing(&e) {
        let text =
            fs::read_to_string(e.paths.vault().join("_data/books/exchange").join(&f)).unwrap();
        assert!(!text.contains("Ada Example"), "{f}");
    }
}

#[cfg(unix)]
#[test]
fn snapshot_is_private_and_the_target_is_never_followed() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let e = env(&["a"]);
    let t = e.out.path().join("ledger.xlsx");
    go(&e, &t, ID_A).unwrap();
    let snap = e
        .paths
        .vault()
        .join(format!("_data/books/exchange/{ID_A}.snap.json"));
    assert_eq!(
        fs::metadata(&snap).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(snap.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );

    let victim = e.out.path().join("victim.txt");
    fs::write(&victim, b"keep").unwrap();
    let link = e.out.path().join("link.xlsx");
    symlink(&victim, &link).unwrap();
    assert_eq!(
        go(&e, &link, ID_B).unwrap_err(),
        PublishError::WontOverwrite
    );
    assert_eq!(fs::read(&victim).unwrap(), b"keep");
}

#[test]
fn directory_empty_and_huge_targets_are_refused() {
    let e = env(&["a"]);
    let dir = e.out.path().join("d.xlsx");
    fs::create_dir(&dir).unwrap();
    assert_eq!(go(&e, &dir, ID_A).unwrap_err(), PublishError::WontOverwrite);
    let empty = e.out.path().join("e.xlsx");
    fs::write(&empty, b"").unwrap();
    assert_eq!(
        go(&e, &empty, ID_A).unwrap_err(),
        PublishError::WontOverwrite
    );
    let huge = e.out.path().join("h.xlsx");
    fs::File::create(&huge)
        .unwrap()
        .set_len(17 * 1024 * 1024)
        .unwrap();
    assert_eq!(
        go(&e, &huge, ID_A).unwrap_err(),
        PublishError::WontOverwrite
    );
    let missing = e.out.path().join("nope/x.xlsx");
    assert_eq!(go(&e, &missing, ID_A).unwrap_err(), PublishError::BadTarget);
}

#[test]
fn private_vault_folders_are_refused() {
    let e = env(&["a"]);
    for folder in ["_data/books", "_system", ".hidden", "notes/.git"] {
        let d = e.paths.vault().join(folder);
        fs::create_dir_all(&d).unwrap();
        assert_eq!(
            go(&e, &d.join("x.xlsx"), ID_A).unwrap_err(),
            PublishError::BadTarget,
            "{folder}"
        );
    }
    let ok = e.paths.vault().join("exports");
    fs::create_dir_all(&ok).unwrap();
    go(&e, &ok.join("x.xlsx"), ID_A).unwrap();
}

#[test]
fn hostile_text_never_becomes_a_formula() {
    let e = env(&[]);
    let hostile = ["=1+1", "+1", "-1", "@SUM(A1)", "\tx", "\rx"];
    for (i, name) in hostile.iter().enumerate() {
        let c = e.books.add_customer(name).unwrap();
        let mut row = new_row(c);
        row.amount = 10 + i as i64;
        e.books.add_row(row).unwrap();
    }
    let t = e.out.path().join("l.xlsx");
    go(&e, &t, ID_A).unwrap();
    let snap = Snapshot::from_json(&fs::read(snap_path(&e, ID_A)).unwrap()).unwrap();
    assert_eq!(snap.rows.len(), 6);
    assert!(
        snap.rows
            .iter()
            .all(|r| r.cells.iter().all(|c| c.formula.is_none()))
    );
    // The text reads back as the text the ledger holds, with no quote or space added in front.
    let stored: Vec<String> = e
        .books
        .customers()
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    let back: Vec<&str> = snap
        .rows
        .iter()
        .map(|r| r.cells[2].value.as_str())
        .collect();
    assert_eq!(back, stored.iter().map(String::as_str).collect::<Vec<_>>());
    for lead in ['=', '+', '-', '@'] {
        assert!(back.iter().any(|n| n.starts_with(lead)), "{lead}");
    }
}

#[test]
fn errors_and_debug_carry_no_names() {
    let e = env(&["Ada Example", "Bo Sample"]);
    let t = e.out.path().join("ledger.xlsx");
    let report = go(&e, &t, ID_A).unwrap();
    let spec = books_spec(&e.books, &e.cur).unwrap();
    let snap = Snapshot::from_json(&fs::read(snap_path(&e, ID_A)).unwrap()).unwrap();
    // Every error a real refusal produces, not the enum's fixed strings alone.
    let blocker = e.out.path().join("Ada Example.xlsx");
    fs::write(&blocker, b"not ours").unwrap();
    let copy = e.out.path().join("Bo Sample copy.xlsx");
    fs::copy(&t, &copy).unwrap();
    let errs = [
        go(&e, &blocker, ID_B).unwrap_err(),
        go(&e, &copy, ID_B).unwrap_err(),
        go(&e, &e.out.path().join("Ada Example/x.xlsx"), ID_B).unwrap_err(),
    ];
    let mut shown = vec![
        format!("{spec:?}"),
        format!("{snap:?}"),
        format!("{report:?}"),
    ];
    for err in errs {
        shown.push(format!("{err} {err:?}"));
    }
    for text in shown {
        for secret in ["Ada Example", "Bo Sample", "Ada", "Sample"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        assert!(!text.contains('/'), "{text}");
    }
}
