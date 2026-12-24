//! What is known of each space's branch, kept so that no click waits on git.
//!
//! An edit answers with what is known ([`Branches::known`]); only the window's timed look brings it
//! up to date ([`Branches::refresh`]), for all folders at once. git is started only when one of the
//! files its answer comes from has changed, so a folder nobody works in costs a few `stat` calls.

use super::git::{self, GitInfo};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// git is asked again after this long even when nothing looks changed, for what the watched files
/// do not show (a branch's upstream set in the global config, a clock set back).
const TRUST: Duration = Duration::from_secs(120);

/// When a file was last written and its size; `None` for one that is not there.
type Mark = Option<(SystemTime, u64)>;

fn mark(path: &Path) -> Mark {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Where a repository keeps its files: its own folder (a worktree has one to itself) and the one
/// all its worktrees share.
struct Repo {
    own: PathBuf,
    common: PathBuf,
}

/// The repository `folder` is in, found as git finds it: the nearest `.git` at or above it.
fn repo_of(folder: &Path) -> Option<Repo> {
    let dot = folder
        .ancestors()
        .map(|dir| dir.join(".git"))
        .find(|p| p.exists())?;
    if dot.is_dir() {
        return Some(Repo {
            common: dot.clone(),
            own: dot,
        });
    }
    // A worktree or a submodule: `.git` is a file that names the folder.
    let text = std::fs::read_to_string(&dot).ok()?;
    let own = dot.parent()?.join(text.strip_prefix("gitdir:")?.trim());
    let common = std::fs::read_to_string(own.join("commondir"))
        .map_or_else(|_| own.clone(), |rest| own.join(rest.trim()));
    Some(Repo { own, common })
}

/// The marks of every file `info` was read from: which branch is out, where it and its upstream
/// point, and which upstream it follows.
fn marks(folder: &Path, info: &GitInfo) -> Vec<Mark> {
    let Some(repo) = repo_of(folder) else {
        return Vec::new();
    };
    let mut files = vec![
        repo.own.join("HEAD"),
        repo.common.join("config"),
        repo.common.join("packed-refs"),
        repo.common.join("reftable").join("tables.list"),
    ];
    let refs = repo.common.join("refs");
    if let Some(branch) = &info.branch {
        files.push(refs.join("heads").join(branch));
    }
    if let Some(upstream) = &info.upstream {
        files.push(refs.join("remotes").join(upstream));
        files.push(refs.join("heads").join(upstream));
    }
    files.iter().map(|f| mark(f)).collect()
}

struct Known {
    at: Instant,
    marks: Vec<Mark>,
    info: GitInfo,
}

#[derive(Default)]
pub struct Branches {
    known: Mutex<BTreeMap<PathBuf, Known>>,
}

impl Branches {
    /// What was last read of `folder`, however long ago. A folder never read is read now, so a new
    /// space shows its branch at once.
    pub fn known(&self, folder: &Path) -> GitInfo {
        if let Some(known) = self.known.lock().unwrap().get(folder) {
            return known.info.clone();
        }
        self.read(folder)
    }

    /// Brings `folders` up to date, asking git about those that changed, all at the same time, and
    /// forgets every other folder.
    pub fn refresh(&self, folders: &[&Path]) {
        let due: Vec<&Path> = {
            let mut known = self.known.lock().unwrap();
            known.retain(|folder, _| folders.contains(&folder.as_path()));
            let mut due: Vec<&Path> = folders
                .iter()
                .copied()
                .filter(|folder| known.get(*folder).is_none_or(|k| is_stale(folder, k)))
                .collect();
            due.sort_unstable();
            due.dedup();
            due
        };
        std::thread::scope(|scope| {
            for folder in due {
                scope.spawn(move || self.read(folder));
            }
        });
    }

    fn read(&self, folder: &Path) -> GitInfo {
        // Marked before git runs, so a change made meanwhile is seen as one at the next look. The
        // files to mark depend on the answer, so an answer that names others is marked after.
        let before = self
            .known
            .lock()
            .unwrap()
            .get(folder)
            .map(|k| k.info.clone())
            .unwrap_or_default();
        let marked = marks(folder, &before);
        let info = git::read(folder);
        let marks = if (&info.branch, &info.upstream) == (&before.branch, &before.upstream) {
            marked
        } else {
            marks(folder, &info)
        };
        self.known.lock().unwrap().insert(
            folder.to_path_buf(),
            Known {
                at: Instant::now(),
                marks,
                info: info.clone(),
            },
        );
        info
    }
}

fn is_stale(folder: &Path, known: &Known) -> bool {
    known.at.elapsed() >= TRUST || marks(folder, &known.info) != known.marks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(["-c", "init.defaultBranch=main"])
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }

    fn repo(at: &Path) {
        std::fs::create_dir_all(at).unwrap();
        git(at, &["init", "-q"]);
        git(at, &["commit", "-q", "--allow-empty", "-m", "one"]);
    }

    /// Whether the next look would start git for `folder`.
    fn would_ask(branches: &Branches, folder: &Path) -> bool {
        is_stale(folder, &branches.known.lock().unwrap()[folder])
    }

    #[test]
    fn a_quiet_repository_is_not_asked_again_and_a_switch_of_branch_is_seen() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("work");
        repo(&dir);
        let branches = Branches::default();
        assert_eq!(branches.known(&dir).branch.as_deref(), Some("main"));
        assert!(!would_ask(&branches, &dir));

        git(&dir, &["switch", "-q", "-c", "feature/login"]);
        // An edit still answers from what is known: only the timed look asks.
        assert_eq!(branches.known(&dir).branch.as_deref(), Some("main"));
        assert!(would_ask(&branches, &dir));
        branches.refresh(&[&dir]);
        assert_eq!(
            branches.known(&dir).branch.as_deref(),
            Some("feature/login")
        );
        assert!(!would_ask(&branches, &dir));
    }

    #[test]
    fn a_commit_and_a_fetch_change_the_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let (origin, clone) = (tmp.path().join("origin"), tmp.path().join("clone"));
        repo(&origin);
        git(tmp.path(), &["clone", "-q", "origin", "clone"]);
        let branches = Branches::default();
        let first = branches.known(&clone);
        assert_eq!(first.upstream.as_deref(), Some("origin/main"));
        assert_eq!((first.ahead, first.behind), (0, 0));

        git(&clone, &["commit", "-q", "--allow-empty", "-m", "mine"]);
        branches.refresh(&[&clone]);
        assert_eq!(branches.known(&clone).ahead, 1);
        assert!(!would_ask(&branches, &clone));

        git(&origin, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
        git(&clone, &["fetch", "-q"]);
        branches.refresh(&[&clone]);
        let now = branches.known(&clone);
        assert_eq!((now.ahead, now.behind), (1, 1));
    }

    #[test]
    fn a_worktree_and_a_folder_inside_a_repository_follow_their_own_branch() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, tree) = (tmp.path().join("work"), tmp.path().join("tree"));
        repo(&dir);
        git(&dir, &["worktree", "add", "-q", "-b", "side", "../tree"]);
        let inside = tree.join("src");
        std::fs::create_dir_all(&inside).unwrap();
        let branches = Branches::default();
        assert_eq!(branches.known(&dir).branch.as_deref(), Some("main"));
        assert_eq!(branches.known(&inside).branch.as_deref(), Some("side"));

        git(&tree, &["switch", "-q", "-c", "other"]);
        assert!(would_ask(&branches, &inside));
        branches.refresh(&[&dir, &inside]);
        assert_eq!(branches.known(&inside).branch.as_deref(), Some("other"));
        assert_eq!(branches.known(&dir).branch.as_deref(), Some("main"));
    }

    #[test]
    fn a_plain_folder_is_noticed_when_it_becomes_a_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("notes");
        std::fs::create_dir_all(&dir).unwrap();
        let branches = Branches::default();
        assert_eq!(branches.known(&dir), GitInfo::default());
        assert!(!would_ask(&branches, &dir));
        repo(&dir);
        assert!(would_ask(&branches, &dir));
        branches.refresh(&[&dir]);
        assert_eq!(branches.known(&dir).branch.as_deref(), Some("main"));
    }

    #[test]
    fn a_folder_no_longer_open_is_forgotten() {
        let tmp = tempfile::tempdir().unwrap();
        let branches = Branches::default();
        branches.known(tmp.path());
        branches.refresh(&[]);
        assert!(branches.known.lock().unwrap().is_empty());
    }
}
