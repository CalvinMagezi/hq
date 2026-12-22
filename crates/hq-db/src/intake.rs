//! Work intake rows (`sql/251_intake.sql`): what each source handed over and where it landed, and
//! the place each source was last read up to. The rules are in `hq_core::intake`; landing is
//! `hq_tools::intake`.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};

/// What one source handed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntakeItem {
    pub source: String,
    pub account: String,
    pub external_id: String,
    pub fingerprint: Option<String>,
    /// A note path, `task:<id>`, or `skipped:<reason>`.
    pub landed_as: String,
    pub privacy: String,
}

const COLS: &str = "source, account, external_id, fingerprint, landed_as, privacy";

fn row(r: &Row) -> rusqlite::Result<IntakeItem> {
    Ok(IntakeItem {
        source: r.get(0)?,
        account: r.get(1)?,
        external_id: r.get(2)?,
        fingerprint: r.get(3)?,
        landed_as: r.get(4)?,
        privacy: r.get(5)?,
    })
}

/// The item this source and account already handed over under `external_id`.
pub fn get(
    conn: &Connection,
    source: &str,
    account: &str,
    external_id: &str,
) -> Result<Option<IntakeItem>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {COLS} FROM intake_items \
                 WHERE source = ?1 AND account = ?2 AND external_id = ?3"
            ),
            params![source, account, external_id],
            row,
        )
        .optional()?)
}

/// The first item with this fingerprint that landed somewhere (not one that was skipped).
pub fn landed_by_fingerprint(conn: &Connection, fingerprint: &str) -> Result<Option<IntakeItem>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {COLS} FROM intake_items \
                 WHERE fingerprint = ?1 AND landed_as NOT LIKE 'skipped:%' \
                 ORDER BY first_seen, rowid LIMIT 1"
            ),
            params![fingerprint],
            row,
        )
        .optional()?)
}

/// Records an item. One already recorded keeps where it landed; only its last sighting moves.
pub fn record(conn: &Connection, item: &IntakeItem, at: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO intake_items \
           (source, account, external_id, fingerprint, first_seen, last_seen, landed_as, privacy) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7) \
         ON CONFLICT (source, account, external_id) DO UPDATE SET last_seen = excluded.last_seen",
        params![
            item.source,
            item.account,
            item.external_id,
            item.fingerprint,
            at,
            item.landed_as,
            item.privacy
        ],
    )?;
    Ok(())
}

/// Where `source` was last read up to for `account`.
pub fn cursor(conn: &Connection, source: &str, account: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT cursor FROM intake_cursors WHERE source = ?1 AND account = ?2",
            params![source, account],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn set_cursor(
    conn: &Connection,
    source: &str,
    account: &str,
    cursor: &str,
    at: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO intake_cursors (source, account, cursor, updated_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (source, account) DO UPDATE SET cursor = excluded.cursor, \
         updated_at = excluded.updated_at",
        params![source, account, cursor, at],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        conn
    }

    fn item(source: &str, id: &str, landed: &str) -> IntakeItem {
        IntakeItem {
            source: source.into(),
            account: "work".into(),
            external_id: id.into(),
            fingerprint: Some("f1".into()),
            landed_as: landed.into(),
            privacy: "open".into(),
        }
    }

    #[test]
    fn an_item_is_recorded_once_and_keeps_where_it_landed() {
        let c = db();
        record(&c, &item("gemini_notes", "d1", "a.md"), "t1").unwrap();
        record(&c, &item("gemini_notes", "d1", "b.md"), "t2").unwrap();
        let got = get(&c, "gemini_notes", "work", "d1").unwrap().unwrap();
        assert_eq!(got.landed_as, "a.md");
        assert!(get(&c, "gmail", "work", "d1").unwrap().is_none());
    }

    #[test]
    fn a_fingerprint_finds_the_first_item_that_landed() {
        let c = db();
        record(&c, &item("gmail", "m0", "skipped:no-notes"), "t0").unwrap();
        assert!(landed_by_fingerprint(&c, "f1").unwrap().is_none());
        record(&c, &item("gemini_notes", "d1", "a.md"), "t1").unwrap();
        assert_eq!(
            landed_by_fingerprint(&c, "f1")
                .unwrap()
                .unwrap()
                .external_id,
            "d1"
        );
    }

    #[test]
    fn a_cursor_moves_in_place() {
        let c = db();
        assert!(cursor(&c, "drive", "work").unwrap().is_none());
        set_cursor(&c, "drive", "work", "a", "t1").unwrap();
        set_cursor(&c, "drive", "work", "b", "t2").unwrap();
        assert_eq!(cursor(&c, "drive", "work").unwrap().as_deref(), Some("b"));
    }
}
