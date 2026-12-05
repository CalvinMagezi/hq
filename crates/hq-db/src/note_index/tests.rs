use super::*;
use crate::search::{content_hash, reconcile_path, sync_index};
use std::fs;
use std::path::Path;

const B: Buckets = Buckets {
    review_statuses: &["review", "blocked", "decision_needed"],
    work_types: &["task", "decision"],
    done_statuses: &["done", "complete", "completed", "archived", "cancelled"],
};

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    crate::migrations::run(&conn).unwrap();
    conn
}

fn put(conn: &Connection, rel: &str, raw: &str, mtime: i64) {
    upsert(conn, rel, raw, mtime, &content_hash(raw)).unwrap();
}

fn paths(v: &[Value]) -> Vec<&str> {
    v.iter().map(|n| n["path"].as_str().unwrap()).collect()
}

fn write(root: &Path, rel: &str, body: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

#[test]
fn recent_is_newest_first_and_skips_unlisted_folders() {
    let conn = db();
    put(&conn, "Notebooks/a.md", "# A", 100);
    put(&conn, "Notebooks/b.md", "# B", 300);
    put(&conn, "Notebooks/_archive/old.md", "# Old", 900);
    put(&conn, "Notebooks/Proj/c.md", "# C", 200);
    let got = recent(&conn, 10).unwrap();
    assert_eq!(
        paths(&got),
        ["Notebooks/b.md", "Notebooks/Proj/c.md", "Notebooks/a.md"]
    );
    assert_eq!(recent(&conn, 2).unwrap().len(), 2);
    assert_eq!(got[0]["mtime"], "1970-01-01T00:05:00+00:00");
}

#[test]
fn a_note_reads_the_same_as_the_walk_describes_it() {
    let conn = db();
    let raw = "---\ntitle: Plan\ntags: [x, y]\ntype: task\nstatus: Review\npinned: true\n---\n# Heading\nSee [[Other]] now.\n";
    put(&conn, "Notebooks/Plan.md", raw, 50);
    let got = &recent(&conn, 1).unwrap()[0];
    let fields = meta::fields_from_text("Notebooks/Plan.md", raw);
    let at = DateTime::from_timestamp(50, 0).unwrap();
    assert_eq!(*got, fields.value_at(at));
    assert_eq!(got["title"], "Plan");
    assert_eq!(got["status"], "review");
    assert_eq!(got["pinned"], true);
    assert_eq!(got["preview"], "See  now.");
    assert_eq!(got["tags"], serde_json::json!(["x", "y"]));
}

#[test]
fn work_and_review_follow_the_same_rules_as_the_lists() {
    let conn = db();
    let note = |t: &str, extra: &str| format!("---\ntype: {t}\n{extra}---\n# n\n");
    put(
        &conn,
        "Notebooks/open.md",
        &note("task", "status: open\n"),
        10,
    );
    put(&conn, "Notebooks/nostatus.md", &note("decision", ""), 11);
    put(
        &conn,
        "Notebooks/done.md",
        &note("task", "status: done\n"),
        12,
    );
    put(
        &conn,
        "Notebooks/inrev.md",
        &note("task", "status: review\n"),
        13,
    );
    put(
        &conn,
        "Notebooks/ask.md",
        &note("task", "decision_needed: true\n"),
        14,
    );
    put(&conn, "Notebooks/rev.md", &note("review", ""), 15);
    put(
        &conn,
        "Notebooks/act.md",
        &note("task", "status: review\nvisibility: activity\n"),
        16,
    );
    put(
        &conn,
        "Notebooks/idea.md",
        &note("idea", "status: open\n"),
        17,
    );
    let work = work(&conn, &B, 50).unwrap();
    assert_eq!(paths(&work), ["Notebooks/nostatus.md", "Notebooks/open.md"]);
    let review = review(&conn, &B, 50).unwrap();
    assert_eq!(
        paths(&review),
        ["Notebooks/rev.md", "Notebooks/ask.md", "Notebooks/inrev.md"]
    );
}

#[test]
fn pinned_lists_pins_newest_first() {
    let conn = db();
    put(&conn, "Notebooks/a.md", "---\npinned: true\n---\n# A", 1);
    put(
        &conn,
        "Notebooks/b.md",
        "---\npinned: \"true\"\n---\n# B",
        2,
    );
    put(&conn, "Notebooks/c.md", "# not pinned", 3);
    assert_eq!(
        paths(&pinned(&conn, 10).unwrap()),
        ["Notebooks/b.md", "Notebooks/a.md"]
    );
    assert_eq!(pinned(&conn, 1).unwrap().len(), 1);
}

#[test]
fn ensure_only_writes_when_the_note_or_its_time_changed() {
    let conn = db();
    let raw = "# One";
    let hash = content_hash(raw);
    ensure(&conn, "Notebooks/n.md", raw, 5, &hash).unwrap();
    conn.execute("UPDATE note_index SET title = 'marker'", [])
        .unwrap();
    ensure(&conn, "Notebooks/n.md", raw, 5, &hash).unwrap();
    let title: String = conn
        .query_row("SELECT title FROM note_index", [], |r| r.get(0))
        .unwrap();
    assert_eq!(title, "marker", "same text and time: row untouched");
    ensure(&conn, "Notebooks/n.md", raw, 6, &hash).unwrap();
    let title: String = conn
        .query_row("SELECT title FROM note_index", [], |r| r.get(0))
        .unwrap();
    assert_eq!(title, "n", "a new file time rewrites the row");
}

#[test]
fn counts_cover_a_folder_and_what_is_below_it() {
    let conn = db();
    put(&conn, "Notebooks/Projects/a.md", "# a", 1);
    put(&conn, "Notebooks/Projects/Deep/b.md", "# b", 2);
    put(&conn, "Notebooks/Projects2/c.md", "# c", 3);
    put(&conn, "Notebooks/_archive/d.md", "# d", 4);
    assert_eq!(count(&conn).unwrap(), 3);
    assert_eq!(count_under(&conn, "Notebooks/Projects").unwrap(), 2);
    assert_eq!(count_under(&conn, "Notebooks/Projects/").unwrap(), 2);
    assert_eq!(count_under(&conn, "Notebooks/Projects/Deep").unwrap(), 1);
    assert_eq!(count_under(&conn, "Notebooks").unwrap(), 3);
}

#[test]
fn a_full_scan_fills_the_index_and_says_so_then_follows_edits_and_deletes() {
    let conn = db();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "Notebooks/a.md", "# A");
    write(root, "Notebooks/Proj/b.md", "---\npinned: true\n---\n# B");
    assert!(!is_complete(&conn));
    sync_index(&conn, &root.join("Notebooks")).unwrap();
    assert!(is_complete(&conn));
    assert_eq!(count(&conn).unwrap(), 2);
    assert_eq!(paths(&pinned(&conn, 5).unwrap()), ["Notebooks/Proj/b.md"]);

    // An edit through the event path (one file) is seen at once.
    write(root, "Notebooks/Proj/b.md", "---\npinned: false\n---\n# B2");
    reconcile_path(&conn, root, "Notebooks/Proj/b.md").unwrap();
    assert!(pinned(&conn, 5).unwrap().is_empty());

    // A delete clears the row.
    fs::remove_file(root.join("Notebooks/a.md")).unwrap();
    reconcile_path(&conn, root, "Notebooks/a.md").unwrap();
    assert_eq!(count(&conn).unwrap(), 1);
}

