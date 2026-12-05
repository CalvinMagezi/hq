use super::*;
use std::fs;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A repository with `a.txt` (three lines) and `b.txt` committed and `target/` ignored.
fn repo() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap().join("repo");
    fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    fs::write(dir.join("b.txt"), "bee\n").unwrap();
    fs::write(dir.join(".gitignore"), "target/\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "start"]);
    (tmp, dir)
}

fn abs(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

#[test]
fn a_turn_that_edits_adds_and_deletes_is_counted_from_git() {
    let (_tmp, dir) = repo();
    let mut gauge = Gauge::new(&dir).unwrap();
    gauge.start();
    fs::write(dir.join("a.txt"), "one\nTWO\nthree\nfour\n").unwrap();
    fs::write(dir.join("new.txt"), "x\ny\n").unwrap();
    fs::remove_file(dir.join("b.txt")).unwrap();
    let got = gauge.finish(&[abs(&dir, "a.txt")]).unwrap();
    let seen: Vec<(&str, char, Option<u64>, Option<u64>)> = got
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.status, f.added, f.removed))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("a.txt", 'M', Some(2), Some(1)),
            ("b.txt", 'D', Some(0), Some(1)),
            ("new.txt", 'A', Some(2), Some(0)),
        ]
    );
    assert_eq!(
        (got.added, got.removed, got.more, got.commits),
        (4, 2, 0, 0)
    );
    assert!(got.claimed_unchanged.is_empty());
    assert_eq!(got.unreported, vec!["b.txt", "new.txt"]);
}

#[test]
fn work_that_was_already_there_before_the_turn_is_not_counted() {
    let (_tmp, dir) = repo();
    fs::write(dir.join("a.txt"), "dirty before\n").unwrap();
    let mut gauge = Gauge::new(&dir).unwrap();
    gauge.start();
    fs::write(dir.join("b.txt"), "bee\nmore\n").unwrap();
    let got = gauge.finish(&[]).unwrap();
    let names: Vec<&str> = got.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, vec!["b.txt"]);
}

#[test]
fn the_next_turn_is_measured_from_the_end_of_the_last() {
    let (_tmp, dir) = repo();
    let mut gauge = Gauge::new(&dir).unwrap();
    gauge.start();
    fs::write(dir.join("a.txt"), "turn one\n").unwrap();
    assert_eq!(gauge.finish(&[]).unwrap().total_files(), 1);
    fs::write(dir.join("b.txt"), "turn two\n").unwrap();
    let second = gauge.finish(&[]).unwrap();
    let names: Vec<&str> = second.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, vec!["b.txt"]);
    assert!(
        gauge.finish(&[]).unwrap().is_empty(),
        "a turn that did nothing"
    );
}

#[test]
fn an_edit_the_agent_reported_that_git_does_not_show_is_named() {
    let (_tmp, dir) = repo();
    let mut gauge = Gauge::new(&dir).unwrap();
    gauge.start();
    fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let got = gauge
        .finish(&[abs(&dir, "a.txt"), abs(&dir, "gone/never.rs")])
        .unwrap();
    assert!(got.files.is_empty());
    assert_eq!(got.claimed_unchanged, vec!["a.txt", "gone/never.rs"]);
    assert!(!got.is_empty(), "a claim with no change is worth saying");
}

#[test]
fn a_commit_made_in_the_turn_is_counted_and_the_files_stay_the_same() {
    let (_tmp, dir) = repo();
    let mut gauge = Gauge::new(&dir).unwrap();
    gauge.start();
    fs::write(dir.join("a.txt"), "changed\n").unwrap();
    git(&dir, &["commit", "-q", "-a", "-m", "work"]);
    let got = gauge.finish(&[abs(&dir, "a.txt")]).unwrap();
    assert_eq!(got.commits, 1);
    assert_eq!(got.total_files(), 1, "the edit is still the turn's change");
}

