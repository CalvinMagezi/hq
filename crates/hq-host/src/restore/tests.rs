use super::*;
use std::fs;
use std::path::{Path, PathBuf};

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
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository with `a.txt`, `b.txt` and a `src/` folder committed, `target/` ignored.
fn repo() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap().join("repo");
    fs::create_dir_all(dir.join("src")).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    fs::write(dir.join("b.txt"), "bee\n").unwrap();
    fs::write(dir.join("src/lib.rs"), "fn main() {}\n").unwrap();
    fs::write(dir.join(".gitignore"), "target/\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "start"]);
    (tmp, dir)
}

fn cwd(dir: &Path) -> &str {
    dir.to_str().unwrap()
}

fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|s| s.to_string()).collect()
}

/// Opens a point, runs `act`, closes the point.
fn run(dir: &Path, paths: &[&str], act: impl FnOnce()) -> Sealed {
    let b = begin(cwd(dir), &words(paths)).unwrap();
    act();
    seal(cwd(dir), &b.id, "test").unwrap()
}

#[test]
fn undo_puts_back_a_deleted_file_and_a_deleted_folder() {
    let (_t, dir) = repo();
    let s = run(&dir, &["a.txt", "src"], || {
        fs::remove_file(dir.join("a.txt")).unwrap();
        fs::remove_dir_all(dir.join("src")).unwrap();
    });
    assert_eq!(s.changed, 2);
    assert!(s.kept);
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert_eq!((u.restored, u.removed), (2, 0));
    assert!(u.complete());
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one\ntwo\n");
    assert_eq!(
        fs::read_to_string(dir.join("src/lib.rs")).unwrap(),
        "fn main() {}\n"
    );
}

#[test]
fn undo_of_a_move_puts_the_file_back_and_removes_the_new_name() {
    let (_t, dir) = repo();
    let s = run(&dir, &["b.txt", "c.txt"], || {
        fs::rename(dir.join("b.txt"), dir.join("c.txt")).unwrap();
    });
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert_eq!((u.restored, u.removed), (1, 1));
    assert!(dir.join("b.txt").exists() && !dir.join("c.txt").exists());
}

#[test]
fn undo_of_a_copy_removes_the_copy_and_the_folder_it_made() {
    let (_t, dir) = repo();
    let s = run(&dir, &["new"], || {
        fs::create_dir_all(dir.join("new/deep")).unwrap();
        fs::write(dir.join("new/deep/x.txt"), "x").unwrap();
    });
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert_eq!(u.removed, 1);
    assert!(!dir.join("new").exists());
}

#[test]
fn undo_brings_back_a_new_untracked_file_and_uncommitted_edits_a_reset_threw_away() {
    let (_t, dir) = repo();
    fs::write(dir.join("a.txt"), "edited\n").unwrap();
    fs::write(dir.join("notes.md"), "mine\n").unwrap();
    let s = run(&dir, &[], || {
        git(&dir, &["reset", "--hard", "-q"]);
        fs::remove_file(dir.join("notes.md")).unwrap();
    });
    assert_eq!(s.changed, 2);
    assert!(!s.head_moved);
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert!(u.complete(), "{u:?}");
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "edited\n");
    assert_eq!(fs::read_to_string(dir.join("notes.md")).unwrap(), "mine\n");
}

#[test]
fn a_file_changed_after_the_command_is_left_and_named_and_the_rest_comes_back() {
    let (_t, dir) = repo();
    let s = run(&dir, &["a.txt", "b.txt"], || {
        fs::remove_file(dir.join("a.txt")).unwrap();
        fs::remove_file(dir.join("b.txt")).unwrap();
    });
    // Someone makes a new a.txt after the command.
    fs::write(dir.join("a.txt"), "newer work\n").unwrap();
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert_eq!(u.restored, 1);
    assert_eq!(u.left.len(), 1);
    assert_eq!(u.left[0].path, "a.txt");
    assert_eq!(
        fs::read_to_string(dir.join("a.txt")).unwrap(),
        "newer work\n"
    );
    assert_eq!(fs::read_to_string(dir.join("b.txt")).unwrap(), "bee\n");
    assert!(!u.complete());
}

