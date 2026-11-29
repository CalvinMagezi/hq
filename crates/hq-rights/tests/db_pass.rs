mod common;

use common::*;
use hq_rights::scan;

#[test]
fn a_table_added_later_is_reached_without_listing_it() {
    let f = fixture();
    let before = scan(&f.roots, NAME).unwrap().database.matches;
    let c = rusqlite::Connection::open(f.roots.database.as_ref().unwrap()).unwrap();
    c.execute_batch(&format!(
        "CREATE TABLE later_feature(x TEXT, y TEXT, z INTEGER, b BLOB);
         INSERT INTO later_feature VALUES ('{NAME}', 'none', 7, x'00');
         CREATE VIRTUAL TABLE later_fts USING fts5(body);
         INSERT INTO later_fts VALUES ('about {NAME}');"
    ))
    .unwrap();
    drop(c);
    let after = scan(&f.roots, NAME).unwrap().database;
    // The plain table, the FTS table, and the FTS content shadow table each hold one copy.
    assert_eq!(after.matches, before + 3);
    assert!(after.binary_values_not_read >= 1);
}

#[test]
fn the_migrated_schema_has_no_table_the_pass_cannot_read() {
    let f = fixture();
    let d = scan(&f.roots, NAME).unwrap().database;
    assert_eq!(d.tables_unreadable, 0);
    assert!(d.tables_scanned > 50, "{}", d.tables_scanned);
}

#[test]
fn fts_tables_are_scanned() {
    let f = fixture();
    let c = rusqlite::Connection::open(f.roots.database.as_ref().unwrap()).unwrap();
    c.execute(
        "INSERT INTO chat_messages (message_id, thread_id, role, content, created_at) VALUES ('m1','t1','user',?1,'2026-01-01')",
        [format!("hello {NAME}")],
    )
    .unwrap();
    // chat_messages and its trigger-fed chat_fts each hold one copy.
    let n: i64 = c
        .query_row(
            "SELECT count(*) FROM chat_fts WHERE chat_fts MATCH 'zyxqv'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);
    drop(c);
    let d = scan(&f.roots, NAME).unwrap().database;
    assert!(d.matches >= 3, "{}", d.matches);
}

fn extra_table(f: &Fixture, sql: &str) {
    let c = rusqlite::Connection::open(f.roots.database.as_ref().unwrap()).unwrap();
    c.execute_batch(sql).unwrap();
}

#[test]
fn a_blob_declared_column_that_holds_text_is_counted() {
    let f = fixture();
    let before = scan(&f.roots, NAME).unwrap().database.matches;
    extra_table(
        &f,
        &format!("CREATE TABLE blobby(b BLOB); INSERT INTO blobby VALUES ('{NAME}');"),
    );
    assert_eq!(scan(&f.roots, NAME).unwrap().database.matches, before + 1);
}

#[test]
fn a_generated_column_is_counted() {
    let f = fixture();
    let before = scan(&f.roots, NAME).unwrap().database.matches;
    extra_table(
        &f,
        &format!(
            "CREATE TABLE gen(n TEXT, copy TEXT GENERATED ALWAYS AS (lower(n)) STORED);
             INSERT INTO gen(n) VALUES ('{NAME}');"
        ),
    );
    // The plain column and its stored copy.
    assert_eq!(scan(&f.roots, NAME).unwrap().database.matches, before + 2);
}

#[test]
fn numeric_cells_are_counted() {
    let f = fixture();
    extra_table(
        &f,
        "CREATE TABLE nums(i INTEGER, r REAL, t TEXT);
         INSERT INTO nums VALUES (5550123456, 7770.5, 'x');",
    );
    let d = scan(&f.roots, "5550123456").unwrap().database;
    assert_eq!(d.matches, 1);
    assert_eq!(d.values_with_name, 1);
    assert_eq!(scan(&f.roots, "7770.5").unwrap().database.matches, 1);
}

#[test]
fn a_value_with_a_nul_before_the_name_is_counted() {
    let f = fixture();
    extra_table(
        &f,
        &format!(
            "CREATE TABLE nul(t TEXT); INSERT INTO nul VALUES ('x' || char(0) || ' {NAME} and {NAME}');"
        ),
    );
    let d = scan(&f.roots, NAME).unwrap().database;
    assert!(d.matches >= 3, "{}", d.matches);
}