#[test]
fn a_scan_fills_in_notes_whose_search_rows_were_already_current() {
    // The table did not exist when these notes were indexed: the hash matches, the row is absent.
    let conn = db();
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "Notebooks/a.md", "# A");
    sync_index(&conn, &dir.path().join("Notebooks")).unwrap();
    conn.execute("DELETE FROM note_index", []).unwrap();
    conn.execute("DELETE FROM note_index_state", []).unwrap();
    assert!(!is_complete(&conn));
    sync_index(&conn, &dir.path().join("Notebooks")).unwrap();
    assert_eq!(count(&conn).unwrap(), 1);
    assert!(is_complete(&conn));
}

#[test]
fn a_row_with_no_file_behind_it_is_swept() {
    let conn = db();
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "Notebooks/a.md", "# A");
    put(&conn, "Notebooks/ghost.md", "# Ghost", 1);
    sync_index(&conn, &dir.path().join("Notebooks")).unwrap();
    assert_eq!(paths(&recent(&conn, 10).unwrap()), ["Notebooks/a.md"]);
}

#[test]
fn a_pass_that_could_not_list_a_folder_does_not_claim_completeness() {
    use std::os::unix::fs::PermissionsExt;
    let conn = db();
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "Notebooks/a.md", "# A");
    write(dir.path(), "Notebooks/Locked/b.md", "# B");
    let locked = dir.path().join("Notebooks/Locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    // A superuser can still list it; then there is nothing to prove.
    let listable = fs::read_dir(&locked).is_ok();
    sync_index(&conn, &dir.path().join("Notebooks")).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    if !listable {
        assert!(!is_complete(&conn));
    }
}

#[test]
fn listing_stays_right_past_two_thousand_five_hundred_notes() {
    let conn = db();
    conn.execute_batch("BEGIN").unwrap();
    for i in 0..3000 {
        // The oldest note is the only open task; the newest are plain.
        let raw = if i == 0 {
            "---\ntype: task\nstatus: open\n---\n# oldest".to_string()
        } else {
            format!("# note {i}")
        };
        put(
            &conn,
            &format!("Notebooks/F{}/n{i}.md", i % 7),
            &raw,
            1_000 + i,
        );
    }
    conn.execute_batch("COMMIT").unwrap();
    assert_eq!(count(&conn).unwrap(), 3000);
    let newest = recent(&conn, 3).unwrap();
    assert_eq!(
        paths(&newest),
        [
            "Notebooks/F3/n2999.md",
            "Notebooks/F2/n2998.md",
            "Notebooks/F1/n2997.md"
        ]
    );
    assert_eq!(paths(&work(&conn, &B, 20).unwrap()), ["Notebooks/F0/n0.md"]);
}
