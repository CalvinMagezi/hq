//! The repository cache against real (local) git remotes: reuse fetches only a delta, and the
//! least recently used mirror goes first once the cap is passed.

use super::cache::{RepoCache, dir_size, prune_finished_workdirs};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `len` bytes that do not compress, so pack sizes are predictable.
fn noise(seed: &str, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 32);
    let mut block = Sha256::digest(seed.as_bytes()).to_vec();
    while out.len() < len {
        out.extend_from_slice(&block);
        block = Sha256::digest(&block).to_vec();
    }
    out.truncate(len);
    out
}

/// A repository on disk with one commit of about `kb` kilobytes; returns its path.
fn remote(parent: &Path, name: &str, kb: usize) -> PathBuf {
    let dir = parent.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("big.bin"), noise(name, kb * 1024)).unwrap();
    std::fs::write(dir.join("README.md"), format!("# {name}\n")).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    dir
}

fn url(dir: &Path) -> String {
    format!("file://{}", dir.display())
}

#[test]
fn a_repeat_run_fetches_only_the_delta() {
    let tmp = tempfile::tempdir().unwrap();
    let src = remote(tmp.path(), "app", 200);
    let cache = RepoCache::new(tmp.path().join("cache"), 100 * 1024 * 1024);

    let first = cache.ensure("example/app", &url(&src)).unwrap();
    assert!(!first.reused);
    assert!(
        first.bytes_transferred > 150 * 1024,
        "the first run takes the whole snapshot, got {}",
        first.bytes_transferred
    );

    // Nothing changed upstream: nothing but bookkeeping moves.
    let same = cache.ensure("example/app", &url(&src)).unwrap();
    assert!(same.reused);
    assert!(
        same.bytes_transferred < 8 * 1024,
        "{}",
        same.bytes_transferred
    );

    // One small file changes: the 200 KB blob is not fetched again.
    std::fs::write(src.join("README.md"), "# app\nchanged\n").unwrap();
    git(&src, &["commit", "-q", "-am", "second"]);
    let delta = cache.ensure("example/app", &url(&src)).unwrap();
    assert!(delta.reused);
    assert!(
        delta.bytes_transferred < first.bytes_transferred / 4,
        "delta {} vs first {}",
        delta.bytes_transferred,
        first.bytes_transferred
    );
    assert_eq!(cache.entries(), vec!["example__app.git".to_string()]);
}

#[test]
fn the_least_recently_used_mirror_is_evicted_at_the_cap() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b, c) = (
        remote(tmp.path(), "a", 100),
        remote(tmp.path(), "b", 100),
        remote(tmp.path(), "c", 100),
    );
    let root = tmp.path().join("cache");
    let roomy = RepoCache::new(&root, u64::MAX);
    roomy.ensure("example/a", &url(&a)).unwrap();
    roomy.ensure("example/b", &url(&b)).unwrap();
    // Using `a` again makes `b` the oldest.
    roomy.ensure("example/a", &url(&a)).unwrap();
    let two = roomy.total_bytes();
    assert_eq!(roomy.entries(), vec!["example__b.git", "example__a.git"]);

    // Room for two mirrors and a little: adding a third pushes the oldest out.
    let capped = RepoCache::new(&root, two + 20 * 1024);
    let got = capped.ensure("example/c", &url(&c)).unwrap();
    assert_eq!(got.evicted, vec!["example__b.git".to_string()]);
    assert_eq!(capped.entries(), vec!["example__a.git", "example__c.git"]);
    assert!(capped.total_bytes() <= capped.max_bytes());
    assert!(!root.join("example__b.git").exists());

    // The mirror in use is never the one evicted, even when it alone passes the cap.
    let tiny = RepoCache::new(&root, 1);
    let got = tiny.ensure("example/a", &url(&a)).unwrap();
    assert_eq!(got.evicted, vec!["example__c.git".to_string()]);
    assert_eq!(tiny.entries(), vec!["example__a.git"]);
}

#[test]
fn a_mirror_materializes_into_a_checkout_and_names_are_checked() {
    let tmp = tempfile::tempdir().unwrap();
    let src = remote(tmp.path(), "app", 10);
    let cache = RepoCache::new(tmp.path().join("cache"), 100 * 1024 * 1024);
    assert!(
        cache
            .materialize("example/app", &tmp.path().join("w"))
            .is_err()
    );
    cache.ensure("example/app", &url(&src)).unwrap();
    let work = tmp.path().join("work");
    cache.materialize("example/app", &work).unwrap();
    assert_eq!(
        std::fs::read_to_string(work.join("README.md")).unwrap(),
        "# app\n"
    );
    for bad in ["", "app", "a/b/c", "../x/y", "o/.hidden", "o/na me"] {
        assert!(cache.ensure(bad, "file:///nowhere").is_err(), "{bad}");
    }
    assert!(dir_size(&work) > 0);
}

#[test]
fn a_failed_clone_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = RepoCache::new(tmp.path().join("cache"), 100 * 1024 * 1024);
    assert!(
        cache
            .ensure("example/gone", &url(&tmp.path().join("no-such-repo")))
            .is_err()
    );
    assert!(cache.entries().is_empty());
    assert!(!cache.root().join("example__gone.git").exists());
}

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
