//! The removal of finished sessions' checkouts.

use super::cache::prune_finished_workdirs;

#[test]
fn finished_and_unclaimed_workdirs_go_but_a_working_session_keeps_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let db = hq_db::Database::open_memory().unwrap();
    db.with_conn(|c| {
        hq_db::edge_sessions::insert(c, "hs-live", "o/r", "hq/a", None, "editing", 3)?;
        hq_db::edge_sessions::insert(c, "hs-done", "o/r", "hq/b", None, "ready_for_review", 3)?;
        hq_db::edge_sessions::insert(c, "hs-stuck", "o/r", "hq/c", None, "blocked", 3)?;
        Ok(())
    })
    .unwrap();
    let root = tmp.path().join("edge-work");
    for id in ["hs-live", "hs-done", "hs-stuck", "hs-orphan", "hs-kept"] {
        std::fs::create_dir_all(root.join(id).join("o/r")).unwrap();
        std::fs::write(root.join(id).join("o/r/f.txt"), "x").unwrap();
    }
    let removed = prune_finished_workdirs(&db, &root, &["hs-kept"]).unwrap();
    assert_eq!(removed, 3);
    assert!(root.join("hs-live").exists());
    assert!(root.join("hs-kept").exists());
    assert!(!root.join("hs-done").exists());
    assert!(!root.join("hs-stuck").exists());
    assert!(!root.join("hs-orphan").exists());
    assert_eq!(
        prune_finished_workdirs(&db, &tmp.path().join("none"), &[]).unwrap(),
        0
    );
}
