use super::*;
use std::process::Command;
use std::time::{Duration, SystemTime};

const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# made by cargo\n";

struct Rig {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

fn git_in(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn rig() -> Rig {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let home = base.join("home");
    let root = home.join("Documents/HQ");
    let repo = base.join("my-app");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    git_in(&repo, &["init", "-q", "-b", "main"]);
    git_in(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    // Real repositories ignore their build folder; so does this one, for every checkout.
    std::fs::write(repo.join(".git/info/exclude"), "target/\n").unwrap();
    Rig {
        _tmp: tmp,
        root,
        home,
        repo,
    }
}

impl Rig {
    /// A checkout HQ made, with a cargo `target` folder of `kb` kilobytes in it.
    fn checkout(&self, session: &str, kb: usize) -> PathBuf {
        let wt = crate::worktree::add(
            &self.root,
            &self.repo,
            session,
            &crate::worktree::Base::Branch {
                name: format!("hq/{session}"),
                from: None,
            },
        )
        .unwrap()
        .path;
        let target = wt.join("target");
        std::fs::create_dir_all(target.join("debug")).unwrap();
        std::fs::write(target.join("CACHEDIR.TAG"), TAG).unwrap();
        std::fs::write(target.join("debug/big"), vec![7u8; kb * 1024]).unwrap();
        wt
    }

    fn env(&self, busy: Vec<PathBuf>, working: bool, days: u64, mins: u64) -> Env {
        Env {
            root: self.root.clone(),
            home: self.home.clone(),
            busy,
            any_working: working,
            // The clock is moved forward so a folder written a moment ago reads as old.
            now: SystemTime::now() + Duration::from_secs(days * 86_400 + mins * 60),
            target_idle: TARGET_IDLE,
            worktree_idle: WORKTREE_IDLE,
        }
    }

    fn cache(&self, rel: &str, kb: usize) -> PathBuf {
        let p = self.home.join(rel);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("blob"), vec![1u8; kb * 1024]).unwrap();
        p
    }
}

fn ids(look: &CleanLook) -> Vec<&str> {
    look.candidates.iter().map(|c| c.id.as_str()).collect()
}

#[test]
fn a_look_lists_idle_build_folders_and_caches_with_their_rebuild_cost_and_deletes_nothing() {
    let r = rig();
    let wt = r.checkout("hs-1", 300);
    let npm = r.cache(".npm/_cacache", 100);
    r.cache("Library/Developer/Xcode/DerivedData", 50);
    let look = look(&r.env(vec![], false, 0, 30));
    assert_eq!(
        ids(&look),
        [
            "target:my-app/hs-1",
            "cache:npm",
            "cache:xcode-derived-data"
        ]
    );
    let by = |id: &str| look.candidates.iter().find(|c| c.id == id).unwrap();
    assert_eq!(by("target:my-app/hs-1").rebuild, Rebuild::Compute);
    assert_eq!(by("cache:npm").rebuild, Rebuild::Download);
    assert_eq!(by("cache:xcode-derived-data").rebuild, Rebuild::Compute);
    assert!(by("target:my-app/hs-1").bytes >= 300 * 1024);
    assert!(by("target:my-app/hs-1").label.contains("my-app/hs-1"));
    assert!(wt.join("target/debug/big").exists() && npm.join("blob").exists());
}

#[test]
fn a_build_folder_touched_a_moment_ago_and_a_checkout_a_helper_has_open_are_kept_with_a_reason() {
    let r = rig();
    let wt = r.checkout("hs-1", 100);
    let _other = r.checkout("hs-2", 100);
    // Nothing has aged: both builds are fresh.
    let fresh = look(&r.env(vec![], false, 0, 0));
    assert!(fresh.candidates.is_empty(), "{:?}", ids(&fresh));
    assert!(fresh.kept.iter().any(|k| k.why.contains("a moment ago")));
    // Aged, but a pane sits inside hs-1.
    let busy = look(&r.env(vec![wt.clone()], false, 0, 30));
    assert_eq!(ids(&busy), ["target:my-app/hs-2"]);
    assert!(
        busy.kept
            .iter()
            .any(|k| k.id == "target:my-app/hs-1" && k.why.contains("open"))
    );
    // A pane in a folder under the checkout counts too.
    let deep = look(&r.env(vec![wt.join("src")], false, 0, 30));
    assert!(!ids(&deep).contains(&"target:my-app/hs-1"));
}

#[test]
fn a_folder_called_target_without_cargos_own_tag_is_never_listed() {
    let r = rig();
    let wt = r.checkout("hs-1", 10);
    std::fs::remove_file(wt.join("target/CACHEDIR.TAG")).unwrap();
    assert!(look(&r.env(vec![], false, 0, 30)).candidates.is_empty());
    std::fs::write(wt.join("target/CACHEDIR.TAG"), "not the signature").unwrap();
    assert!(look(&r.env(vec![], false, 0, 30)).candidates.is_empty());
}

#[test]
fn a_whole_checkout_is_listed_only_when_finished_clean_and_its_commit_is_on_a_branch() {
    let r = rig();
    let wt = r.checkout("hs-1", 100);
    // Ten days on: finished, clean, on its branch. The checkout stands for its build folder.
    let old = look(&r.env(vec![], false, 10, 0));
    assert_eq!(ids(&old), ["worktree:my-app/hs-1"]);
    // An uncommitted file keeps it, and the build folder is still offered.
    std::fs::write(wt.join("notes.txt"), "mine").unwrap();
    let dirty = look(&r.env(vec![], false, 10, 0));
    assert_eq!(ids(&dirty), ["target:my-app/hs-1"]);
    assert!(
        dirty
            .kept
            .iter()
            .any(|k| k.id == "worktree:my-app/hs-1" && k.why.contains("changes nobody saved"))
    );
    std::fs::remove_file(wt.join("notes.txt")).unwrap();
    // So does a finished file git ignores: no status would ever have shown it.
    std::fs::write(r.repo.join(".git/info/exclude"), "target/\nexports/\n").unwrap();
    std::fs::create_dir_all(wt.join("exports")).unwrap();
    std::fs::write(wt.join("exports/report.csv"), "a,b").unwrap();
    let exported = look(&r.env(vec![], false, 10, 0));
    assert_eq!(ids(&exported), ["target:my-app/hs-1"]);
    assert!(exported.kept.iter().any(|k| k.why.contains("git ignores")));
    std::fs::remove_dir_all(wt.join("exports")).unwrap();
    // A detached checkout on a commit no branch holds would lose work.
    git_in(&wt, &["checkout", "-q", "--detach"]);
    git_in(&wt, &["commit", "-q", "--allow-empty", "-m", "only here"]);
    git_in(&r.repo, &["branch", "-q", "-D", "hq/hs-1"]);
    let lost = look(&r.env(vec![], false, 10, 0));
    assert_eq!(ids(&lost), ["target:my-app/hs-1"]);
    assert!(
        lost.kept
            .iter()
            .any(|k| k.why.contains("not on any branch"))
    );
}

#[test]
fn caches_are_not_offered_while_a_helper_is_working_and_a_linked_cache_is_left_alone() {
    let r = rig();
    r.cache(".npm/_cacache", 10);
    let working = look(&r.env(vec![], true, 0, 0));
    assert!(working.candidates.is_empty());
    assert!(
        working
            .kept
            .iter()
            .any(|k| k.id == "cache:npm" && k.why.contains("working"))
    );
    // A cache that is a link to another disk is the owner's arrangement.
    let elsewhere = r.home.parent().unwrap().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("blob"), vec![0u8; 4096]).unwrap();
    std::fs::create_dir_all(r.home.join(".gradle")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, r.home.join(".gradle/caches")).unwrap();
    let l = look(&r.env(vec![], false, 0, 0));
    assert_eq!(ids(&l), ["cache:npm"]);
    assert!(
        l.kept
            .iter()
            .any(|k| k.id == "cache:gradle" && k.why.contains("link"))
    );
    assert!(elsewhere.join("blob").exists());
}

#[test]
fn a_clean_removes_what_is_listed_and_still_eligible_and_reports_what_it_freed() {
    let r = rig();
    let wt = r.checkout("hs-1", 300);
    let npm = r.cache(".npm/_cacache", 100);
    let env = r.env(vec![], false, 0, 30);
    let report = apply(&env, &["target:my-app/hs-1".into(), "cache:npm".into()]).unwrap();
    assert!(
        report
            .removals
            .iter()
            .all(|x| x.outcome == Outcome::Removed)
    );
    assert!(report.freed_bytes() >= 400 * 1024);
    assert!(!wt.join("target").exists(), "the build folder went");
    assert!(wt.join(".git").exists(), "the checkout stays");
    assert!(!npm.exists());
    assert!(report.free_before.is_some() && report.free_after.is_some());
}

#[test]
fn a_clean_leaves_what_became_busy_after_the_look_and_what_it_was_never_offered() {
    let r = rig();
    let wt = r.checkout("hs-1", 100);
    let other = r.checkout("hs-2", 100);
    // The look said both were free; a helper has opened hs-1 since.
    let env = r.env(vec![wt.clone()], false, 0, 30);
    let report = apply(
        &env,
        &[
            "target:my-app/hs-1".into(),
            "target:my-app/hs-2".into(),
            "target:my-app/missing".into(),
            "cache:../etc".into(),
            "/etc".into(),
        ],
    )
    .unwrap();
    let outcome = |id: &str| report.removals.iter().find(|x| x.id == id).unwrap();
    assert_eq!(outcome("target:my-app/hs-1").outcome, Outcome::Skipped);
    assert!(outcome("target:my-app/hs-1").why.contains("open"));
    assert_eq!(outcome("target:my-app/hs-2").outcome, Outcome::Removed);
    assert_eq!(outcome("target:my-app/missing").outcome, Outcome::Skipped);
    assert_eq!(outcome("cache:../etc").outcome, Outcome::Skipped);
    assert_eq!(outcome("/etc").outcome, Outcome::Skipped);
    assert!(wt.join("target/debug/big").exists());
    assert!(!other.join("target").exists());
}

#[test]
fn a_whole_checkout_goes_through_the_same_refusals_as_worktree_remove_and_keeps_its_branch() {
    let r = rig();
    let wt = r.checkout("hs-1", 50);
    let env = r.env(vec![], false, 10, 0);
    let report = apply(&env, &["worktree:my-app/hs-1".into()]).unwrap();
    assert_eq!(report.removals[0].outcome, Outcome::Removed, "{report:?}");
    assert!(!wt.exists());
    let branches = Command::new("git")
        .arg("-C")
        .arg(&r.repo)
        .args(["branch", "--list", "hq/hs-1"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&branches.stdout).contains("hq/hs-1"));
}

#[test]
fn a_link_swapped_in_for_a_listed_folder_is_never_followed() {
    let r = rig();
    let wt = r.checkout("hs-1", 10);
    let env = r.env(vec![], false, 0, 30);
    // The look found a real build folder; before the clean it becomes a link to something precious.
    let precious = r.home.parent().unwrap().join("precious");
    std::fs::create_dir_all(&precious).unwrap();
    std::fs::write(precious.join("keep"), "x").unwrap();
    std::fs::remove_dir_all(wt.join("target")).unwrap();
    std::os::unix::fs::symlink(&precious, wt.join("target")).unwrap();
    let report = apply(&env, &["target:my-app/hs-1".into()]).unwrap();
    assert_eq!(report.removals[0].outcome, Outcome::Skipped);
    assert!(precious.join("keep").exists());
}

#[test]
fn a_clean_takes_at_most_the_most_ids_and_each_only_once() {
    let r = rig();
    let env = r.env(vec![], false, 0, 0);
    let many: Vec<String> = (0..80).map(|i| format!("target:a/s{i}")).collect();
    assert_eq!(apply(&env, &many).unwrap().removals.len(), MAX_IDS);
    let twice = apply(&env, &["cache:npm".into(), "cache:npm".into()]).unwrap();
    assert_eq!(twice.removals.len(), 1);
}

#[test]
fn nothing_in_the_look_carries_a_path() {
    let r = rig();
    r.checkout("hs-1", 10);
    r.cache(".npm/_cacache", 10);
    let text = serde_json::to_string(&look(&r.env(vec![], false, 0, 30))).unwrap();
    assert!(!text.contains(r.home.to_str().unwrap()), "{text}");
}
