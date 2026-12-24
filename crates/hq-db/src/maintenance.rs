//! Giving the disk back the space that deleted rows leave in the database file.

use anyhow::Result;
use rusqlite::Connection;

/// Pages freed in one go. Each go is its own short write, so a chat reply that wants the database
/// waits for one of them at most.
const BATCH_PAGES: i64 = 500;

/// Hands up to `max_pages` unused pages back to the disk and returns how many went. The caller's
/// connection must not be inside a transaction.
///
/// `PRAGMA incremental_vacuum` frees one page each time the statement is stepped, so it has to be
/// run to its end. `execute_batch` steps once: the weekly clean-up freed one 4 KB page a week.
pub fn reclaim_space(conn: &Connection, max_pages: i64) -> Result<i64> {
    let before = unused_pages(conn)?;
    let mut left = max_pages.min(before);
    while left > 0 {
        let batch = left.min(BATCH_PAGES);
        conn.pragma(None, "incremental_vacuum", batch, |_| Ok(()))?;
        left -= batch;
    }
    Ok(before - unused_pages(conn)?)
}

/// Pages in the file that hold nothing.
pub fn unused_pages(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_rows_give_their_space_back_up_to_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.db");
        let db = crate::Database::open(&path).unwrap();
        db.with_conn(|c| {
            c.execute_batch(
                "CREATE TABLE t (v BLOB);
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000)
                 INSERT INTO t SELECT randomblob(3500) FROM n;
                 DELETE FROM t;",
            )?;
            let unused = unused_pages(c)?;
            assert!(unused > 2500, "{unused}");
            assert_eq!(reclaim_space(c, 1200)?, 1200);
            assert_eq!(reclaim_space(c, i64::MAX)?, unused - 1200);
            assert_eq!(reclaim_space(c, 1000)?, 0);
            c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
            Ok(())
        })
        .unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        let pages = unused_after_open(&path);
        assert_eq!(pages, 0);
        assert!(
            size < 5 * 1024 * 1024,
            "the file itself got smaller: {size}"
        );
    }

    fn unused_after_open(path: &std::path::Path) -> i64 {
        unused_pages(&Connection::open(path).unwrap()).unwrap()
    }
}