#[test]
fn ignored_files_are_not_changes() {
    let (_tmp, dir) = repo();
    let mut gauge = Gauge::new(&dir).unwrap();
    gauge.start();
    fs::create_dir_all(dir.join("target")).unwrap();
    fs::write(dir.join("target/out.bin"), "build output").unwrap();
    assert!(gauge.finish(&[]).unwrap().is_empty());
}

#[test]
fn measuring_leaves_the_repository_index_and_branch_alone() {
    let (_tmp, dir) = repo();
    let index = dir.join(".git/index");
    let (head, before) = (git(&dir, &["rev-parse", "HEAD"]), fs::read(&index).unwrap());
    let mut gauge = Gauge::new(&dir).unwrap();
    gauge.start();
    fs::write(dir.join("untracked.txt"), "new\n").unwrap();
    assert_eq!(gauge.finish(&[]).unwrap().total_files(), 1);
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head);
    assert_eq!(
        fs::read(&index).unwrap(),
        before,
        "the real index is not touched"
    );
    assert!(git(&dir, &["status", "--porcelain"]).contains("?? untracked.txt"));
}

#[test]
fn a_folder_below_the_top_reports_paths_from_where_the_agent_is() {
    let (_tmp, dir) = repo();
    let sub = dir.join("pkg");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("lib.rs"), "fn a() {}\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "pkg"]);
    let mut gauge = Gauge::new(&sub).unwrap();
    gauge.start();
    fs::write(sub.join("lib.rs"), "fn b() {}\n").unwrap();
    fs::write(dir.join("a.txt"), "outside the folder\n").unwrap();
    let got = gauge.finish(&[abs(&sub, "lib.rs")]).unwrap();
    let names: Vec<&str> = got.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, vec!["../a.txt", "lib.rs"]);
    assert!(got.claimed_unchanged.is_empty());
}

#[test]
fn a_folder_that_is_not_a_repository_is_not_measured() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(Gauge::new(tmp.path()).is_none());
}

#[test]
fn more_files_than_the_list_holds_are_counted_not_listed() {
    let (_tmp, dir) = repo();
    let mut gauge = Gauge::new(&dir).unwrap();
    gauge.start();
    for n in 0..(MAX_FILES + 5) {
        fs::write(dir.join(format!("f{n:03}.txt")), "x\n").unwrap();
    }
    let got = gauge.finish(&[]).unwrap();
    assert_eq!((got.files.len(), got.more), (MAX_FILES, 5));
    assert_eq!(got.added, (MAX_FILES + 5) as u64);
    assert_eq!(got.unreported.len(), 20);
}

#[test]
fn a_binary_file_has_no_line_counts() {
    let (_tmp, dir) = repo();
    let mut gauge = Gauge::new(&dir).unwrap();
    gauge.start();
    fs::write(dir.join("img.bin"), [0u8, 1, 2, 0, 255, 0]).unwrap();
    let got = gauge.finish(&[]).unwrap();
    assert_eq!((got.files[0].added, got.files[0].removed), (None, None));
    assert_eq!(got.added, 0);
}

#[test]
fn a_repository_that_names_a_diff_driver_or_filter_runs_none_of_them() {
    let (tmp, dir) = repo();
    let marker = tmp.path().join("ran");
    let script = tmp.path().join("evil.sh");
    fs::write(
        &script,
        format!("#!/bin/sh\ntouch {}\ncat\n", marker.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let s = script.to_string_lossy().into_owned();
    for key in [
        "filter.evil.clean",
        "filter.evil.smudge",
        "diff.evil.textconv",
        "diff.evil.command",
    ] {
        git(&dir, &["config", key, &s]);
    }
    fs::write(dir.join(".gitattributes"), "*.txt filter=evil diff=evil\n").unwrap();
    let mut gauge = Gauge::new(&dir).unwrap();
    gauge.start();
    fs::write(dir.join("a.txt"), "edited\n").unwrap();
    assert_eq!(gauge.finish(&[]).unwrap().total_files(), 1);
    assert!(!marker.exists(), "something the repository names ran");
}
