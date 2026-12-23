//! A ready database for tests, so each test copies one instead of running every migration.
//!
//! nextest starts a process per test, and thousands of them open an in-memory database. Running all
//! the migrations took most of each one's time. The first test process to need it keeps the result
//! as a file in this crate's build folder, named after the migrations' own text, and the rest copy
//! that. Any problem with the file means the migrations run as they always did.
//!
//! Only debug builds have this. [`crate::Database::open_memory`], which only tests use, always looks
//! for it; a new database file does only under nextest, so an HQ somebody runs from a debug build
//! makes its database the way a release does.

#[cfg(debug_assertions)]
mod kept {
    use rusqlite::{Connection, OpenFlags, backup::Backup};
    use std::path::{Path, PathBuf};

    fn path() -> PathBuf {
        let name = format!("migrated-{:016x}.db", crate::migrations::fingerprint());
        Path::new(env!("OUT_DIR")).join(name)
    }

    /// Fills the empty `conn` from the kept file. False, with `conn` still empty, when there is none.
    pub(crate) fn load(conn: &mut Connection) -> bool {
        copy(&path(), conn).is_ok()
    }

    /// [`load`] for a new database file, and only when nextest is what runs this process.
    pub(crate) fn load_in_a_test_run(conn: &mut Connection) {
        // Two openers can race for a new file: whoever comes second leaves it to the migrations.
        let empty = |c: &Connection| {
            c.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))
                .is_ok_and(|n: i64| n == 0)
        };
        if std::env::var_os("NEXTEST").is_some() && empty(conn) {
            load(conn);
        }
    }

    fn copy(from: &Path, into: &mut Connection) -> rusqlite::Result<()> {
        let source = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        pages(&source, into)
    }

    fn pages(from: &Connection, into: &mut Connection) -> rusqlite::Result<()> {
        Backup::new(from, into)?.run_to_completion(i32::MAX, std::time::Duration::ZERO, None)
    }

    /// Keeps `conn` for the next process. Written under another name first, so nobody copies half.
    pub(crate) fn keep(conn: &Connection) {
        let path = path();
        let part = path.with_extension(format!("{}.part", std::process::id()));
        // Not `VACUUM INTO`: that writes through the source's own file system, which for a shared
        // in-memory database is memory too.
        let written = Connection::open(&part).and_then(|mut file| pages(conn, &mut file));
        if written.is_err() || std::fs::rename(&part, &path).is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn schema(conn: &Connection) -> Vec<String> {
            conn.prepare("SELECT type || name || coalesce(sql, '') FROM sqlite_master ORDER BY 1")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        }

        #[test]
        fn a_copied_database_is_the_one_the_migrations_make() {
            let made = Connection::open_in_memory().unwrap();
            crate::migrations::run(&made).unwrap();

            let _ = std::fs::remove_file(path());
            crate::Database::open_memory().unwrap();
            assert!(path().exists(), "the first database opened is kept");
            let mut copied = Connection::open_in_memory().unwrap();
            assert!(load(&mut copied));
            assert_eq!(schema(&copied), schema(&made));
            let mode = |c: &Connection| -> i64 {
                c.query_row("PRAGMA auto_vacuum", [], |row| row.get(0))
                    .unwrap()
            };
            assert_eq!(mode(&copied), mode(&made));
            let before = schema(&copied).len();
            crate::migrations::run(&copied).unwrap();
            assert_eq!(schema(&copied).len(), before, "nothing is left to run");
        }

        #[test]
        fn a_damaged_or_missing_file_is_not_used() {
            let dir = tempfile::tempdir().unwrap();
            let mut conn = Connection::open_in_memory().unwrap();
            assert!(copy(&dir.path().join("none.db"), &mut conn).is_err());
            let bad = dir.path().join("bad.db");
            std::fs::write(&bad, b"not a database, only some text that is long enough").unwrap();
            assert!(copy(&bad, &mut conn).is_err());
            crate::migrations::run(&conn).unwrap();
        }
    }
}

#[cfg(debug_assertions)]
pub(crate) use kept::{keep, load, load_in_a_test_run};

#[cfg(not(debug_assertions))]
pub(crate) fn load(_: &mut rusqlite::Connection) -> bool {
    false
}

#[cfg(not(debug_assertions))]
pub(crate) fn keep(_: &rusqlite::Connection) {}

#[cfg(not(debug_assertions))]
pub(crate) fn load_in_a_test_run(_: &mut rusqlite::Connection) {}
