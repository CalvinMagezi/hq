//! A migrated database kept beside the test binaries, so a test copies it instead of running every
//! migration again.
//!
//! Most of the suite opens a database, and running all the migrations took 0.8 s of a debug build
//! each time. The first test of a build writes the finished database next to its own binary (in
//! `target/<profile>/deps`); the rest copy it. Its name carries a hash of the migrations and of the
//! code that runs them, so a changed migration makes a new one.
//!
//! Only a debug build running from cargo's `deps` folder uses it. An installed `hq` always runs the
//! real migrations, and so does a test that sets `HQ_TEST_REAL_MIGRATIONS=1`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::Result;
use rusqlite::Connection;
use rusqlite::backup::Backup;

use crate::migrations;

/// The template for this build, made if it is not there yet. `None` outside a test binary, or when
/// it cannot be made: the caller then runs the migrations as usual.
pub(crate) fn path() -> Option<&'static Path> {
    static TEMPLATE: OnceLock<Option<PathBuf>> = OnceLock::new();
    TEMPLATE
        .get_or_init(|| {
            if !cfg!(debug_assertions) || std::env::var_os("HQ_TEST_REAL_MIGRATIONS").is_some() {
                return None;
            }
            let exe = std::env::current_exe().ok()?;
            let deps = exe
                .parent()
                .filter(|d| d.file_name().is_some_and(|n| n == "deps"))?;
            ensure(deps).ok()
        })
        .as_deref()
}

/// Fills the empty database behind `conn` with the template.
pub(crate) fn copy_into(conn: &mut Connection, template: &Path) -> Result<()> {
    let source = Connection::open_with_flags(
        template,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    Backup::new(&source, conn)?.run_to_completion(i32::MAX, std::time::Duration::ZERO, None)?;
    Ok(())
}

/// A migrated database in memory on one plain connection, for this crate's unit tests.
#[cfg(test)]
pub(crate) fn memory() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    if let Some(template) = path() {
        copy_into(&mut conn, template).unwrap();
    }
    // Finds everything recorded when the copy was made, and does the work when it was not.
    migrations::run(&conn).unwrap();
    conn
}

fn ensure(dir: &Path) -> Result<PathBuf> {
    let target = dir.join(format!("hq-test-db-{}.db", migrations::fingerprint()));
    if target.is_file() {
        return Ok(target);
    }
    // Several test processes may get here at once: each writes its own file and the rename makes
    // the last one win, whole.
    let draft = dir.join(format!(
        "hq-test-db-{}.{}.tmp",
        migrations::fingerprint(),
        std::process::id()
    ));
    let made = build(&draft).and_then(|()| Ok(std::fs::rename(&draft, &target)?));
    if made.is_err() {
        let _ = std::fs::remove_file(&draft);
        // Windows refuses to replace a file another test is reading, which is then the one to use.
        if target.is_file() {
            return Ok(target);
        }
    }
    made.map(|()| target)
}

fn build(at: &Path) -> Result<()> {
    let _ = std::fs::remove_file(at);
    let conn = Connection::open(at)?;
    conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL; PRAGMA foreign_keys=ON;")?;
    migrations::run(&conn)?;
    conn.close().map_err(|(_, e)| e.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything that makes a database what it is, apart from the times the migrations wrote.
    fn shape(conn: &Connection) -> Vec<String> {
        let mut out = Vec::new();
        let mut stmt = conn
            .prepare(
                "SELECT type, name, tbl_name, COALESCE(sql, '') FROM sqlite_master ORDER BY 1, 2",
            )
            .unwrap();
        let rows = stmt
            .query_map([], |r| {
                Ok(format!(
                    "{} {} {} {}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?
                ))
            })
            .unwrap();
        out.extend(rows.map(|r| r.unwrap()));
        let mut stmt = conn
            .prepare("SELECT version FROM schema_version ORDER BY 1")
            .unwrap();
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
        out.extend(rows.map(|r| r.unwrap()));
        for pragma in ["auto_vacuum", "page_size", "user_version", "encoding"] {
            let v: String = conn
                .query_row(
                    &format!("SELECT CAST({pragma} AS TEXT) FROM pragma_{pragma}"),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            out.push(format!("{pragma}={v}"));
        }
        out
    }

    /// The template stands in for the migrations in almost every test, so it must be the database
    /// they make.
    #[test]
    fn a_copied_database_is_what_the_migrations_make() {
        let dir = tempfile::tempdir().unwrap();
        let template = ensure(dir.path()).unwrap();
        let mut copy = Connection::open_in_memory().unwrap();
        copy_into(&mut copy, &template).unwrap();

        let real = Connection::open_in_memory().unwrap();
        real.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")
            .unwrap();
        migrations::run(&real).unwrap();
        assert_eq!(shape(&copy), shape(&real));

        let leftovers = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(leftovers, 1, "no draft or journal is left beside it");
    }
}
