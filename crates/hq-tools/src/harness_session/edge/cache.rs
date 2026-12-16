//! The local repository cache of `hq-edge`: one shallow bare mirror per repository, kept between
//! runs with pure-Rust git (`gix`, no git binary on the client side of the protocol) so a repeat
//! run fetches only what changed. The total is capped (`edge_cache.max_mb`, 100 MB by default)
//! and the least recently used mirrors are evicted first, which keeps it safe on a small phone.
//! The checkouts of finished sessions are removed by [`prune_finished_workdirs`].
//!
//! Everything here blocks (disk and network): callers run it on a blocking thread.

use anyhow::{Context, Result, bail};
use hq_core::config::EdgeCacheConfig;
use std::fs;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// Marker file in each mirror: a counter that only grows, so "least recently used" is an exact
/// order and never depends on the clock's resolution.
const USED: &str = "hq-last-used";

pub struct RepoCache {
    root: PathBuf,
    max_bytes: u64,
}

/// What [`RepoCache::ensure`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ensured {
    /// The bare mirror.
    pub path: PathBuf,
    /// Bytes the mirror grew by: what this call pulled over the network.
    pub bytes_transferred: u64,
    /// The mirror was already there, so only a delta was fetched.
    pub reused: bool,
    /// Mirrors evicted to stay under the cap.
    pub evicted: Vec<String>,
}

/// `owner/name` as a single safe folder name.
fn entry_name(repo: &str) -> Result<String> {
    let ok = !repo.is_empty()
        && repo.split('/').count() == 2
        && !repo.contains("..")
        && repo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_'))
        && repo
            .split('/')
            .all(|p| !p.is_empty() && !p.starts_with('.'));
    if !ok {
        bail!("`{repo}` is not an owner/name repository");
    }
    Ok(format!("{}.git", repo.replace('/', "__")))
}

/// Total size of the files under `dir`, not following links.
pub fn dir_size(dir: &Path) -> u64 {
    let Ok(read) = fs::read_dir(dir) else {
        return 0;
    };
    read.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

fn gix_err<E: std::error::Error + Send + Sync + 'static>(what: &str, e: E) -> anyhow::Error {
    anyhow::Error::new(e).context(what.to_string())
}

impl RepoCache {
    pub fn new(root: impl Into<PathBuf>, max_bytes: u64) -> Self {
        Self {
            root: root.into(),
            max_bytes,
        }
    }

    pub fn from_config(cfg: &EdgeCacheConfig) -> Self {
        let root = match &cfg.dir {
            Some(d) if !d.trim().is_empty() => PathBuf::from(d),
            _ => hq_core::config::HqConfig::hq_dir().join("edge-cache"),
        };
        Self::new(root, cfg.max_bytes())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    pub fn total_bytes(&self) -> u64 {
        dir_size(&self.root)
    }

    fn marker(&self, entry: &str) -> u64 {
        fs::read_to_string(self.root.join(entry).join(USED))
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0)
    }

