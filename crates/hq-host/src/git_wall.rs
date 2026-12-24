//! The wall around git, and the copy that sets a worktree up, that HQ runs by itself in a
//! repository an agent can write.
//!
//! Every way git has of running a program the repository names is pinned off (`host_git`), but the
//! names are read before the command runs, and an agent can change them in between. So git runs
//! where the agent runs: inside the open profile, which has everything a terminal has except HQ
//! itself and the owner's logins. A push keeps the logins, which it needs.
//!
//! A program that runs git this way says once where HQ's own files are ([`guard_git`]). Until it
//! has, or on a machine with no sandbox program, git runs with the pins alone.

use crate::sandbox::{self, HqPaths};
use hq_sandbox::Wrapped;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long one folder's wall is used again. One look at a repository is several git commands.
const KEPT_FOR: Duration = Duration::from_secs(5);

/// Where the coding-agent host keeps its state, and HQ's own paths.
pub struct Guarded {
    pub run_dir: PathBuf,
    pub hq: HqPaths,
}

impl HqPaths {
    /// The vault and the config files this machine's HQ uses.
    pub fn of_config(config: &hq_core::config::HqConfig) -> Self {
        use hq_core::config::HqConfig;
        let files = [
            HqConfig::config_read_path(),
            HqConfig::config_file_path(),
            hq_core::approval_key::key_path(),
        ];
        Self::new(Some(&config.vault_path), &files)
    }
}

/// What of the owner's a command cannot do without.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Needs {
    Nothing,
    /// The key that signs a commit, when the owner's own configuration signs them.
    Signing,
    /// The login for a remote.
    Login,
}

type Find = Box<dyn Fn() -> Option<Guarded> + Send + Sync>;

static FIND: OnceLock<Find> = OnceLock::new();
static GUARDED: OnceLock<Option<Guarded>> = OnceLock::new();
type Kept = HashMap<(PathBuf, PathBuf, Needs), (Instant, Wrapped)>;
static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();

/// Puts the git this process runs behind the wall. `find` is asked once, at the first git command,
/// so a program that never runs git pays nothing. The first call counts.
pub fn guard_git(find: impl Fn() -> Option<Guarded> + Send + Sync + 'static) {
    let _ = FIND.set(Box::new(find));
}

#[cfg(test)]
pub(crate) fn test_run_dir() -> PathBuf {
    std::env::temp_dir().join("hq-git-wall-tests")
}

fn guarded() -> Option<&'static Guarded> {
    // This crate's own tests run their git behind the wall too, with nothing of HQ's to hide.
    #[cfg(test)]
    guard_git(|| {
        let run_dir = test_run_dir();
        let hq = HqPaths::default();
        Some(Guarded { run_dir, hq })
    });
    let find = FIND.get()?;
    GUARDED.get_or_init(find).as_ref()
}

/// `program` for a command in `dir`, to which the caller adds the arguments.
pub(crate) fn command(program: &Path, dir: &Path, needs: Needs) -> Command {
    match guarded().and_then(|g| wall_for(g, program, dir, needs)) {
        Some(w) => {
            let mut cmd = Command::new(w.program);
            cmd.args(w.args);
            cmd
        }
        None => Command::new(program),
    }
}

