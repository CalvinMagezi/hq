mod common;

use common::*;
use hq_rights::{Error, Outcome, Place, RootKind, Thing};

fn books_text(b: &Books) -> String {
    std::fs::read_to_string(b.roots.vault.join(hq_books::store::CUSTOMERS_REL)).unwrap()
}

fn sql(b: &Books, sql: &str) {
    let c = rusqlite::Connection::open(b.roots.database.as_ref().unwrap()).unwrap();
    c.execute_batch(sql).unwrap();
}

#[test]
fn a_clean_erase_is_remaining_and_leaves_the_other_customer() {
    let b = books_fixture();
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!(r.outcome, Outcome::Remaining);
    assert!(r.changed_books && r.customers_removed == 1);
    let text = books_text(&b);
    assert!(!text.contains("Zyxqv") && text.contains(OTHER));
}

#[test]
fn a_wrong_typed_name_or_id_changes_nothing() {
    let b = books_fixture();
    let before = hash_tree(&b.roots.vault);
    assert_eq!(
        erase(&b.roots, b.id, OTHER).unwrap_err(),
        Error::NameMismatch
    );
    assert_eq!(
        hash_tree(&b.roots.vault),
        before,
        "a refused call changed the tree"
    );
    assert_eq!(
        erase(&b.roots, b.id, "  zyxqv plumtree ").map(|_| ()),
        Ok(())
    );
    let b = books_fixture();
    let before2 = hash_tree(&b.roots.vault);
    let bogus = hq_books::CustomerId(b.other.0 + 5);
    assert_eq!(
        erase(&b.roots, bogus, NAME).unwrap_err(),
        Error::UnknownCustomer
    );
    assert_eq!(hash_tree(&b.roots.vault), before2);
}

#[test]
fn rows_left_after_a_hand_deleted_customer_line_are_incomplete_and_untouched() {
    let b = books_fixture();
    let p = b.roots.vault.join(hq_books::store::LEDGER_REL);
    let note = std::fs::read_to_string(&p).unwrap();
    let row = format!(
        "| r1 | draft | agreed | {} | 2026-03-01 | m |  | ok |  | 1.00 |",
        b.id
    );
    std::fs::write(&p, note.replacen("\n```\n", &format!("\n{row}\n```\n"), 1)).unwrap();
    let people = b.roots.vault.join(hq_books::store::CUSTOMERS_REL);
    let kept: Vec<String> = books_text(&b)
        .lines()
        .filter(|l| !l.contains(NAME))
        .map(str::to_owned)
        .collect();
    std::fs::write(&people, kept.join("\n")).unwrap();
    let h = hash_tree(&b.roots.vault);
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!(hash_tree(&b.roots.vault), h);
    assert_eq!((r.changed_books, r.books_unreadable_lines), (false, 1));
    assert_eq!(r.outcome, Outcome::Incomplete);
}

#[test]
fn a_read_back_state_file_is_not_an_unreadable_snapshot() {
    let b = books_fixture();
    let dir = b.roots.vault.join("_data/books/exchange");
    write(&dir.join("a.snap.json"), b"{\"target\": \"out.xlsx\"}");
    write(&dir.join("a.state.json"), b"{\"applied\": []}");
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!((r.published_workbooks, r.snapshots_unreadable), (1, 0));
    assert_eq!(r.outcome, Outcome::Remaining);
}

#[cfg(unix)]
#[test]
fn a_linked_snapshot_counts_as_unreadable() {
    let b = books_fixture();
    let dir = b.roots.vault.join("_data/books/exchange");
    let elsewhere = b.dir.path().join("elsewhere.json");
    write(&elsewhere, b"{\"target\": \"out.xlsx\"}");
    std::fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.join("a.snap.json")).unwrap();
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!(r.snapshots_unreadable, 1);
    assert_eq!(r.outcome, Outcome::Incomplete);
    assert!(elsewhere.exists());
}

#[cfg(unix)]
#[test]
fn a_linked_folder_of_any_name_in_the_exchange_counts_as_unreadable() {
    let b = books_fixture();
    let dir = b.roots.vault.join("_data/books/exchange");
    let elsewhere = b.dir.path().join("elsewhere");
    write(
        &elsewhere.join("a.snap.json"),
        b"{\"target\": \"out.xlsx\"}",
    );
    std::fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.join("shared")).unwrap();
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!(r.snapshots_unreadable, 1);
    assert_eq!(r.published_workbooks, 0);
    assert_eq!(r.outcome, Outcome::Incomplete);
    assert!(elsewhere.join("a.snap.json").exists());
}