    /// Mirror folder names, least recently used first.
    pub fn entries(&self) -> Vec<String> {
        let mut found: Vec<(u64, String)> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".git"))
            .map(|n| (self.marker(&n), n))
            .collect();
        found.sort();
        found.into_iter().map(|(_, n)| n).collect()
    }

    fn touch(&self, entry: &str) -> Result<()> {
        let newest = self
            .entries()
            .iter()
            .map(|n| self.marker(n))
            .max()
            .unwrap_or(0);
        let now = u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0);
        fs::write(
            self.root.join(entry).join(USED),
            now.max(newest + 1).to_string(),
        )?;
        Ok(())
    }

    /// Makes the mirror of `repo` current: a depth-1 clone the first time, a depth-1 fetch of
    /// what changed afterwards. Marks it most recently used, then evicts the oldest other
    /// mirrors until the cache fits its cap.
    pub fn ensure(&self, repo: &str, url: &str) -> Result<Ensured> {
        let entry = entry_name(repo)?;
        fs::create_dir_all(&self.root)
            .with_context(|| format!("could not create {}", self.root.display()))?;
        let path = self.root.join(&entry);
        let before = dir_size(&path);
        let depth = NonZeroU32::new(1).expect("1 is not zero");
        let shallow = gix::remote::fetch::Shallow::DepthAtRemote(depth);
        let interrupt = AtomicBool::new(false);
        let reused = path.join("HEAD").is_file();
        if reused {
            let repository =
                gix::open(&path).map_err(|e| gix_err("could not open the cached mirror", e))?;
            let remote = repository
                .find_fetch_remote(None)
                .map_err(|e| gix_err("the cached mirror has no remote", e))?
                // A bare clone records no refspec; without one a fetch has nothing to ask for.
                .with_refspecs(
                    ["+refs/heads/*:refs/remotes/origin/*"],
                    gix::remote::Direction::Fetch,
                )
                .map_err(|e| gix_err("bad refspec", e))?;
            remote
                .connect(gix::remote::Direction::Fetch)
                .map_err(|e| gix_err("could not reach the remote", e))?
                .prepare_fetch(gix::progress::Discard, Default::default())
                .map_err(|e| gix_err("could not prepare the fetch", e))?
                .with_shallow(shallow)
                .receive(gix::progress::Discard, &interrupt)
                .map_err(|e| gix_err("the fetch failed", e))?;
        } else {
            // A half-made mirror from an earlier crash would make the clone refuse the folder.
            if path.exists() {
                fs::remove_dir_all(&path)?;
            }
            let mut prepare = gix::prepare_clone_bare(url, &path)
                .map_err(|e| gix_err("could not prepare the clone", e))?
                .with_shallow(shallow);
            if let Err(e) = prepare.fetch_only(gix::progress::Discard, &interrupt) {
                let _ = fs::remove_dir_all(&path);
                return Err(gix_err("the clone failed", e));
            }
        }
        self.touch(&entry)?;
        let bytes_transferred = dir_size(&path).saturating_sub(before);
        let evicted = self.prune(&entry)?;
        Ok(Ensured {
            path,
            bytes_transferred,
            reused,
            evicted,
        })
    }

    /// Removes least recently used mirrors, never `keep`, until the total fits the cap.
    /// Returns the folder names removed.
    pub fn prune(&self, keep: &str) -> Result<Vec<String>> {
        let mut removed = Vec::new();
        let mut total = self.total_bytes();
        for entry in self.entries() {
            if total <= self.max_bytes {
                break;
            }
            if entry == keep {
                continue;
            }
            let dir = self.root.join(&entry);
            let size = dir_size(&dir);
            fs::remove_dir_all(&dir).with_context(|| format!("could not remove {entry}"))?;
            total = total.saturating_sub(size);
            removed.push(entry);
        }
        Ok(removed)
    }

    /// A working copy of the cached mirror at `dest`, for a session's checkout: `dest` is
    /// created, and the mirror is only read.
    pub fn materialize(&self, repo: &str, dest: &Path) -> Result<()> {
        let mirror = self.root.join(entry_name(repo)?);
        if !mirror.join("HEAD").is_file() {
            bail!("{repo} is not in the cache");
        }
        let url = mirror.to_string_lossy().into_owned();
        let interrupt = AtomicBool::new(false);
        let mut prepare = gix::prepare_clone(url.as_str(), dest)
            .map_err(|e| gix_err("could not prepare the checkout", e))?;
        let (mut checkout, _) = prepare
            .fetch_then_checkout(gix::progress::Discard, &interrupt)
            .map_err(|e| gix_err("could not fetch from the mirror", e))?;
        checkout
            .main_worktree(gix::progress::Discard, &interrupt)
            .map_err(|e| gix_err("could not check the files out", e))?;
        Ok(())
    }
}

/// Removes the checkout of every session in `edge_work_root` (`edge-work/<session id>`) whose
/// session is over (`ready_for_review`, `blocked` or `handed_over`) or unknown to the database, so
/// finished work does not pile up. A session still working keeps its folder. Returns how many
/// folders were removed.
pub fn prune_finished_workdirs(
    db: &hq_db::Database,
    edge_work_root: &Path,
    keep: &[&str],
) -> Result<usize> {
    let mut removed = 0;
    let Ok(read) = fs::read_dir(edge_work_root) else {
        return Ok(0);
    };
    for entry in read.flatten() {
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        if keep.contains(&id.as_str()) || !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let key = id.clone();
        let row = db.with_conn(move |c| hq_db::edge_sessions::get(c, &key))?;
        let over = match row {
            Some(r) => super::phase::Phase::parse(&r.phase).is_none_or(|p| p.is_terminal()),
            // A folder no session claims has nothing waiting on it.
            None => true,
        };
        if over && fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}