#[test]
fn a_second_undo_says_it_was_used() {
    let (_t, dir) = repo();
    let s = run(&dir, &["a.txt"], || {
        fs::remove_file(dir.join("a.txt")).unwrap()
    });
    undo::undo(cwd(&dir), &s.id).unwrap();
    let again = undo::undo(cwd(&dir), &s.id).unwrap_err();
    assert_eq!(again.code, "already_undone");
}

#[test]
fn a_command_that_changed_nothing_keeps_no_point() {
    let (_t, dir) = repo();
    let s = run(&dir, &[], || {});
    assert!(!s.kept);
    assert_eq!(s.changed, 0);
    assert!(list(cwd(&dir)).unwrap().is_empty());
    assert_eq!(
        git(&dir, &["for-each-ref", "refs/hq/"]),
        "",
        "no ref is left behind"
    );
}

#[test]
fn an_amend_moves_the_branch_and_undo_moves_it_back() {
    let (_t, dir) = repo();
    let before = git(&dir, &["rev-parse", "HEAD"]);
    let s = run(&dir, &[], || {
        fs::write(dir.join("a.txt"), "amended\n").unwrap();
        git(&dir, &["commit", "-q", "-a", "--amend", "-m", "other"]);
    });
    assert!(s.head_moved);
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert!(u.head_restored, "{u:?}");
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), before);
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one\ntwo\n");
}

#[test]
fn a_branch_that_moved_on_since_is_left_where_it_is() {
    let (_t, dir) = repo();
    let s = run(&dir, &[], || {
        fs::write(dir.join("a.txt"), "x\n").unwrap();
        git(&dir, &["commit", "-q", "-a", "-m", "second"]);
    });
    fs::write(dir.join("c.txt"), "c\n").unwrap();
    git(&dir, &["add", "c.txt"]);
    git(&dir, &["commit", "-q", "-m", "third"]);
    let tip = git(&dir, &["rev-parse", "HEAD"]);
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert!(!u.head_restored);
    assert!(u.head_note.is_some());
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), tip);
}

#[test]
fn ignored_files_a_nested_repository_and_the_repository_itself_get_no_point() {
    let (_t, dir) = repo();
    fs::create_dir_all(dir.join("target/debug")).unwrap();
    fs::write(dir.join("target/debug/app"), "bin").unwrap();
    fs::create_dir_all(dir.join("vendor/inner")).unwrap();
    git(&dir.join("vendor/inner"), &["init", "-q"]);
    fs::write(dir.join("vendor/inner/f"), "f").unwrap();
    for paths in [
        vec!["target"],
        vec!["target/debug/app"],
        vec!["vendor"],
        vec!["."],
        vec![".git"],
        vec![".git/refs"],
        vec!["../elsewhere"],
        vec!["/etc"],
    ] {
        let err = begin(cwd(&dir), &words(&paths)).unwrap_err();
        assert_eq!(err.code, "restore_refused", "{paths:?}: {}", err.message);
    }
    // And none left an open point behind.
    assert_eq!(git(&dir, &["for-each-ref", "refs/hq/"]), "");
}

#[test]
fn a_subfolder_of_the_repository_may_not_be_deleted_from_above_it() {
    let (_t, dir) = repo();
    let err = begin(cwd(&dir.join("src")), &words(&[".."])).unwrap_err();
    assert_eq!(err.code, "restore_refused");
    let ok = begin(cwd(&dir.join("src")), &words(&["lib.rs"]));
    assert!(ok.is_ok());
}

#[test]
fn a_folder_outside_any_repository_gets_no_point() {
    let tmp = tempfile::tempdir().unwrap();
    let err = begin(cwd(&fs::canonicalize(tmp.path()).unwrap()), &[]).unwrap_err();
    assert_eq!(err.code, "restore_refused");
    assert!(err.message.contains("not in a git repository"));
}