#[cfg(unix)]
#[test]
fn a_linked_exchange_folder_is_unreadable_and_its_target_is_not_counted() {
    let b = books_fixture();
    let books_dir = b.roots.vault.join("_data/books");
    let elsewhere = b.dir.path().join("elsewhere");
    write(
        &elsewhere.join("a.snap.json"),
        b"{\"target\": \"out.xlsx\"}",
    );
    std::os::unix::fs::symlink(&elsewhere, books_dir.join("exchange")).unwrap();
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!(r.snapshots_unreadable, 1);
    assert_eq!(r.published_workbooks, 0);
    assert_eq!(r.outcome, Outcome::Incomplete);
    assert!(elsewhere.join("a.snap.json").exists());
}

#[test]
fn a_note_that_mentions_the_person_is_listed_and_never_touched() {
    let b = books_fixture();
    let note = b.roots.vault.join(format!("Notebooks/clients/{NAME}.md"));
    write(&note, format!("meeting with {NAME} today\n").as_bytes());
    write(
        &b.roots.vault.join("Notebooks/x.md"),
        b"The annual review of Zyxqvs\n",
    );
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!(r.outcome, Outcome::Remaining);
    assert_eq!(
        std::fs::read(&note).unwrap(),
        format!("meeting with {NAME} today\n").as_bytes()
    );
    let items = r.after.as_ref().unwrap().items();
    assert!(items.iter().any(|i| i.thing == Thing::File
        && i.root() == Some(RootKind::Vault)
        && i.path().is_some_and(|p| p.ends_with(format!("{NAME}.md")))));
}

#[test]
fn whole_words_are_listed_and_longer_words_are_counted_apart() {
    let b = books_fixture();
    write(
        &b.roots.vault.join("Notebooks/a.md"),
        b"Ann paid. The annual report.\n",
    );
    write(&b.roots.vault.join("Notebooks/b.md"), b"only annual here\n");
    let l = locate(&b.roots, "Ann").unwrap();
    let shown: Vec<_> = l
        .items()
        .iter()
        .map(|i| i.path().map(|p| p.to_owned()))
        .collect();
    let files = l.items().iter().filter(|i| {
        i.path()
            .is_some_and(|p| p.extension().is_some_and(|e| e == "md"))
    });
    assert_eq!(files.count(), 1, "{shown:?}");
    assert!(l.inside_word_hits() >= 2);
    assert!(!l.truncated());
}

