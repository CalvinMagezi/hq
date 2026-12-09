//! Write transactions that wait their turn instead of failing.
//!
//! In WAL mode a transaction that starts with a read and then writes (`BEGIN`, `SELECT`, `UPDATE`,
//! which is what a plain `BEGIN` or `SAVEPOINT` gives) holds a snapshot from its first read. If
//! another connection commits before the upgrade to a write, SQLite refuses it at once with
//! `database is locked` (`SQLITE_BUSY_SNAPSHOT`), and `busy_timeout` does not apply, because
//! waiting could never help: the snapshot is already stale. The daemon and the web server write
//! all the time (watchers, counters, last-seen marks), so a handler that reads first and writes
//! second fails now and then with a 500, and a test of one fails once in a few hundred runs.
//!
//! `BEGIN IMMEDIATE` takes the write lock first, before anything is read, and that wait does
//! honour `busy_timeout`. Use [`immediate`] or [`atomically`] for any transaction that reads and
//! then writes. One that starts with a write is already safe.

use rusqlite::{Connection, Transaction, TransactionBehavior};

/// Starts a transaction that holds the write lock from its first statement. Commit it with
/// `tx.commit()`; dropping it rolls back.
pub fn immediate(conn: &Connection) -> rusqlite::Result<Transaction<'_>> {
    Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
}

/// Runs `f` as one unit: all its writes land or none do. Outside a transaction this is
/// `BEGIN IMMEDIATE ... COMMIT`; inside one it is a savepoint named `name` (a plain identifier),
/// so a caller already in a transaction keeps its own lock and an error here rolls back only this
/// part.
pub fn atomically<T, E: From<rusqlite::Error>>(
    conn: &Connection,
    name: &str,
    f: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    debug_assert!(name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    if conn.is_autocommit() {
        conn.execute_batch("BEGIN IMMEDIATE")?;
        match f() {
            Ok(v) => match conn.execute_batch("COMMIT") {
                Ok(()) => Ok(v),
                Err(e) => {
                    let _ = conn.execute_batch("ROLLBACK");
                    Err(e.into())
                }
            },
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    } else {
        conn.execute_batch(&format!("SAVEPOINT {name}"))?;
        match f() {
            Ok(v) => {
                conn.execute_batch(&format!("RELEASE {name}"))?;
                Ok(v)
            }
            Err(e) => {
                let _ = conn.execute_batch(&format!("ROLLBACK TO {name}; RELEASE {name}"));
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use std::sync::{Arc, Barrier};

    fn counter_db() -> (tempfile::TempDir, Database) {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("_data").join("vault.db")).unwrap();
        db.with_conn(|c| {
            c.execute_batch(
                "CREATE TABLE IF NOT EXISTS wt_counter (id INTEGER PRIMARY KEY, n INTEGER NOT NULL);
                 INSERT OR REPLACE INTO wt_counter (id, n) VALUES (1, 0);",
            )?;
            Ok(())
        })
        .unwrap();
        (dir, db)
    }

    /// Reads the counter, then writes it back plus one: the shape that fails with a stale
    /// snapshot when the transaction starts deferred.
    fn bump(conn: &Connection) -> anyhow::Result<()> {
        atomically(conn, "wt_bump", || {
            let n: i64 =
                conn.query_row("SELECT n FROM wt_counter WHERE id = 1", [], |r| r.get(0))?;
            conn.execute("UPDATE wt_counter SET n = ?1 WHERE id = 1", [n + 1])?;
            Ok(())
        })
    }

    fn hammer(threads: usize, each: usize) -> (usize, i64) {
        let (_dir, db) = counter_db();
        let gate = Arc::new(Barrier::new(threads));
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let db = db.clone();
                let gate = gate.clone();
                std::thread::spawn(move || {
                    gate.wait();
                    let mut failed = 0;
                    for _ in 0..each {
                        if db.with_conn(bump).is_err() {
                            failed += 1;
                        }
                    }
                    failed
                })
            })
            .collect();
        let failed = handles.into_iter().map(|h| h.join().unwrap()).sum();
        let n = db
            .with_conn(|c| Ok(c.query_row("SELECT n FROM wt_counter", [], |r| r.get(0))?))
            .unwrap();
        (failed, n)
    }

    /// The failure this module exists for, with no timing in it: a deferred transaction reads, a
    /// second connection commits, and the first one's write is refused at once (not after the
    /// 30 s busy wait). If this ever stops failing, SQLite changed and the module can go.
    #[test]
    fn a_deferred_read_then_write_is_refused_when_another_writer_commits() {
        let (_dir, db) = counter_db();
        let first = db.with_conn(|c| {
            c.execute_batch("BEGIN")?;
            c.query_row("SELECT n FROM wt_counter WHERE id = 1", [], |r| {
                r.get::<_, i64>(0)
            })?;
            // Another connection commits while this one holds its read snapshot.
            db.with_conn(|other| {
                other.execute("UPDATE wt_counter SET n = n + 1 WHERE id = 1", [])?;
                Ok(())
            })?;
            let started = std::time::Instant::now();
            let r = c.execute("UPDATE wt_counter SET n = 7 WHERE id = 1", []);
            let _ = c.execute_batch("ROLLBACK");
            Ok((r, started.elapsed()))
        });
        let (r, took) = first.unwrap();
        let err = r.expect_err("a stale snapshot cannot upgrade to a write");
        assert!(err.to_string().contains("locked"), "{err}");
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }

    #[test]
    fn immediate_read_then_write_never_fails_and_loses_no_update() {
        let (failed, n) = hammer(6, 150);
        assert_eq!(failed, 0);
        assert_eq!(n, 6 * 150);
    }

    #[test]
    fn an_error_rolls_back_and_a_savepoint_inside_a_transaction_keeps_the_outer_one() {
        let (_dir, db) = counter_db();
        db.with_conn(|c| {
            let r: Result<(), anyhow::Error> = atomically(c, "wt_fail", || {
                c.execute("UPDATE wt_counter SET n = 99 WHERE id = 1", [])?;
                anyhow::bail!("nope")
            });
            assert!(r.is_err());
            assert!(c.is_autocommit());
            let n: i64 = c.query_row("SELECT n FROM wt_counter", [], |r| r.get(0))?;
            assert_eq!(n, 0);

            let tx = immediate(c)?;
            let inner: Result<(), anyhow::Error> = atomically(&tx, "wt_inner", || {
                tx.execute("UPDATE wt_counter SET n = 5 WHERE id = 1", [])?;
                anyhow::bail!("inner fails")
            });
            assert!(inner.is_err());
            tx.execute("UPDATE wt_counter SET n = n + 1 WHERE id = 1", [])?;
            tx.commit()?;
            let n: i64 = c.query_row("SELECT n FROM wt_counter", [], |r| r.get(0))?;
            assert_eq!(n, 1);
            Ok(())
        })
        .unwrap();
    }
}
