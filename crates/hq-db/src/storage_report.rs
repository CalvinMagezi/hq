//! How big the database is and which tables hold the space, for `hq doctor`. Read-only.

use anyhow::Result;
use rusqlite::Connection;

/// One table, with the space its indexes take counted in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSize {
    pub name: String,
    pub bytes: u64,
    /// Rows, counted for the tables listed only. `None` for a virtual table, which cannot be
    /// counted cheaply, or one the count failed on.
    pub rows: Option<u64>,
}

/// The `limit` biggest tables by the space they and their indexes occupy, biggest first. Reads
/// the `dbstat` table, which a SQLite built without it lacks: that returns an empty list, not an
/// error, so the doctor can say the sizes are not available instead of failing.
pub fn largest_tables(conn: &Connection, limit: usize) -> Result<Vec<TableSize>> {
    let mut stmt = match conn.prepare(
        "SELECT m.tbl_name, SUM(d.pgsize)
           FROM dbstat d JOIN sqlite_master m ON m.name = d.name
          GROUP BY m.tbl_name
          ORDER BY SUM(d.pgsize) DESC
          LIMIT ?1",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return Ok(Vec::new()),
    };
    let sizes: Vec<(String, i64)> = stmt
        .query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(sizes
        .into_iter()
        .map(|(name, bytes)| {
            let rows = count_rows(conn, &name);
            TableSize {
                name,
                bytes: bytes.max(0) as u64,
                rows,
            }
        })
        .collect())
}

/// Rows in a table, or `None` when it cannot be counted (a virtual table whose module is not
/// loaded). The name comes from `sqlite_master`, and is quoted all the same.
fn count_rows(conn: &Connection, table: &str) -> Option<u64> {
    let quoted = table.replace('"', "\"\"");
    conn.query_row(&format!("SELECT COUNT(*) FROM \"{quoted}\""), [], |r| {
        r.get::<_, i64>(0)
    })
    .ok()
    .map(|n| n.max(0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_biggest_table_first_with_its_rows() -> Result<()> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE small (id INTEGER PRIMARY KEY, v TEXT);
             CREATE TABLE big (id INTEGER PRIMARY KEY, v TEXT);
             CREATE INDEX big_v ON big(v);",
        )?;
        for i in 0..2000 {
            conn.execute(
                "INSERT INTO big (v) VALUES (?1)",
                [format!("row number {i} with some padding to take room")],
            )?;
        }
        conn.execute("INSERT INTO small (v) VALUES ('x')", [])?;

        let tables = largest_tables(&conn, 5)?;

        assert_eq!(tables[0].name, "big");
        assert_eq!(tables[0].rows, Some(2000));
        assert!(tables[0].bytes > tables[1].bytes);
        assert_eq!(tables[1].name, "small");
        Ok(())
    }

    #[test]
    fn a_limit_keeps_only_the_biggest() -> Result<()> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE a (v TEXT); CREATE TABLE b (v TEXT); CREATE TABLE c (v TEXT);",
        )?;
        for t in ["a", "b", "c"] {
            conn.execute(&format!("INSERT INTO {t} VALUES ('x')"), [])?;
        }
        assert_eq!(largest_tables(&conn, 2)?.len(), 2);
        Ok(())
    }
}
