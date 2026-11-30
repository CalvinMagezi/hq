//! The table pass: reads the schema at run time and counts the name in every column of every
//! ordinary and virtual table, so a table added by a later migration is covered without a list.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};

use crate::error::{Error, Result};
use crate::needle::Needle;
use crate::report::DatabaseCount;

/// How the file is opened, chosen from the side files that exist, because opening a WAL database
/// can itself write: a read-only connection creates a missing -wal and -shm.
pub(crate) enum Mode {
    /// A -wal and -shm exist, as for a running HQ. A plain read-only connection reads through the
    /// WAL like any reader and cannot write the database or the WAL. It may touch the -shm file
    /// (read marks live there), and no other file.
    Live,
    /// No -wal content to read and nothing to create. `immutable=1` stops SQLite making side files.
    /// Wrong for a live database, so it is used only when no -wal, -shm or -journal exists.
    Quiet,
    /// A -wal holds data but there is no -shm: reading it would mean creating one. Skipped.
    Unreplayed,
    /// A -journal exists: it may be a hot rollback journal, which only a writer can replay, and
    /// `immutable=1` would ignore it. Skipped.
    HotJournal,
}

fn side(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    s.into()
}

/// Which side files exist, by identity rather than size (a live -wal grows), so a file created,
/// removed or replaced during the scan shows.
#[derive(PartialEq, Eq)]
pub(crate) struct SideFiles {
    wal: Option<u64>,
    wal_has_data: bool,
    shm: Option<u64>,
    journal: bool,
}

#[cfg(unix)]
fn identity(m: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::ino(m)
}

#[cfg(not(unix))]
fn identity(_: &std::fs::Metadata) -> u64 {
    0
}

pub(crate) fn side_files(path: &Path) -> SideFiles {
    let wal = std::fs::symlink_metadata(side(path, "-wal")).ok();
    SideFiles {
        wal_has_data: wal.as_ref().is_some_and(|m| m.len() > 0),
        wal: wal.as_ref().map(identity),
        shm: std::fs::symlink_metadata(side(path, "-shm"))
            .ok()
            .as_ref()
            .map(identity),
        journal: std::fs::symlink_metadata(side(path, "-journal")).is_ok(),
    }
}

impl SideFiles {
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        (self.wal, self.shm, self.journal) == (other.wal, other.shm, other.journal)
    }

    pub(crate) fn mode(&self) -> Mode {
        match (self.wal, self.shm) {
            _ if self.journal => Mode::HotJournal,
            (Some(_), Some(_)) => Mode::Live,
            (Some(_), None) if self.wal_has_data => Mode::Unreplayed,
            _ => Mode::Quiet,
        }
    }
}

/// A `file:` URI for `path` with `immutable=1`. Unix paths are raw bytes, percent-encoded. Other
/// platforms (written for Windows, not run there) need `C:\x` as `file:/C:/x`.
fn uri_of(path: &Path) -> Option<String> {
    #[cfg(unix)]
    let raw: Vec<u8> = path.as_os_str().as_encoded_bytes().to_vec();
    #[cfg(not(unix))]
    let raw: Vec<u8> = {
        let text = path.to_str()?;
        let text = text
            .strip_prefix(r"\\?\")
            .unwrap_or(text)
            .replace('\\', "/");
        let text = if text.starts_with('/') {
            text
        } else {
            format!("/{text}")
        };
        text.into_bytes()
    };
    let mut out = String::from("file:");
    for b in raw {
        match b {
            b'%' | b'?' | b'#' | 0..=0x20 | 0x7f.. => out.push_str(&format!("%{b:02X}")),
            _ => out.push(b as char),
        }
    }
    out.push_str("?immutable=1");
    Some(out)
}

pub(crate) fn open_read_only(path: &Path, mode: &Mode) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = match mode {
        Mode::Quiet => {
            // An absolute path, so a leading "//" can never be read as a URI authority.
            let abs = std::fs::canonicalize(path).map_err(|_| Error::Database(-1))?;
            let uri = uri_of(&abs).ok_or(Error::Database(-1))?;
            Connection::open_with_flags(uri, flags | OpenFlags::SQLITE_OPEN_URI)?
        }
        _ => Connection::open_with_flags(path, flags)?,
    };
    conn.execute_batch("PRAGMA query_only = ON;")?;
    Ok(conn)
}

