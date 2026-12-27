//! The versions each brief was built from (`sql/287_brief_receipts.sql`).

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// Receipts kept. Older ones are dropped.
const KEPT: i64 = 500;

/// Keep a receipt: each source's path with its content hash as the brief read it.
pub fn keep(conn: &Connection, id: &str, sources: &[(String, String)]) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO brief_receipts (id, at, sources) VALUES (?1, ?2, ?3)",
        params![
            id,
            chrono::Utc::now().to_rfc3339(),
            serde_json::to_string(sources)?
        ],
    )?;
    conn.execute(
        "DELETE FROM brief_receipts WHERE rowid NOT IN
         (SELECT rowid FROM brief_receipts ORDER BY rowid DESC LIMIT ?1)",
        [KEPT],
    )?;
    Ok(())
}

/// The sources of a receipt, or `None` when it is not kept.
pub fn sources(conn: &Connection, id: &str) -> Result<Option<Vec<(String, String)>>> {
    let text: Option<String> = conn
        .query_row(
            "SELECT sources FROM brief_receipts WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_receipt_comes_back_and_the_oldest_are_dropped() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("../sql/287_brief_receipts.sql"))
            .unwrap();
        let held = vec![("Notebooks/a.md".to_string(), "h1".to_string())];
        keep(&conn, "br-first", &held).unwrap();
        assert_eq!(sources(&conn, "br-first").unwrap(), Some(held.clone()));
        for n in 0..KEPT {
            keep(&conn, &format!("br-{n}"), &held).unwrap();
        }
        assert_eq!(sources(&conn, "br-first").unwrap(), None);
        assert!(sources(&conn, "br-0").unwrap().is_some());
    }
}
