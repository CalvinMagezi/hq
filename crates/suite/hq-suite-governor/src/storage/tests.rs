use std::fs;

use hq_suite_store::Cas;

use super::*;

fn put(vault: &Path, rel: &str, bytes: &[u8]) {
    let path = vault.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn snapshot_names(note: &str, days: std::ops::RangeInclusive<u32>) -> Vec<String> {
    days.map(|d| format!("{note}-2026-11-{d:02}")).collect()
}

#[test]
fn an_empty_vault_reports_nothing_and_says_so() {
    let d = tempfile::tempdir().unwrap();
    let r = storage_report(&SuitePaths::new(d.path()));
    assert_eq!(r.unmanaged_bytes(), 0);
    assert!(r.folders.is_empty() && r.duplicates.is_empty() && r.snapshots.is_empty());
    assert!(r.complete);
    let text = describe_storage(&r);
    assert!(text.contains("Exports: 0 files"));
    assert!(text.contains("Exact duplicates: none found."));
    assert!(text.contains("Nothing was removed."));
}

#[test]
fn exports_and_both_upload_folders_are_counted_by_folder_and_the_picture_store_is_not() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "Exports/2026-11/a.xlsx", &[1; 100]);
    put(d.path(), "Exports/2026-11/b.pdf", &[2; 50]);
    put(d.path(), "Exports/2026-12/c.pdf", &[3; 10]);
    put(d.path(), "_media/2026-11-20/dc-1-photo.jpg", &[4; 200]);
    put(d.path(), "_media/web/2026-11-21/upload.png", &[5; 300]);
    put(d.path(), "_media/web/loose.png", &[6; 7]);
    put(d.path(), "_media/cas/ab/abcdef.webp", &[7; 5000]);
    put(d.path(), "Notebooks/note.md", b"not counted");
    let r = storage_report(&SuitePaths::new(d.path()));
    assert_eq!(r.exports_bytes, 160);
    assert_eq!(r.chat_upload_bytes, 200);
    assert_eq!(r.web_upload_bytes, 307);
    assert_eq!(r.unmanaged_bytes(), 667);
    // The picture store is the governor's own and is already in `managed`.
    assert_eq!(
        r.managed.media_bytes,
        Cas::new(SuitePaths::new(d.path())).total_bytes()
    );
    let by: Vec<(&str, u64, u64)> = r
        .folders
        .iter()
        .map(|f| (f.folder.as_str(), f.files, f.bytes))
        .collect();
    assert_eq!(
        by,
        vec![
            ("_media/web/2026-11-21", 1, 300),
            ("_media/2026-11-20", 1, 200),
            ("Exports/2026-11", 2, 150),
            ("Exports/2026-12", 1, 10),
            ("_media/web", 1, 7),
        ]
    );
    assert_eq!(r.folders[0].area, Area::WebUploads);
    assert_eq!(r.folders[1].area, Area::ChatUploads);
    assert_eq!(r.folders[2].area, Area::Exports);
    assert!(r.complete);
}

#[test]
fn exact_duplicates_are_grouped_by_content_not_by_size_or_name() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "_media/2026-11-01/a.png", &[9; 400]);
    put(d.path(), "_media/web/2026-11-02/copy.png", &[9; 400]);
    put(d.path(), "Exports/2026-11/third.png", &[9; 400]);
    // Same size, different bytes: not a duplicate.
    put(d.path(), "_media/2026-11-01/other.png", &[8; 400]);
    // Same bytes twice, and empty files never count.
    put(d.path(), "_media/web/x.pdf", &[1; 30]);
    put(d.path(), "_media/web/y.pdf", &[1; 30]);
    put(d.path(), "_media/web/e1", b"");
    put(d.path(), "_media/web/e2", b"");
    let r = storage_report(&SuitePaths::new(d.path()));
    assert_eq!(r.duplicates.len(), 2);
    let big = &r.duplicates[0];
    assert_eq!(big.bytes_each, 400);
    assert_eq!(
        big.files,
        vec![
            "Exports/2026-11/third.png",
            "_media/2026-11-01/a.png",
            "_media/web/2026-11-02/copy.png",
        ]
    );
    assert_eq!(
        r.duplicates[1].files,
        vec!["_media/web/x.pdf", "_media/web/y.pdf"]
    );
    assert_eq!(r.duplicate_bytes, 800 + 30);
    let text = describe_storage(&r);
    assert!(text.contains("2 set(s) with 3 extra copies"), "{text}");
}

