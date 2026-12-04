//! Shared by the bridge's integration tests.

use hq_db::Database;
use std::time::{Duration, Instant};

/// How long [`damage`] keeps trying before it gives up.
const GIVE_UP: Duration = Duration::from_secs(10);

/// Runs a statement that a test uses to break or change a node's database, such as a `DROP`, a
/// `RENAME` or a `DELETE`, until the database lets it in.
///
/// An in-memory database is shared-cache, and there SQLite does not wait for a lock (the busy
/// timeout does not apply): a write or schema change fails at once with "database table is
/// locked" while the bridge's own background tasks hold a read on the table. That is the bridge
/// going about its business, not a failure of the test, so the statement is tried again. Any other
/// error, or a lock that never lets go, still fails the test.
pub fn damage(db: &Database, sql: &str, params: impl rusqlite::Params + Copy) {
    let end = Instant::now() + GIVE_UP;
    loop {
        match db.with_conn(|c| Ok(c.execute(sql, params))).unwrap() {
            Ok(_) => return,
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::DatabaseLocked && Instant::now() < end =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("could not run `{sql}`: {e}"),
        }
    }
}
