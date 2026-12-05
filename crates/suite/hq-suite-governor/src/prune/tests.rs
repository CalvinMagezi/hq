use super::*;
use std::time::Duration;

const DAY: u64 = 24 * 60 * 60;

/// A fixed clock: the crate never reads the real one.
fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

fn vault() -> (tempfile::TempDir, SuitePaths) {
    let d = tempfile::tempdir().unwrap();
    let p = SuitePaths::new(d.path());
    (d, p)
}

fn put(d: &tempfile::TempDir, rel: &str, bytes: &[u8], age_days: u64) {
    let path = d.path().join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    let when = now() - Duration::from_secs(age_days * DAY);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(when)
        .unwrap();
}

fn settings(dashboards: &[&str]) -> PruneSettings {
    PruneSettings {
        dashboards: dashboards.iter().map(|s| s.to_string()).collect(),
        ..PruneSettings::default()
    }
}

fn removed(plan: &Plan) -> Vec<&str> {
    plan.candidates.iter().map(|c| c.rel.as_str()).collect()
}

struct Chat(&'static [&'static str]);

impl Mentions for Chat {
    fn mentions(&self, needle: &str) -> Option<bool> {
        Some(self.0.iter().any(|m| m.contains(needle)))
    }
}

struct Broken;

impl Mentions for Broken {
    fn mentions(&self, _: &str) -> Option<bool> {
        None
    }
}

#[test]
fn snapshot_names_parse_the_way_the_task_writes_them() {
    let p = |n| parse_snapshot(n).map(|(d, e, k)| (d, e, k.0, k.1, k.2));
    let want = |d: &str, e: &str, date: &str, time: &str, n| {
        Some((d.into(), e.into(), date.into(), time.into(), n))
    };
    assert_eq!(
        p("Sales-2026-11-20.pdf"),
        want("Sales", "pdf", "2026-11-20", "0000", 1)
    );
    assert_eq!(
        p("Sales-2026-11-20-2.png"),
        want("Sales", "png", "2026-11-20", "0000", 2)
    );
    assert_eq!(
        p("Sales-2026-11-20-1530.pdf"),
        want("Sales", "pdf", "2026-11-20", "1530", 1)
    );
    assert_eq!(
        p("Sales-2026-11-20-1530-3.pdf"),
        want("Sales", "pdf", "2026-11-20", "1530", 3)
    );
    assert_eq!(
        p("Q3 Sales-2026-11-20.pdf"),
        want("Q3 Sales", "pdf", "2026-11-20", "0000", 1)
    );
    assert_eq!(
        p("Sales-2026-11-20.xlsx"),
        want("Sales", "xlsx", "2026-11-20", "0000", 1)
    );
    for no in [
        "Sales.pdf",
        "Sales-2026-11.pdf",
        "2026-11-20.pdf",
        "Sales-2026-11-20.exe",
    ] {
        assert_eq!(p(no), None, "{no}");
    }
}

#[test]
fn only_the_newest_snapshots_of_a_listed_dashboard_are_removed() {
    let (d, paths) = vault();
    for day in 1..=10 {
        for ext in ["pdf", "png"] {
            put(
                &d,
                &format!("Exports/2026-10/Sales-2026-10-{day:02}.{ext}"),
                format!("{day}{ext}").as_bytes(),
                30,
            );
        }
    }
    // Not a listed dashboard, and a hand-made export that only looks like one.
    put(&d, "Exports/2026-10/Other-2026-10-01.pdf", b"o", 30);
    put(&d, "Exports/2026-10/Report.pdf", b"r", 30);
    let plan = plan(&paths, &settings(&["Sales"]), &NoChat, now());
    assert_eq!(plan.count(Kind::Snapshot), 6, "{:?}", removed(&plan));
    assert!(removed(&plan).contains(&"Exports/2026-10/Sales-2026-10-01.pdf"));
    assert!(removed(&plan).contains(&"Exports/2026-10/Sales-2026-10-03.png"));
    assert!(!removed(&plan).contains(&"Exports/2026-10/Sales-2026-10-04.pdf"));
    assert!(
        !removed(&plan)
            .iter()
            .any(|r| r.contains("Other") || r.contains("Report"))
    );
    assert_eq!(plan.bytes(), plan.bytes_of(Kind::Snapshot));
}

#[test]
fn nothing_is_removed_when_no_dashboard_is_listed() {
    let (d, paths) = vault();
    for day in 1..=10 {
        put(
            &d,
            &format!("Exports/2026-10/Sales-2026-10-{day:02}.pdf"),
            b"x",
            30,
        );
    }
    assert!(
        plan(&paths, &PruneSettings::default(), &NoChat, now())
            .candidates
            .is_empty()
    );
}