#[test]
fn snapshots_beyond_the_newest_seven_per_note_and_format_are_counted() {
    let d = tempfile::tempdir().unwrap();
    // Ten days of one note, in two months, both formats; the surplus is the three oldest of each.
    for stem in snapshot_names("Sales", 20..=30) {
        put(d.path(), &format!("Exports/2026-11/{stem}.pdf"), &[1; 100]);
    }
    for stem in snapshot_names("Sales", 24..=30) {
        put(d.path(), &format!("Exports/2026-11/{stem}.png"), &[2; 40]);
    }
    // Another note with a time stamp and a repeat: only seven, so nothing is surplus.
    for h in 10..=15 {
        put(
            d.path(),
            &format!("Exports/2026-12/Stock-2026-12-01-{h}00.pdf"),
            &[3; 9],
        );
    }
    put(
        d.path(),
        "Exports/2026-12/Stock-2026-12-01-1500-2.pdf",
        &[3; 9],
    );
    // A delivered file that is not a snapshot, however many there are.
    for n in 0..9 {
        put(
            d.path(),
            &format!("Exports/2026-12/report {n}.pdf"),
            &[4; 5],
        );
    }
    let r = storage_report(&SuitePaths::new(d.path()));
    assert_eq!(r.snapshots.len(), 1, "{:?}", r.snapshots);
    let g = &r.snapshots[0];
    assert_eq!(
        (g.note.as_str(), g.format.as_str(), g.total),
        ("Sales", "pdf", 11)
    );
    assert_eq!(
        g.surplus,
        vec![
            "Exports/2026-11/Sales-2026-11-20.pdf",
            "Exports/2026-11/Sales-2026-11-21.pdf",
            "Exports/2026-11/Sales-2026-11-22.pdf",
            "Exports/2026-11/Sales-2026-11-23.pdf",
        ]
    );
    assert_eq!(r.snapshot_bytes, 400);
    let text = describe_storage(&r);
    assert!(
        text.contains("beyond the newest 7 per note: 4 file(s)"),
        "{text}"
    );
}

#[test]
fn a_snapshot_name_is_taken_apart_the_way_it_is_written() {
    let key = |s: &str| parse_snapshot_stem(s);
    assert_eq!(
        key("Sales-2026-11-20"),
        Some(("Sales".into(), ("2026-11-20".into(), 0, 1)))
    );
    assert_eq!(
        key("Sales-2026-11-20-1430"),
        Some(("Sales".into(), ("2026-11-20".into(), 1430, 1)))
    );
    assert_eq!(
        key("Sales-2026-11-20-3"),
        Some(("Sales".into(), ("2026-11-20".into(), 0, 3)))
    );
    assert_eq!(
        key("My-Sales-Board-2026-11-20-1430-2"),
        Some(("My-Sales-Board".into(), ("2026-11-20".into(), 1430, 2)))
    );
    assert_eq!(key("Sales"), None);
    assert_eq!(key("2026-11-20"), None);
    assert_eq!(key("Sales-2026-11"), None);
}

#[test]
fn a_report_changes_nothing() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "_media/web/a.png", &[1; 20]);
    put(d.path(), "_media/web/b.png", &[1; 20]);
    for stem in snapshot_names("Sales", 1..=12) {
        put(d.path(), &format!("Exports/2026-11/{stem}.pdf"), &[2; 5]);
    }
    let before = walk(d.path()).0.len();
    let r = storage_report(&SuitePaths::new(d.path()));
    assert!(r.duplicate_bytes > 0 && r.snapshot_bytes > 0);
    assert_eq!(walk(d.path()).0.len(), before);
    assert!(d.path().join("_media/web/b.png").exists());
}

#[cfg(unix)]
#[test]
fn a_link_is_not_followed_and_an_unreadable_folder_is_said_out_loud() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    put(outside.path(), "secret.bin", &[1; 1000]);
    std::os::unix::fs::symlink(outside.path(), d.path().join("Exports")).unwrap();
    let r = storage_report(&SuitePaths::new(d.path()));
    assert_eq!(r.exports_bytes, 0);

    let d = tempfile::tempdir().unwrap();
    put(d.path(), "_media/2026-11-01/a.png", &[1; 10]);
    let dir = d.path().join("_media/2026-11-01");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
    let r = storage_report(&SuitePaths::new(d.path()));
    let readable = fs::read_dir(&dir).is_ok();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    if readable {
        // Running as a user that ignores file modes (root): the failure cannot be provoked here.
        return;
    }
    assert!(!r.complete);
    assert!(describe_storage(&r).contains("could not be read"));
}