#[test]
fn too_many_or_too_big_new_files_get_no_point() {
    let (_t, dir) = repo();
    let big = fs::File::create(dir.join("big.bin")).unwrap();
    big.set_len(hq_core::restore_point::MAX_FILE_BYTES + 1)
        .unwrap();
    let err = begin(cwd(&dir), &[]).unwrap_err();
    assert_eq!(err.code, "restore_refused");
    assert!(err.message.contains("big.bin"));
}

#[test]
fn a_folder_the_command_swapped_for_a_link_is_put_back_as_a_folder() {
    let (_t, dir) = repo();
    let outside = tempfile::tempdir().unwrap();
    let s = run(&dir, &["src"], || {
        fs::remove_dir_all(dir.join("src")).unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.join("src")).unwrap();
    });
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert!(u.complete(), "{u:?}");
    assert!(fs::symlink_metadata(dir.join("src")).unwrap().is_dir());
    assert!(dir.join("src/lib.rs").exists());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn nothing_is_written_through_a_link_made_after_the_command() {
    let (_t, dir) = repo();
    let outside = tempfile::tempdir().unwrap();
    let s = run(&dir, &["src"], || {
        fs::remove_dir_all(dir.join("src")).unwrap()
    });
    std::os::unix::fs::symlink(outside.path(), dir.join("src")).unwrap();
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert_eq!(u.left.len(), 1, "{u:?}");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn a_point_that_was_never_closed_cannot_be_undone() {
    let (_t, dir) = repo();
    let b = begin(cwd(&dir), &[]).unwrap();
    fs::remove_file(dir.join("a.txt")).unwrap();
    let err = undo::undo(cwd(&dir), &b.id).unwrap_err();
    assert_eq!(err.code, "restore_refused");
    assert!(dir.join("b.txt").exists());
}

#[test]
fn an_id_is_never_a_ref_name_a_caller_can_shape() {
    let (_t, dir) = repo();
    for id in ["../main", "heads/main", "R1", "", "a b"] {
        assert!(undo::undo(cwd(&dir), id).is_err(), "{id}");
        assert!(seal(cwd(&dir), id, "x").is_err(), "{id}");
    }
}

#[test]
fn the_list_names_sealed_points_newest_first() {
    let (_t, dir) = repo();
    run(&dir, &["a.txt"], || {
        fs::remove_file(dir.join("a.txt")).unwrap()
    });
    let two = run(&dir, &["b.txt"], || {
        fs::remove_file(dir.join("b.txt")).unwrap()
    });
    let points = list(cwd(&dir)).unwrap();
    assert_eq!(points.len(), 2);
    assert_eq!(points[0].id, two.id);
    assert_eq!(points[0].command, "test");
    assert_eq!(points[0].changed, 1);
}

#[test]
fn the_repository_s_own_index_and_branch_are_untouched_by_taking_a_point() {
    let (_t, dir) = repo();
    fs::write(dir.join("a.txt"), "dirty\n").unwrap();
    fs::write(dir.join("fresh.txt"), "new\n").unwrap();
    let status = git(&dir, &["status", "--porcelain"]);
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let b = begin(cwd(&dir), &[]).unwrap();
    seal(cwd(&dir), &b.id, "x").unwrap();
    assert_eq!(git(&dir, &["status", "--porcelain"]), status);
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head);
}

