//! The "Storage" section of `hq doctor`: the disk the vault lives on, the database's size, and
//! the tables that hold most of it. Read-only. It sizes the work before anything is pruned:
//! tables that only grow are cheap to ignore until someone can see which ones are big.

use hq_core::config::HqConfig;
use hq_core::disk::DiskSpace;
use hq_db::storage_report::TableSize;

/// Free space below which the disk is called tight whatever percent it shows.
const TIGHT_FREE_BYTES: u64 = 1024 * 1024 * 1024;
/// Tables named in the report.
const TABLES_SHOWN: usize = 6;

pub fn doctor(config: &HqConfig) {
    println!("\nStorage");
    let db_path = config.db_path();
    let disk = hq_core::disk::disk_space(&config.vault_path);
    let db_bytes = std::fs::metadata(&db_path).ok().map(|m| m.len());
    let wal_bytes = std::fs::metadata(db_path.with_extension("db-wal"))
        .map(|m| m.len())
        .unwrap_or(0);
    let tables = hq_db::Database::open_existing(&db_path)
        .ok()
        .and_then(|db| {
            db.with_conn(|c| hq_db::storage_report::largest_tables(c, TABLES_SHOWN))
                .ok()
        })
        .unwrap_or_default();
    for (label, text) in storage_lines(
        disk,
        config.disk_watchdog.disk_pct_threshold,
        db_bytes,
        wal_bytes,
        &tables,
    ) {
        println!("  {label}  {text}");
    }
    let (label, text) = reserve_line(
        config.disk_reserve.enabled,
        super::start::daemon::tasks_periodic::disk_reserve::held_bytes(config),
    );
    println!("  {label}  {text}");
}

/// One line on the safety reserve beside the database. Pure, so the wording is tested.
pub fn reserve_line(enabled: bool, held_bytes: u64) -> (&'static str, String) {
    if held_bytes > 0 {
        return (
            "ok",
            format!(
                "safety reserve {} held beside the database (HQ frees it if storage runs out)",
                human(held_bytes)
            ),
        );
    }
    if !enabled {
        return (
            "--",
            "safety reserve is switched off (disk_reserve.enabled)".into(),
        );
    }
    (
        "--",
        "no safety reserve held: storage is low or under 2 GB in all (HQ makes it by itself once there is room)"
            .into(),
    )
}

/// The section's lines. Pure over its inputs so the wording is tested without a disk.
pub fn storage_lines(
    disk: Option<DiskSpace>,
    threshold_pct: u8,
    db_bytes: Option<u64>,
    wal_bytes: u64,
    tables: &[TableSize],
) -> Vec<(&'static str, String)> {
    let mut lines = Vec::new();
    match disk {
        Some(d) => {
            let tight = d.used_pct >= threshold_pct || d.free_bytes < TIGHT_FREE_BYTES;
            lines.push((
                if tight { "warn" } else { "ok" },
                format!(
                    "the disk holding the vault is {}% used, {} free",
                    d.used_pct,
                    human(d.free_bytes)
                ),
            ));
        }
        None => lines.push((
            "--",
            "free space on the vault's disk could not be read".into(),
        )),
    }
    match db_bytes {
        Some(bytes) => lines.push((
            "ok",
            format!(
                "database {}{}",
                human(bytes),
                if wal_bytes > 0 {
                    format!(" (plus {} not yet merged)", human(wal_bytes))
                } else {
                    String::new()
                }
            ),
        )),
        None => {
            lines.push(("--", "no database yet".into()));
            return lines;
        }
    }
    if tables.is_empty() {
        lines.push((
            "--",
            "table sizes are not available in this build of SQLite".into(),
        ));
    } else {
        let shown: Vec<String> = tables
            .iter()
            .map(|t| match t.rows {
                Some(rows) => format!("{} {} ({} rows)", t.name, human(t.bytes), rows),
                None => format!("{} {}", t.name, human(t.bytes)),
            })
            .collect();
        lines.push(("ok", format!("largest tables: {}", shown.join(", "))));
    }
    lines
}

fn human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= KB * KB * KB {
        format!("{:.1} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.0} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(used_pct: u8, free_gib: u64) -> DiskSpace {
        DiskSpace {
            total_bytes: 100 * 1024 * 1024 * 1024,
            free_bytes: free_gib * 1024 * 1024 * 1024,
            used_pct,
        }
    }

    #[test]
    fn the_reserve_line_says_held_off_or_waiting() {
        assert_eq!(reserve_line(true, 32 << 20).0, "ok");
        assert!(reserve_line(true, 32 << 20).1.contains("32 MB"));
        assert!(reserve_line(false, 0).1.contains("switched off"));
        assert!(reserve_line(true, 0).1.contains("storage is low"));
    }

    #[test]
    fn a_roomy_disk_is_ok_and_names_what_is_free() {
        let lines = storage_lines(Some(disk(40, 60)), 90, Some(5 << 20), 0, &[]);
        assert_eq!(lines[0].0, "ok");
        assert!(lines[0].1.contains("40% used"), "{:?}", lines[0]);
        assert!(lines[0].1.contains("60.0 GB free"), "{:?}", lines[0]);
    }

    #[test]
    fn a_disk_past_the_threshold_or_nearly_out_of_room_is_a_warning() {
        assert_eq!(
            storage_lines(Some(disk(97, 16)), 90, Some(1), 0, &[])[0].0,
            "warn"
        );
        // Not full by percent, but under a gigabyte: a phone with a small data partition.
        let tiny = DiskSpace {
            total_bytes: 2 << 30,
            free_bytes: 300 << 20,
            used_pct: 85,
        };
        assert_eq!(storage_lines(Some(tiny), 90, Some(1), 0, &[])[0].0, "warn");
    }

    #[test]
    fn tables_are_listed_biggest_first_with_row_counts() {
        let tables = vec![
            TableSize {
                name: "tool_usage".into(),
                bytes: 12 << 20,
                rows: Some(90_000),
            },
            TableSize {
                name: "notes_fts".into(),
                bytes: 4 << 20,
                rows: None,
            },
        ];
        let lines = storage_lines(Some(disk(10, 50)), 90, Some(40 << 20), 2 << 20, &tables);
        assert!(lines[1].1.contains("40 MB"), "{:?}", lines[1]);
        assert!(lines[1].1.contains("2 MB not yet merged"), "{:?}", lines[1]);
        let last = &lines[2].1;
        assert!(
            last.starts_with("largest tables: tool_usage 12 MB (90000 rows), notes_fts 4 MB"),
            "{last}"
        );
    }

    #[test]
    fn without_a_database_it_says_so_and_stops() {
        let lines = storage_lines(Some(disk(10, 50)), 90, None, 0, &[]);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].1, "no database yet");
    }
}
