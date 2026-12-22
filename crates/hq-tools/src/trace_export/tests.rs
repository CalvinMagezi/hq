use super::*;
use chrono::Duration;
use rusqlite::params;

fn put(conn: &Connection, at: DateTime<Utc>, kind: &str, actor: &str) -> i64 {
    conn.execute(
        "INSERT INTO hq_ledger (at, kind, actor, trace_id, span_id) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            ledger::format_time(at),
            kind,
            actor,
            ledger::new_trace_id(),
            ledger::new_span_id()
        ],
    )
    .unwrap();
    conn.last_insert_rowid()
}

fn days_ago(n: i64) -> DateTime<Utc> {
    Utc::now() - Duration::days(n)
}

fn ids_in(path: &Path) -> Vec<i64> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["id"]
                .as_i64()
                .unwrap()
        })
        .collect()
}

fn count(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM hq_ledger", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_closed_month_is_copied_before_old_rows_are_dropped_and_a_second_run_adds_nothing() {
    let vault = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let old_read = put(c, days_ago(200), "open", "env:full");
        let old_write = put(c, days_ago(200), "write", "pr_codex");
        let new_write = put(c, Utc::now(), "write", "env:full");
        let report = run_monthly(vault.path(), c, Utc::now())?;
        assert_eq!(report.rows_written, 2);
        assert_eq!(report.rows_pruned, 1, "only the read is past its 90 days");
        let month = ledger::format_time(days_ago(200))[..7].to_string();
        let file = month_file(vault.path(), &month);
        assert_eq!(ids_in(&file), vec![old_read, old_write]);
        let left: Vec<i64> = c
            .prepare("SELECT id FROM hq_ledger ORDER BY id")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(left, vec![old_write, new_write]);

        let again = run_monthly(vault.path(), c, Utc::now())?;
        assert_eq!(again, Report::default());
        assert_eq!(ids_in(&file), vec![old_read, old_write]);
        Ok(())
    })
    .unwrap();
}

#[cfg(unix)]
#[test]
fn the_folder_and_files_are_for_the_owner_alone() {
    use std::os::unix::fs::PermissionsExt;
    let vault = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        put(c, days_ago(100), "open", "env:full");
        run_monthly(vault.path(), c, Utc::now())?;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&ledger_dir(vault.path())), 0o700);
        let month = ledger::format_time(days_ago(100))[..7].to_string();
        assert_eq!(mode(&month_file(vault.path(), &month)), 0o600);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_half_written_last_line_is_cut_off_and_rows_continue_after_the_last_whole_one() {
    let vault = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let a = put(c, days_ago(200), "write", "env:full");
        let b = put(c, days_ago(200), "write", "env:full");
        let month = ledger::format_time(days_ago(200))[..7].to_string();
        let file = month_file(vault.path(), &month);
        private_dir(&ledger_dir(vault.path()))?;
        let first = ledger_keep::month_rows_after(c, &month, 0, 1)?;
        fs::write(
            &file,
            format!("{}\n{{\"id\":{b},\"at\":\"20", line_of(&first[0])?),
        )?;
        run_monthly(vault.path(), c, Utc::now())?;
        assert_eq!(ids_in(&file), vec![a, b]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn nothing_is_pruned_when_the_file_cannot_be_written() {
    let vault = tempfile::tempdir().unwrap();
    // A file where the folder should be makes every write fail.
    fs::create_dir_all(vault.path().join("_data")).unwrap();
    fs::write(vault.path().join("_data").join("ledger"), "in the way").unwrap();
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        put(c, days_ago(200), "open", "env:full");
        assert!(run_monthly(vault.path(), c, Utc::now()).is_err());
        assert_eq!(count(c), 1);
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn trace_export_writes_the_filtered_rows_and_says_where() {
    let vault = tempfile::tempdir().unwrap();
    let db = Arc::new(Database::open_memory().unwrap());
    db.with_conn(|c| {
        put(c, Utc::now(), "write", "pr_codex");
        put(c, Utc::now(), "write", "env:full");
        put(c, Utc::now(), "open", "pr_codex");
        Ok(())
    })
    .unwrap();
    let tool = TraceExportTool::new(db, vault.path().to_path_buf());
    let out = tool
        .execute(json!({ "actor": "pr_codex", "since": "1h" }))
        .await
        .unwrap();
    assert_eq!(out["rows"], 2);
    assert_eq!(out["truncated"], false);
    let rel = out["path"].as_str().unwrap();
    assert!(rel.starts_with("_data/ledger/exports/trace-"));
    let body = fs::read_to_string(vault.path().join(rel)).unwrap();
    assert_eq!(body.lines().count(), 2);
    assert!(!body.contains("env:full"));

    let capped = tool
        .execute(json!({ "since": "1h", "limit": 1 }))
        .await
        .unwrap();
    assert_eq!(capped["rows"], 1);
    assert_eq!(capped["truncated"], true);
}