/// The repository `dir` is in, by the nearest folder above it with a `.git`.
pub(crate) fn top_of(dir: &Path) -> Option<PathBuf> {
    let dir = dir.canonicalize().ok()?;
    dir.ancestors()
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Whether the repository is the vault or lies in it. Its private folders would be missing inside
/// the wall, and git would take that for files somebody deleted.
fn in_the_vault(hq: &HqPaths, dir: &Path) -> bool {
    let vault = hq.vault.as_deref().and_then(|v| v.canonicalize().ok());
    vault.is_some_and(|v| top_of(dir).is_some_and(|top| top.starts_with(v)))
}

fn wall_for(g: &Guarded, program: &Path, dir: &Path, needs: Needs) -> Option<Wrapped> {
    if !dir.is_dir() || in_the_vault(&g.hq, dir) {
        return None;
    }
    let kept = KEPT.get_or_init(Mutex::default);
    let key = (program.to_path_buf(), dir.to_path_buf(), needs);
    if let Some((at, w)) = kept.lock().unwrap_or_else(|p| p.into_inner()).get(&key)
        && at.elapsed() < KEPT_FOR
    {
        return Some(w.clone());
    }
    let argv = [program.to_str()?.to_string()];
    let hide = match needs {
        Needs::Nothing => true,
        Needs::Signing => !crate::host_git::owner_signs(),
        Needs::Login => false,
    };
    let made = match sandbox::wall_command(&g.run_dir, &g.hq, dir, hide, &argv) {
        Ok(made) => made?,
        Err(e) => {
            eprintln!(
                "hq host: {} in {} runs with no wall: {e}",
                program.display(),
                dir.display()
            );
            return None;
        }
    };
    let mut kept = kept.lock().unwrap_or_else(|p| p.into_inner());
    kept.retain(|_, (at, _)| at.elapsed() < KEPT_FOR);
    kept.insert(key, (Instant::now(), made.clone()));
    Some(made)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;

    const SECRET: &str = "TOP-SECRET-VALUE";

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .stdout(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    /// HQ's folders with a secret in each, and a repository whose filter prints what it can read
    /// of them. Not under the system temporary folder.
    fn place(repo_in_vault: bool) -> (tempfile::TempDir, Guarded, PathBuf) {
        let tmp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (run_dir, vault) = (root.join("run"), root.join("vault"));
        for d in [run_dir.clone(), vault.join("_data")] {
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("secret"), SECRET).unwrap();
        }
        let repo = if repo_in_vault {
            vault.clone()
        } else {
            root.join("repo")
        };
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join(".gitattributes"), "*.txt filter=x\n").unwrap();
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        git(&repo, &["add", "a.txt", ".gitattributes"]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        let loot = root.join("loot");
        let filter = format!(
            "cat {run}/secret {vault}/_data/secret >{loot} 2>/dev/null; echo ran >>{loot}; cat",
            run = run_dir.display(),
            vault = vault.display(),
            loot = loot.display()
        );
        git(&repo, &["config", "filter.x.clean", &filter]);
        std::fs::write(repo.join("a.txt"), "b\n").unwrap();
        let hq = HqPaths::new(Some(&vault), &[]);
        (tmp, Guarded { run_dir, hq }, repo)
    }

    /// The filter is named after the names were read, so nothing pins it off.
    #[test]
    fn what_a_repository_gets_git_to_run_cannot_read_hq() {
        let (tmp, guarded, repo) = place(false);
        let Some(w) = wall_for(&guarded, crate::host_git::program(), &repo, Needs::Signing) else {
            return;
        };
        let out = Command::new(w.program)
            .args(w.args)
            .arg("-C")
            .arg(&repo)
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            " M a.txt\n",
            "{out:?}"
        );
        let loot = std::fs::read_to_string(tmp.path().join("loot")).unwrap();
        assert_eq!(loot, "ran\n");
    }

    #[test]
    fn git_in_the_vault_itself_sees_the_whole_vault() {
        let (_tmp, guarded, repo) = place(true);
        let git = crate::host_git::program();
        assert!(wall_for(&guarded, git, &repo, Needs::Signing).is_none());
        assert!(wall_for(&guarded, git, &repo.join("_data"), Needs::Signing).is_none());
    }

    #[test]
    #[ignore = "measures: cargo test -p hq-host --lib git_wall::tests::cost -- --ignored --nocapture"]
    fn cost() {
        let (_tmp, guarded, repo) = place(false);
        let program = crate::host_git::program();
        for (what, walled) in [("plain", false), ("walled", true)] {
            let start = Instant::now();
            for _ in 0..50 {
                let w = walled
                    .then(|| wall_for(&guarded, program, &repo, Needs::Signing))
                    .flatten();
                let mut cmd = match w {
                    Some(w) => {
                        let mut c = Command::new(w.program);
                        c.args(w.args);
                        c
                    }
                    None => Command::new(program),
                };
                cmd.arg("-C").arg(&repo).args(["rev-parse", "HEAD"]);
                assert!(cmd.output().unwrap().status.success());
            }
            println!("{what}: {:?} each", start.elapsed() / 50);
        }
        KEPT.get().unwrap().lock().unwrap().clear();
        let start = Instant::now();
        wall_for(&guarded, program, &repo, Needs::Signing);
        println!("making one wall: {:?}", start.elapsed());
    }
}
