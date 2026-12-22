use super::*;
use crate::Database;

/// A row with a chosen time. `append` stamps "now", so the tests insert directly.
fn put(conn: &Connection, at: DateTime<Utc>, kind: &str) -> i64 {
    conn.execute(
        "INSERT INTO hq_ledger (at, kind, actor, trace_id, span_id) VALUES (?1, ?2, 'env:full', ?3, ?4)",
        params![
            ledger::format_time(at),
            kind,
            ledger::new_trace_id(),
            ledger::new_span_id()
        ],
    )
    .unwrap();
    conn.last_insert_rowid()
}

fn count(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM hq_ledger", [], |r| r.get(0))
        .unwrap()
}

fn days_ago(n: i64) -> DateTime<Utc> {
    Utc::now() - Duration::days(n)
}

#[test]
fn a_plain_delete_is_still_refused_and_so_is_an_update() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let id = put(c, days_ago(1000), "write");
        let del = c.execute("DELETE FROM hq_ledger WHERE id = ?1", params![id]);
        assert!(del.unwrap_err().to_string().contains("append-only"));
        let upd = c.execute(
            "UPDATE hq_ledger SET actor = 'x' WHERE id = ?1",
            params![id],
        );
        assert!(upd.unwrap_err().to_string().contains("append-only"));
        assert_eq!(count(c), 1);
        Ok(())
    })
    .unwrap();
}

#[test]
fn reads_go_after_ninety_days_and_writes_after_a_year() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let old_read = put(c, days_ago(120), "open");
        let old_search = put(c, days_ago(95), "search");
        let young_read = put(c, days_ago(40), "open");
        let write_120 = put(c, days_ago(120), "write");
        let field_400 = put(c, days_ago(400), "field_changed");
        let write_380 = put(c, days_ago(380), "write");
        let top = [
            old_read, old_search, young_read, write_120, field_400, write_380,
        ]
        .into_iter()
        .max()
        .unwrap();
        let mut gone = 0;
        for m in closed_months(c, Utc::now())? {
            gone += prune_exported(c, &m, top, Utc::now())?;
        }
        assert_eq!(gone, 4, "two old reads, and the two writes past a year");
        let left: Vec<i64> = c
            .prepare("SELECT id FROM hq_ledger ORDER BY id")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(left, vec![young_read, write_120]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn only_rows_up_to_the_exported_id_are_pruned() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let first = put(c, days_ago(200), "open");
        let second = put(c, days_ago(200), "open");
        let month = ledger::format_time(days_ago(200))[..7].to_string();
        assert_eq!(prune_exported(c, &month, first, Utc::now())?, 1);
        assert_eq!(count(c), 1);
        let left: i64 = c.query_row("SELECT id FROM hq_ledger", [], |r| r.get(0))?;
        assert_eq!(left, second);
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_trigger_holds_the_floors_even_when_the_code_asks_for_more() {
    // Asking prune for a "now" a year ahead moves its cut-offs forward; the trigger judges by the
    // database clock and still refuses a row that is not old enough.
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let recent_read = put(c, days_ago(30), "open");
        let recent_write = put(c, days_ago(200), "write");
        let top = recent_read.max(recent_write);
        let later = Utc::now() + Duration::days(400);
        let mut failed = false;
        for m in closed_months(c, later)? {
            if prune_exported(c, &m, top, later).is_err() {
                failed = true;
            }
        }
        assert!(failed, "the trigger refuses a row inside its retention");
        assert_eq!(count(c), 2);
        // A refused prune rolled back, so the gate is shut again.
        let open: i64 = c.query_row("SELECT open FROM hq_ledger_prune_gate", [], |r| r.get(0))?;
        assert_eq!(open, 0);
        let del = c.execute("DELETE FROM hq_ledger", []);
        assert!(del.is_err());
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_month_in_progress_is_not_closed_and_rows_page_by_id() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        put(c, Utc::now(), "write");
        let a = put(c, days_ago(70), "open");
        let b = put(c, days_ago(70), "write");
        let months = closed_months(c, Utc::now())?;
        let current = ledger::format_time(Utc::now())[..7].to_string();
        assert!(!months.contains(&current));
        let month = ledger::format_time(days_ago(70))[..7].to_string();
        if month != current {
            assert!(months.contains(&month));
            let page = month_rows_after(c, &month, 0, 1)?;
            assert_eq!(page.len(), 1);
            assert_eq!(page[0].id, a);
            let rest = month_rows_after(c, &month, a, 10)?;
            assert_eq!(rest.iter().map(|r| r.id).collect::<Vec<_>>(), vec![b]);
        }
        Ok(())
    })
    .unwrap();
}
