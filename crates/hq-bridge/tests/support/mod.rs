//! Shared by the bridge's integration tests.

use hq_db::Database;

/// Runs a statement that a test uses to break or change a node's database, such as a `DROP`, a
/// `RENAME` or a `DELETE`. It waits for the bridge's own background reads and writes to finish.
pub fn damage(db: &Database, sql: &str, params: impl rusqlite::Params) {
    db.with_conn(|c| Ok(c.execute(sql, params)?))
        .unwrap_or_else(|e| panic!("could not run `{sql}`: {e:#}"));
}