#[test]
fn a_young_snapshot_is_never_removed_even_beyond_the_count() {
    let (d, paths) = vault();
    for day in 1..=10u64 {
        // Day 10 is the newest and one day old; day 1 is ten days old.
        put(
            &d,
            &format!("Exports/2026-12/Sales-2026-12-{day:02}.pdf"),
            b"x",
            11 - day,
        );
    }
    let p = plan(&paths, &settings(&["Sales"]), &NoChat, now());
    // Ranks 8 to 10 from the top are days 3, 2, 1: ages 8, 9, 10 days, all past the 7-day floor.
    assert_eq!(p.count(Kind::Snapshot), 3, "{:?}", removed(&p));
    let mut s = settings(&["Sales"]);
    s.min_age_days = 10;
    let p = plan(&paths, &s, &NoChat, now());
    assert_eq!(removed(&p), vec!["Exports/2026-12/Sales-2026-12-01.pdf"]);
}

#[test]
fn snapshots_are_ordered_by_their_stamp_across_months_and_counters() {
    let (d, paths) = vault();
    put(&d, "Exports/2026-10/Sales-2026-10-31.pdf", b"a", 40);
    put(&d, "Exports/2026-11/Sales-2026-11-01.pdf", b"b", 39);
    put(&d, "Exports/2026-11/Sales-2026-11-01-2.pdf", b"c", 39);
    let mut s = settings(&["Sales"]);
    s.keep_snapshots = 2;
    let p = plan(&paths, &s, &NoChat, now());
    assert_eq!(removed(&p), vec!["Exports/2026-10/Sales-2026-10-31.pdf"]);
    assert!(p.candidates[0].because.contains("Sales-2026-11-01-2.pdf"));
}

#[test]
fn a_note_that_links_a_snapshot_keeps_it() {
    let (d, paths) = vault();
    for day in 1..=9 {
        put(
            &d,
            &format!("Exports/2026-10/Sales-2026-10-{day:02}.pdf"),
            b"x",
            30,
        );
    }
    put(
        &d,
        "Notebooks/Board.md",
        b"The figures are in [Sales](Exports/2026-10/Sales-2026-10-01.pdf).",
        1,
    );
    let p = plan(&paths, &settings(&["Sales"]), &NoChat, now());
    assert_eq!(removed(&p), vec!["Exports/2026-10/Sales-2026-10-02.pdf"]);
    assert_eq!(p.kept_referenced, 1);
}

#[test]
fn exact_duplicates_go_but_one_copy_stays() {
    let (d, paths) = vault();
    put(&d, "_media/2026-11-01/dc-1-a.pdf", b"same bytes", 30);
    put(&d, "_media/web/2026-11-05/1-0-a.pdf", b"same bytes", 28);
    put(&d, "_media/web/2026-11-06/2-0-a.pdf", b"same bytes", 27);
    // Same size, different bytes: not a duplicate.
    put(&d, "_media/web/2026-11-06/3-0-b.pdf", b"same bytez", 27);
    let p = plan(&paths, &settings(&[]), &NoChat, now());
    assert_eq!(
        removed(&p),
        vec![
            "_media/web/2026-11-05/1-0-a.pdf",
            "_media/web/2026-11-06/2-0-a.pdf"
        ]
    );
    assert!(
        p.candidates
            .iter()
            .all(|c| c.keeper.as_deref() == Some("_media/2026-11-01/dc-1-a.pdf"))
    );
}

#[test]
fn a_duplicate_a_chat_message_or_a_note_refers_to_stays() {
    let (d, paths) = vault();
    put(&d, "_media/web/2026-11-01/1-0-a.pdf", b"receipt", 30);
    put(&d, "_media/web/2026-11-02/2-0-a.pdf", b"receipt", 29);
    put(&d, "_media/web/2026-11-03/3-0-a.pdf", b"receipt", 28);
    put(&d, "_media/web/2026-11-04/4-0-a.pdf", b"receipt", 27);
    put(&d, "Notebooks/Rent.md", b"Paid, see 3-0-a.pdf", 1);
    let chat =
        Chat(&["my receipt <hq-attachments>[{\"path\":\"_media/web/2026-11-02/2-0-a.pdf\"}]"]);
    let p = plan(&paths, &settings(&[]), &chat, now());
    assert_eq!(removed(&p), vec!["_media/web/2026-11-04/4-0-a.pdf"]);
    assert_eq!(p.kept_referenced, 2);
    assert_eq!(p.kept_referenced_bytes, 14);
}

#[test]
fn a_chat_history_that_cannot_be_read_removes_nothing() {
    let (d, paths) = vault();
    put(&d, "_media/web/2026-11-01/1-0-a.pdf", b"x", 30);
    put(&d, "_media/web/2026-11-02/2-0-a.pdf", b"x", 30);
    let p = plan(&paths, &settings(&[]), &Broken, now());
    assert!(p.candidates.is_empty());
    assert_eq!(p.skipped.len(), 1, "{:?}", p.skipped);
}