/// How people keep a local version of a shared file. Git shows no change in it, and a picture
/// must.
#[test]
fn undo_brings_back_a_file_git_was_told_to_overlook() {
    let (_t, dir) = repo();
    fs::write(dir.join("c.txt"), "shared\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "more"]);
    git(&dir, &["update-index", "--skip-worktree", "a.txt"]);
    git(
        &dir,
        &["update-index", "--assume-unchanged", "b.txt", "c.txt"],
    );
    fs::write(dir.join("a.txt"), "mine\n").unwrap();
    fs::write(dir.join("b.txt"), "mine too\n").unwrap();
    // Overlooked and not on the disk, as in a sparse checkout: it stays that way.
    fs::remove_file(dir.join("c.txt")).unwrap();
    let s = run(&dir, &[], || {
        fs::write(dir.join("a.txt"), "LOST\n").unwrap();
        fs::remove_file(dir.join("b.txt")).unwrap();
    });
    assert!(s.kept);
    assert_eq!(s.changed, 2, "{s:?}");
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert_eq!((u.restored, u.left.len()), (2, 0), "{u:?}");
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "mine\n");
    assert_eq!(fs::read_to_string(dir.join("b.txt")).unwrap(), "mine too\n");
    assert!(!dir.join("c.txt").exists());
    // The repository still overlooks them.
    let tags = git(&dir, &["ls-files", "-v", "a.txt", "b.txt"]);
    assert_eq!(tags, "S a.txt\nh b.txt");
}

#[test]
fn undo_brings_a_file_back_as_it_was_on_the_disk() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, dir) = repo();
    let dos = "one\r\ntwo\r\n";
    fs::write(dir.join("dos.txt"), dos).unwrap();
    fs::write(dir.join("notes.dat"), "the real content\n").unwrap();
    fs::write(
        dir.join(".gitattributes"),
        "dos.txt text\nnotes.dat filter=big\n",
    )
    .unwrap();
    // A filter that keeps something else than the file in the repository, as Git LFS does.
    git(&dir, &["config", "filter.big.clean", "echo pointer"]);
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "more"]);
    let secret = dir.join("b.txt");
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
    let s = run(&dir, &[], || {
        for file in ["dos.txt", "notes.dat", "b.txt"] {
            fs::write(dir.join(file), "LOST\n").unwrap();
        }
    });
    assert_eq!(s.changed, 3, "{s:?}");
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert_eq!((u.restored, u.left.len()), (3, 0), "{u:?}");
    let now = |file: &str| fs::read_to_string(dir.join(file)).unwrap();
    assert_eq!(now("dos.txt"), dos);
    assert_eq!(now("notes.dat"), "the real content\n");
    assert_eq!(now("b.txt"), "bee\n");
    let mode = fs::metadata(&secret).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// A command may tell git to ignore what it overwrote.
#[test]
fn a_file_the_command_had_git_ignore_still_comes_back() {
    let (_t, dir) = repo();
    fs::write(dir.join("new.txt"), "only copy\n").unwrap();
    let s = run(&dir, &[], || {
        fs::write(dir.join("new.txt"), "LOST\n").unwrap();
        fs::write(dir.join(".gitignore"), "target/\nnew.txt\n").unwrap();
    });
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert_eq!((u.restored, u.left.len()), (2, 0), "{u:?}");
    let back = fs::read_to_string(dir.join("new.txt")).unwrap();
    assert_eq!(back, "only copy\n");
}

#[test]
fn a_file_with_another_name_somewhere_else_gets_no_point() {
    let (tmp, dir) = repo();
    fs::hard_link(dir.join("a.txt"), tmp.path().join("outside.txt")).unwrap();
    let e = begin(cwd(&dir), &words(&["a.txt"])).unwrap_err();
    assert!(e.message.contains("several names"), "{}", e.message);
}

#[test]
fn a_repository_inside_with_no_commit_yet_does_not_stop_a_point() {
    let (_t, dir) = repo();
    fs::create_dir_all(dir.join("draft [1]")).unwrap();
    git(&dir.join("draft [1]"), &["init", "-q"]);
    fs::write(dir.join("draft [1]/x"), "x").unwrap();
    let s = run(&dir, &["a.txt"], || {
        fs::remove_file(dir.join("a.txt")).unwrap();
        fs::write(dir.join("made"), "m").unwrap();
    });
    assert_eq!(s.changed, 2, "{s:?}");
    let u = undo::undo(cwd(&dir), &s.id).unwrap();
    assert_eq!((u.restored, u.removed, u.left.len()), (1, 1, 0), "{u:?}");
    assert!(dir.join("draft [1]/x").exists());
}