pub(crate) fn quote(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

pub(crate) fn scan_database(path: &Path, needle: &Needle) -> Result<DatabaseCount> {
    let mut out = DatabaseCount::default();
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        out.not_found = true;
        return Ok(out);
    };
    if !meta.file_type().is_file() {
        out.not_regular_file = true;
        return Ok(out);
    }
    out.present = true;
    let before = side_files(path);
    let mode = before.mode();
    match mode {
        Mode::Unreplayed => {
            out.skipped_unreplayed_wal = true;
            return Ok(out);
        }
        Mode::HotJournal => {
            out.skipped_hot_journal = true;
            return Ok(out);
        }
        Mode::Live | Mode::Quiet => {}
    }
    let conn = open_read_only(path, &mode)?;
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    for table in tables {
        match scan_table(&conn, &table, needle) {
            Ok(t) => {
                out.tables_scanned += 1;
                out.columns_scanned += t.columns;
                out.matches += t.matches;
                out.values_with_name += t.values;
                out.binary_values_not_read += t.blobs;
            }
            Err(_) => out.tables_unreadable += 1,
        }
    }
    drop(conn);
    // The mode was chosen from a stat before the open. If HQ started or stopped in between, or the
    // open made a side file, say so: this cannot be prevented, only seen.
    out.side_files_changed = !before.same_as(&side_files(path));
    Ok(out)
}

#[derive(Default)]
struct TableCount {
    columns: u64,
    matches: u64,
    values: u64,
    blobs: u64,
}

fn scan_table(conn: &Connection, table: &str, needle: &Needle) -> rusqlite::Result<TableCount> {
    // xinfo, unlike table_info, lists generated columns (hidden = 2 or 3) as well as ordinary ones
    // (0). Hidden = 1 is a virtual table's own helper column, not stored data.
    let columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_xinfo(?1) WHERE hidden IN (0, 2, 3)")?
        .query_map([table], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let t = quote(table);
    let mut out = TableCount::default();
    for col in &columns {
        let c = quote(col);
        let blob_sql = format!("SELECT count(*) FROM {t} WHERE typeof({c}) = 'blob'");
        let blobs: i64 = conn.query_row(&blob_sql, [], |r| r.get(0))?;
        out.blobs += blobs.max(0) as u64;
        out.columns += 1;
        // Text, integers and reals are searched as text. Byte lengths, not character lengths: the
        // length() of a text value stops at a NUL, and the name may sit after one.
        let cell = format!("lower(CAST({c} AS TEXT))");
        let sql = format!(
            "SELECT coalesce(sum(n), 0), coalesce(sum(n > 0), 0) FROM (\
             SELECT (length(CAST({cell} AS BLOB)) - length(CAST(replace({cell}, ?1, '') AS BLOB))) \
             / length(CAST(?1 AS BLOB)) AS n \
             FROM {t} WHERE typeof({c}) IN ('text', 'integer', 'real'))"
        );
        for v in needle.texts() {
            let (matches, values): (i64, i64) =
                conn.query_row(&sql, params![v], |r| Ok((r.get(0)?, r.get(1)?)))?;
            out.matches += matches.max(0) as u64;
            out.values += values.max(0) as u64;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uri_survives_awkward_paths() {
        let tmp = tempfile::Builder::new()
            .prefix("hq rights #%?é ")
            .tempdir()
            .unwrap();
        let file = tmp.path().join("a b.db");
        Connection::open(&file)
            .unwrap()
            .execute_batch("CREATE TABLE t(x);")
            .unwrap();
        let abs = std::fs::canonicalize(&file).unwrap();
        let conn = open_read_only(&abs, &Mode::Quiet).unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn a_journal_wins_over_every_other_side_file() {
        let sf = |wal, shm, journal| SideFiles {
            wal,
            wal_has_data: wal.is_some(),
            shm,
            journal,
        };
        assert!(matches!(
            sf(Some(1), Some(2), true).mode(),
            Mode::HotJournal
        ));
        assert!(matches!(sf(None, None, true).mode(), Mode::HotJournal));
        assert!(matches!(sf(Some(1), Some(2), false).mode(), Mode::Live));
        assert!(matches!(sf(Some(1), None, false).mode(), Mode::Unreplayed));
        assert!(matches!(sf(None, None, false).mode(), Mode::Quiet));
        assert!(!sf(None, None, false).same_as(&sf(Some(1), None, false)));
        assert!(sf(Some(1), Some(2), false).same_as(&sf(Some(1), Some(2), false)));
    }
}