#[cfg(unix)]
#[test]
fn a_link_among_the_notes_means_the_scan_is_incomplete_and_nothing_goes() {
    let (d, paths) = vault();
    put(&d, "_media/web/2026-11-01/1-0-a.pdf", b"x", 30);
    put(&d, "_media/web/2026-11-02/2-0-a.pdf", b"x", 30);
    std::os::unix::fs::symlink("/", d.path().join("Notebooks-link")).unwrap();
    let p = plan(&paths, &settings(&[]), &NoChat, now());
    assert!(p.candidates.is_empty());
    assert!(!p.skipped.is_empty());
}

#[test]
fn recent_uploads_and_empty_files_are_left_alone() {
    let (d, paths) = vault();
    put(&d, "_media/web/2026-12-01/1-0-a.pdf", b"x", 30);
    put(&d, "_media/web/2026-12-02/2-0-a.pdf", b"x", 2);
    put(&d, "_media/web/2026-12-02/e1", b"", 30);
    put(&d, "_media/web/2026-12-02/e2", b"", 30);
    put(&d, "_media/cas/ab/abc.png", b"x", 30);
    put(&d, "_media/cas/ab/abd.png", b"x", 30);
    let p = plan(&paths, &settings(&[]), &NoChat, now());
    assert!(p.candidates.is_empty(), "{:?}", removed(&p));
}

#[test]
fn applying_moves_to_the_trash_logs_every_move_and_a_second_pass_finds_nothing() {
    let (d, paths) = vault();
    put(&d, "_media/web/2026-11-01/1-0-a.pdf", b"same", 30);
    put(&d, "_media/web/2026-11-02/2-0-a.pdf", b"same", 29);
    for day in 1..=9 {
        put(
            &d,
            &format!("Exports/2026-10/Sales-2026-10-{day:02}.png"),
            b"s",
            30,
        );
    }
    let s = settings(&["Sales"]);
    let before = plan(&paths, &s, &NoChat, now());
    assert_eq!(before.candidates.len(), 3);
    // A dry run changes nothing.
    assert!(
        d.path()
            .join("Exports/2026-10/Sales-2026-10-01.png")
            .exists()
    );
    assert!(!d.path().join(LOG_REL).exists());

    let done = apply(&paths, &before, "2026-12-03", "2026-12-03T20:00:00").unwrap();
    assert_eq!(done.moved.len(), 3, "{:?}", done.failed);
    assert!(d.path().join("_media/web/2026-11-01/1-0-a.pdf").exists());
    assert!(!d.path().join("_media/web/2026-11-02/2-0-a.pdf").exists());
    assert_eq!(
        fs::read(
            d.path()
                .join("_trash/2026-12-03/_media/web/2026-11-02/2-0-a.pdf")
        )
        .unwrap(),
        b"same"
    );
    let log = fs::read_to_string(d.path().join(LOG_REL)).unwrap();
    let lines: Vec<serde_json::Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3);
    assert!(lines.iter().any(|l| l["kind"] == "duplicate"
        && l["kept"] == "_media/web/2026-11-01/1-0-a.pdf"
        && l["bytes"] == 4));
    assert!(plan(&paths, &s, &NoChat, now()).candidates.is_empty());
}

#[test]
fn a_file_that_changed_after_the_report_stays() {
    let (d, paths) = vault();
    put(&d, "_media/web/2026-11-01/1-0-a.pdf", b"same", 30);
    put(&d, "_media/web/2026-11-02/2-0-a.pdf", b"same", 29);
    let p = plan(&paths, &settings(&[]), &NoChat, now());
    assert_eq!(p.candidates.len(), 1);
    // Same length, different bytes: the size check passes, the byte comparison must not.
    fs::write(d.path().join("_media/web/2026-11-02/2-0-a.pdf"), b"diff").unwrap();
    let done = apply(&paths, &p, "2026-12-03", "t").unwrap();
    assert!(done.moved.is_empty());
    assert_eq!(done.failed.len(), 1);
    assert!(d.path().join("_media/web/2026-11-02/2-0-a.pdf").exists());
}

#[test]
fn a_log_that_cannot_be_written_means_nothing_moves() {
    let (d, paths) = vault();
    put(&d, "_media/web/2026-11-01/1-0-a.pdf", b"same", 30);
    put(&d, "_media/web/2026-11-02/2-0-a.pdf", b"same", 29);
    let p = plan(&paths, &settings(&[]), &NoChat, now());
    // A directory where the log file should be.
    fs::create_dir_all(d.path().join(LOG_REL)).unwrap();
    assert!(apply(&paths, &p, "2026-12-03", "t").is_err());
    assert!(d.path().join("_media/web/2026-11-02/2-0-a.pdf").exists());
}