#[test]
fn a_name_in_a_topic_is_listed_under_its_chat() {
    let b = books_fixture();
    sql(&b, &format!(
        "INSERT INTO chat_threads (thread_id, title, created_at, updated_at) VALUES ('t1', 'main', 'a', 'a');
         INSERT INTO topics (id, thread_id, tag, name, created_at, last_activity_at)
           VALUES ('tp1', 't1', 'site', '{NAME} website', 'a', 'a');
         INSERT INTO topic_tag_aliases (tag, topic_id) VALUES ('{NAME}-old', 'tp1');"));
    let l = locate(&b.roots, NAME).unwrap();
    let hits = l
        .items()
        .iter()
        .filter(|i| i.thing == Thing::ChatThread && i.id() == Some("t1"))
        .count();
    assert!(hits >= 1, "the topic's name is found under its chat");
    assert!(l.looked_everywhere());
}

#[test]
fn database_things_are_listed_by_what_the_person_can_open() {
    let b = books_fixture();
    sql(&b, &format!(
        "INSERT INTO chat_threads (thread_id, title, created_at, updated_at) VALUES ('t1', '{NAME}', 'a', 'a');
         CREATE TABLE later_feature(x TEXT); INSERT INTO later_feature VALUES ('{NAME}');"));
    let l = locate(&b.roots, NAME).unwrap();
    assert!(l.items().iter().any(|i| i.thing == Thing::ChatThread
        && i.id() == Some("t1")
        && i.place == Place::Database));
    assert!(
        l.not_editable_hits() >= 1,
        "an unmapped table is counted as not editable"
    );
    assert!(l.looked_everywhere());
}

#[test]
fn a_cut_list_says_so_and_is_never_complete() {
    let b = books_fixture();
    for n in 0..(hq_rights::MAX_ITEMS + 5) {
        write(
            &b.roots.vault.join(format!("Notebooks/n{n}.md")),
            format!("{NAME}\n").as_bytes(),
        );
    }
    let l = locate(&b.roots, NAME).unwrap();
    assert_eq!(l.items().len(), hq_rights::MAX_ITEMS);
    assert!(l.truncated() && !l.complete());
    assert!(
        l.listed_hits() > hq_rights::MAX_ITEMS as u64,
        "hits past the cut are still counted"
    );
}

#[test]
fn locate_is_read_only_and_its_debug_shows_no_name() {
    let b = books_fixture();
    write(
        &b.roots.vault.join(format!("Notebooks/{NAME}.md")),
        NAME.as_bytes(),
    );
    let (h, m) = (hash_tree(b.dir.path()), mtimes(b.dir.path()));
    let l = locate(&b.roots, NAME).unwrap();
    assert_eq!(hash_tree(b.dir.path()), h);
    assert_eq!(mtimes(b.dir.path()), m);
    let shown = format!("{l:?} {:?}", l.items());
    assert!(
        !shown.to_lowercase().contains("zyxqv") && !shown.contains("Notebooks"),
        "{shown}"
    );
}

#[test]
fn a_published_workbook_is_counted_never_deleted_and_is_remaining() {
    let b = books_fixture();
    let book = b.dir.path().join("published.xlsx");
    std::fs::write(&book, b"zip").unwrap();
    let snap = b.roots.vault.join("_data/books/exchange/a.snap.json");
    write(
        &snap,
        format!("{{\"target\": {:?}, \"rows\": []}}", book.to_string_lossy()).as_bytes(),
    );
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!((r.published_workbooks, r.snapshots_swept), (1, 1));
    assert!(book.exists() && !snap.exists());
    assert_eq!(r.outcome, Outcome::Remaining);
}

#[test]
fn a_real_backup_is_remaining_and_a_lookalike_is_read() {
    let b = books_fixture();
    let dir = b.roots.vault.join("_data/backups");
    write(
        &dir.join("hq-backup-20260101T000000Z.hqbak"),
        b"HQBACKUP\0\0",
    );
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!(r.outcome, Outcome::Remaining);
    assert_eq!(r.after.as_ref().unwrap().backup_files, 1);
    let b = books_fixture();
    write(
        &b.roots
            .vault
            .join("_data/backups/hq-backup-20260101T000000Z.hqbak"),
        NAME.as_bytes(),
    );
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!(r.after.as_ref().unwrap().backup_files, 0);
    assert!(r.after.as_ref().unwrap().total_found() > 0);
}

#[test]
fn an_unreadable_book_line_is_incomplete() {
    let b = books_fixture();
    let p = b.roots.vault.join(hq_books::store::LEDGER_REL);
    let note = std::fs::read_to_string(&p).unwrap();
    let shifted = format!(
        "| r1 | draft | agreed | x | {} | 2026-03-01 | m |  |  | ok | 1.00 |",
        b.id
    );
    std::fs::write(
        &p,
        note.replacen("\n```\n", &format!("\n{shifted}\n```\n"), 1),
    )
    .unwrap();
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert_eq!(r.books_unreadable_lines, 1);
    assert_eq!(r.outcome, Outcome::Incomplete);
}

#[test]
fn a_customer_already_gone_is_read_only() {
    let b = books_fixture();
    erase(&b.roots, b.id, NAME).unwrap();
    write(
        &b.roots.vault.join("Notebooks/a.md"),
        format!("{NAME}\n").as_bytes(),
    );
    let h = hash_tree(b.dir.path());
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert!(!r.changed_books && r.outcome == Outcome::Remaining);
    assert_eq!(hash_tree(b.dir.path()), h);
    assert_eq!(r.after.as_ref().unwrap().items().len(), 1);
}

#[test]
#[should_panic(expected = "outside the temp folder")]
fn the_test_guard_refuses_a_root_outside_the_temp_folder() {
    let roots = hq_rights::Roots {
        vault: std::path::PathBuf::from("/hq-rights-guard-test/vault"),
        database: None,
        hq_home: None,
        log_dirs: vec![],
    };
    assert_temp_roots(&roots);
}

#[test]
fn no_database_root_ends_incomplete() {
    let b = books_fixture();
    let roots = hq_rights::Roots {
        vault: b.roots.vault.clone(),
        database: None,
        hq_home: None,
        log_dirs: vec![],
    };
    let r = erase(&roots, b.id, NAME).unwrap();
    assert_eq!(r.outcome, Outcome::Incomplete);
}

#[test]
fn a_hand_edit_on_another_customer_line_does_not_block_the_erase() {
    let b = books_fixture();
    let p = b.roots.vault.join(hq_books::store::CUSTOMERS_REL);
    let text = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, text.replace(&format!("| {} |", b.other), "| x9 |")).unwrap();
    let r = erase(&b.roots, b.id, NAME).unwrap();
    assert!(r.changed_books && r.customers_removed == 1);
}

#[test]
fn a_customer_line_whose_name_cannot_be_read_is_refused_untouched() {
    let b = books_fixture();
    let p = b.roots.vault.join(hq_books::store::CUSTOMERS_REL);
    let text = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, text.replace(NAME, &format!("{NAME} | a | b"))).unwrap();
    let h = hash_tree(&b.roots.vault);
    assert!(erase(&b.roots, b.id, NAME).is_err());
    assert_eq!(hash_tree(&b.roots.vault), h);
}

#[test]
fn a_database_hit_is_one_item_and_never_the_database_file() {
    let b = books_fixture();
    sql(
        &b,
        &format!(
            "INSERT INTO chat_threads (thread_id, title, created_at, updated_at) VALUES ('t1', '{NAME}', 'a', 'a');"
        ),
    );
    let l = locate(&b.roots, NAME).unwrap();
    let others: Vec<_> = l
        .items()
        .iter()
        .filter(|i| i.place != Place::BooksLedger)
        .collect();
    assert_eq!(others.len(), 1, "{others:?}");
    assert_eq!(others[0].thing, Thing::ChatThread);
    assert!(
        l.not_editable_hits() >= 1,
        "the file bytes are only counted"
    );
}

#[test]
fn logs_are_counted_and_never_listed() {
    let b = books_fixture();
    let logs = b.dir.path().join("logs");
    write(&logs.join("a.log"), format!("{NAME}\n").as_bytes());
    let roots = hq_rights::Roots {
        log_dirs: vec![logs],
        ..b.roots.clone()
    };
    let l = locate(&roots, NAME).unwrap();
    assert!(
        l.items().iter().all(|i| i.place == Place::BooksLedger),
        "{:?}",
        l.items()
    );
    assert!(l.not_editable_hits() >= 1);
}

#[test]
fn a_binary_file_named_for_the_person_keeps_its_binary_flag() {
    let b = books_fixture();
    let mut body = vec![0u8];
    body.extend_from_slice(NAME.as_bytes());
    write(&b.roots.vault.join(format!("Notebooks/{NAME}.bin")), &body);
    let l = locate(&b.roots, NAME).unwrap();
    let named = format!("{NAME}.bin");
    let item = l
        .items()
        .iter()
        .find(|i| i.path().is_some_and(|p| p.ends_with(&named)))
        .unwrap();
    assert!(item.binary && !item.name_only);
}

#[cfg(unix)]
#[test]
#[should_panic(expected = "symlink")]
fn the_test_guard_refuses_a_root_that_is_a_link() {
    let b = books_fixture();
    let link = b.dir.path().join("linked");
    std::os::unix::fs::symlink(&b.roots.vault, &link).unwrap();
    let roots = hq_rights::Roots {
        vault: link,
        database: None,
        hq_home: None,
        log_dirs: vec![],
    };
    assert_temp_roots(&roots);
}

#[cfg(unix)]
#[test]
fn links_met_in_a_root_are_counted_not_followed() {
    let b = books_fixture();
    let outside = b.dir.path().join("outside");
    write(&outside.join("n.md"), NAME.as_bytes());
    std::fs::create_dir_all(b.roots.vault.join("Notebooks")).unwrap();
    std::os::unix::fs::symlink(&outside, b.roots.vault.join("Notebooks/link")).unwrap();
    let l = locate(&b.roots, NAME).unwrap();
    assert_eq!(l.links_not_followed, 1);
    assert!(l.items().iter().all(|i| i.place == Place::BooksLedger));
}
