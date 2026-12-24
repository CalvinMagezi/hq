//! `host.clean_look` and `host.clean_apply`: giving disk back on this machine, by name.
//!
//! A look walks a fixed list of places that hold only what the machine makes again by itself and
//! says what each would give back and what getting it back costs (compute or a download). It
//! deletes nothing and runs no command line, so it needs no approval. A clean takes ids from such a
//! look, works the list out again at that moment and removes only an id that is still on it: a
//! checkout a helper has since opened, a build folder touched a moment ago, a folder that became a
//! link are all left alone. Nothing a caller sends becomes a path.
//!
//! What is on the list:
//! - `target:<repo>/<session>`: a Rust `target` folder (it carries cargo's own `CACHEDIR.TAG`) in a
//!   checkout HQ made, which no pane uses, untouched for a while.
//! - `worktree:<repo>/<session>`: a whole checkout HQ made that no pane uses, untouched for days,
//!   with nothing uncommitted and no finished file git ignores, whose commit is on some branch or tag (so none is lost).
//! - `cache:<name>`: a tool's own cache under the owner's home (`hq_core::machine_clean::CACHE_NAMES`),
//!   not while a helper is working, since a build may be reading it.

mod walk;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use hq_core::machine_clean::{
    self as shape, Candidate, CleanLook, CleanReport, Kept, Kind, MAX_CANDIDATES, MAX_IDS, Outcome,
    Rebuild, Removal, SCHEMA, describe_id, plain_name, valid_id,
};
use serde_json::{Value, json};

use crate::host::Host;
use crate::proto::ErrorBody;
use crate::worktree::{WORKTREES_DIR, git};

/// A `target` folder untouched this long is not being built in.
const TARGET_IDLE: Duration = Duration::from_secs(20 * 60);
/// A checkout untouched this long, with nothing uncommitted, is finished.
const WORKTREE_IDLE: Duration = Duration::from_secs(3 * 24 * 3600);
/// Time one look spends measuring, shared out between the places it finds.
const LOOK_BUDGET: Duration = Duration::from_secs(12);
/// Time one clean spends measuring each thing before it removes it.
const MEASURE_EACH: Duration = Duration::from_secs(20);
/// Folders read per level, so a huge one cannot tie the host up.
const MAX_FOLDERS: usize = 400;
/// Kept lines one look says.
const MAX_KEPT: usize = 24;
/// Cargo writes this at the top of every `target` folder it makes.
const CACHEDIR_SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

/// Only one clean runs at a time on a machine.
static RUNNING: Mutex<()> = Mutex::new(());

/// What a look and a clean need to know about the machine right now.
pub(crate) struct Env {
    /// The HQ folder that holds `worktrees/`.
    pub root: PathBuf,
    pub home: PathBuf,
    /// The working folder of every pane the host holds, whatever its state: a stopped helper can
    /// be resumed in its checkout.
    pub busy: Vec<PathBuf>,
    /// A helper is working, so a build may be reading a shared cache.
    pub any_working: bool,
    pub now: SystemTime,
    pub target_idle: Duration,
    pub worktree_idle: Duration,
}

impl Env {
    fn of_host(host: &Host) -> Result<Self, ErrorBody> {
        let home = crate::workspace::home_dir()
            .ok_or_else(|| error("no_home", "this machine has no home folder to look in"))?;
        let root = crate::workspace::workspace_root()
            .map_err(|e| error("workspace_unavailable", format!("no HQ folder: {e}")))?;
        let panes = host.list();
        Ok(Self {
            root,
            home,
            busy: panes
                .iter()
                .map(|p| p.cwd.canonicalize().unwrap_or_else(|_| p.cwd.clone()))
                .collect(),
            any_working: panes
                .iter()
                .any(|p| p.state == Some(crate::detect::AgentState::Working)),
            now: SystemTime::now(),
            target_idle: TARGET_IDLE,
            worktree_idle: WORKTREE_IDLE,
        })
    }
}

fn error(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

/// One thing a clean could remove.
struct Entry {
    id: String,
    kind: Kind,
    rebuild: Rebuild,
    paths: Vec<PathBuf>,
}

#[derive(Default)]
struct Found {
    entries: Vec<Entry>,
    kept: Vec<Kept>,
}

impl Found {
    fn keep(&mut self, id: &str, why: &str) {
        if self.kept.len() < MAX_KEPT {
            self.kept.push(Kept {
                id: id.into(),
                why: why.into(),
            });
        }
    }
}

fn idle_for(path: &Path, now: SystemTime) -> Option<Duration> {
    let modified = std::fs::symlink_metadata(path).ok()?.modified().ok()?;
    Some(now.duration_since(modified).unwrap_or_default())
}

/// Real, plainly named folders directly under `dir`, in name order.
fn plain_subdirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = rd
        .flatten()
        .take(MAX_FOLDERS)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            (plain_name(&name) && walk::is_real_dir(&e.path())).then(|| (name, e.path()))
        })
        .collect();
    out.sort();
    out
}

fn has_cargo_tag(target: &Path) -> bool {
    use std::io::Read;
    let mut buf = vec![0u8; CACHEDIR_SIGNATURE.len()];
    std::fs::File::open(target.join("CACHEDIR.TAG"))
        .and_then(|mut f| f.read_exact(&mut buf))
        .is_ok()
        && buf == CACHEDIR_SIGNATURE
}

/// The most recent sign a checkout was used: its own folder, its link to the repository, its
/// build folder and its last commit.
fn last_activity(session: &Path, now: SystemTime) -> Duration {
    let ages = [
        idle_for(session, now),
        idle_for(&session.join(".git"), now),
        idle_for(&session.join("target"), now),
        git(session, &["log", "-1", "--format=%ct"])
            .ok()
            .and_then(|t| t.trim().parse::<u64>().ok())
            .map(|ct| {
                now.duration_since(SystemTime::UNIX_EPOCH + Duration::from_secs(ct))
                    .unwrap_or_default()
            }),
    ];
    ages.into_iter().flatten().min().unwrap_or(Duration::ZERO)
}

/// Nothing uncommitted, no finished file that git ignores, and the commit it stands on is on some branch or tag, so removing the
/// checkout loses no work.
fn nothing_to_lose(session: &Path) -> Result<(), &'static str> {
    match crate::worktree::uncommitted(session) {
        Ok(false) => {}
        Ok(true) => return Err("it has changes nobody saved"),
        Err(_) => return Err("git could not read it"),
    }
    match crate::worktree_leftovers::left_behind(session) {
        Ok(files) if files.is_empty() => {}
        Ok(_) => return Err("it has files that git ignores and nobody saved"),
        Err(_) => return Err("git could not read it"),
    }
    match git(
        session,
        &[
            "for-each-ref",
            "--contains",
            "HEAD",
            "--count=1",
            "--format=%(refname)",
        ],
    ) {
        Ok(s) if !s.trim().is_empty() => Ok(()),
        Ok(_) => Err("its commit is not on any branch"),
        Err(_) => Err("git could not read it"),
    }
}

fn enumerate(env: &Env) -> Found {
    let mut found = Found::default();
    let holder = env.root.join(WORKTREES_DIR);
    for (repo, repo_path) in plain_subdirs(&holder) {
        for (session, session_path) in plain_subdirs(&repo_path) {
            let key = format!("{repo}/{session}");
            let canonical = session_path
                .canonicalize()
                .unwrap_or_else(|_| session_path.clone());
            let target = session_path.join("target");
            let has_target = walk::is_real_dir(&target) && has_cargo_tag(&target);
            if env.busy.iter().any(|b| b.starts_with(&canonical)) {
                if has_target {
                    found.keep(&format!("target:{key}"), "a helper has this checkout open");
                }
                continue;
            }
            let age = last_activity(&session_path, env.now);
            if age >= env.worktree_idle {
                match nothing_to_lose(&session_path) {
                    Ok(()) => {
                        found.entries.push(Entry {
                            id: format!("worktree:{key}"),
                            kind: Kind::Worktree,
                            rebuild: Rebuild::Compute,
                            paths: vec![session_path],
                        });
                        continue;
                    }
                    Err(why) if has_target => {
                        found.keep(&format!("worktree:{key}"), why);
                    }
                    Err(_) => {}
                }
            }
            if has_target {
                if idle_for(&target, env.now).is_some_and(|a| a >= env.target_idle) {
                    found.entries.push(Entry {
                        id: format!("target:{key}"),
                        kind: Kind::Target,
                        rebuild: Rebuild::Compute,
                        paths: vec![target],
                    });
                } else {
                    found.keep(&format!("target:{key}"), "built in a moment ago");
                }
            }
        }
    }
    caches(env, &mut found);
    found
}

/// Where each named cache lives under the home folder, and what getting it back costs.
fn cache_places(name: &str) -> &'static [&'static str] {
    match name {
        "cargo-registry" => &[".cargo/registry/cache", ".cargo/registry/src"],
        "npm" => &[".npm/_cacache"],
        "bun" => &[".bun/install/cache"],
        "gradle" => &[".gradle/caches"],
        "xcode-derived-data" => &["Library/Developer/Xcode/DerivedData"],
        "homebrew" => &["Library/Caches/Homebrew"],
        "pip" => &["Library/Caches/pip", ".cache/pip"],
        _ => &[],
    }
}

fn caches(env: &Env, found: &mut Found) {
    let home = env.home.canonicalize().unwrap_or_else(|_| env.home.clone());
    for name in shape::CACHE_NAMES {
        let id = format!("cache:{name}");
        let places = cache_places(name);
        let mut paths = Vec::new();
        let mut linked_away = false;
        for rel in places {
            let path = env.home.join(rel);
            if std::fs::symlink_metadata(&path).is_err() {
                continue;
            }
            // Every part of the way must be a real folder inside the home folder: a cache that
            // is a link to another disk is the owner's arrangement, not ours to empty.
            match path.canonicalize() {
                Ok(c) if c.starts_with(&home) && walk::is_real_dir(&path) => paths.push(path),
                _ => linked_away = true,
            }
        }
        if linked_away {
            found.keep(&id, "it is a link to somewhere else");
        }
        if paths.is_empty() {
            continue;
        }
        if env.any_working {
            found.keep(&id, "a helper is working and may be using it");
            continue;
        }
        found.entries.push(Entry {
            kind: Kind::Cache,
            rebuild: shape::rebuild_of(&id),
            id,
            paths,
        });
    }
}

fn free_bytes(home: &Path) -> Option<u64> {
    hq_core::disk::disk_space(home).map(|d| d.free_bytes)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// What could be given back, measured within a time budget. Deletes nothing.
pub(crate) fn look(env: &Env) -> CleanLook {
    let found = enumerate(env);
    let mut candidates = Vec::new();
    let mut left = found.entries.len() as u32;
    let started = std::time::Instant::now();
    for entry in found.entries {
        let remaining = LOOK_BUDGET.saturating_sub(started.elapsed());
        let (bytes, exact) = walk::size(&entry.paths, remaining / left.max(1));
        left = left.saturating_sub(1);
        if bytes == 0 && exact {
            continue;
        }
        candidates.push(Candidate {
            label: describe_id(&entry.id),
            id: entry.id,
            kind: entry.kind,
            bytes,
            exact,
            rebuild: entry.rebuild,
        });
    }
    candidates.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.id.cmp(&b.id)));
    candidates.truncate(MAX_CANDIDATES);
    CleanLook {
        schema: SCHEMA,
        taken_at: unix_now(),
        candidates,
        kept: found.kept,
        free_bytes: free_bytes(&env.home),
    }
}

/// Removes a folder the list named: a real folder, never a link, and one more look that it is
/// still inside the place it was found in.
fn remove_tree(path: &Path, inside: &Path) -> Result<(), String> {
    if !walk::is_real_dir(path) {
        return Err("it is no longer a plain folder".into());
    }
    let canonical = path.canonicalize().map_err(|_| "it is gone".to_string())?;
    let base = inside
        .canonicalize()
        .map_err(|_| "its place is gone".to_string())?;
    if !canonical.starts_with(&base) {
        return Err("it is not where it was found".into());
    }
    std::fs::remove_dir_all(&canonical).map_err(|e| {
        let kind = match e.kind() {
            std::io::ErrorKind::PermissionDenied => "the machine would not allow it",
            std::io::ErrorKind::NotFound => "part of it disappeared while it was removed",
            _ => "the machine could not remove all of it",
        };
        kind.to_string()
    })
}

fn clean_one(env: &Env, entry: &Entry) -> Result<(), String> {
    match entry.kind {
        Kind::Worktree => {
            let path = &entry.paths[0];
            // The same refusal `worktree.remove` makes, checked once more at the last moment.
            nothing_to_lose(path).map_err(str::to_string)?;
            match crate::worktree::remove(&env.root, path) {
                Ok(r) if r.removed => Ok(()),
                Ok(_) => Err("it has files nobody saved".into()),
                Err(e) => Err(e.message().to_string()),
            }
        }
        Kind::Target => {
            let holder = env.root.join(WORKTREES_DIR);
            entry.paths.iter().try_for_each(|p| remove_tree(p, &holder))
        }
        Kind::Cache => entry
            .paths
            .iter()
            .try_for_each(|p| remove_tree(p, &env.home)),
    }
}

/// Removes the listed ids that are still on the list now. Everything else is reported and left.
pub(crate) fn apply(env: &Env, ids: &[String]) -> Result<CleanReport, ErrorBody> {
    let Ok(_running) = RUNNING.try_lock() else {
        return Err(error(
            "busy",
            "a clean is already running on this machine; wait for it to end",
        ));
    };
    let found = enumerate(env);
    let free_before = free_bytes(&env.home);
    let mut removals = Vec::new();
    let mut done: HashSet<&str> = HashSet::new();
    for id in ids.iter().take(MAX_IDS) {
        if !done.insert(id) {
            continue;
        }
        let skip = |why: &str| Removal {
            id: id.clone(),
            outcome: Outcome::Skipped,
            freed_bytes: 0,
            why: why.into(),
        };
        if !valid_id(id) {
            removals.push(skip("that is not an id this host knows"));
            continue;
        }
        let Some(entry) = found.entries.iter().find(|e| &e.id == id) else {
            let why = found.kept.iter().find(|k| &k.id == id).map_or(
                "it is not on this machine's list now: gone, or no longer finished",
                |k| k.why.as_str(),
            );
            removals.push(skip(why));
            continue;
        };
        let (bytes, _) = walk::size(&entry.paths, MEASURE_EACH);
        removals.push(match clean_one(env, entry) {
            Ok(()) => Removal {
                id: id.clone(),
                outcome: Outcome::Removed,
                freed_bytes: bytes,
                why: String::new(),
            },
            Err(why) => Removal {
                id: id.clone(),
                outcome: Outcome::Failed,
                freed_bytes: 0,
                why,
            },
        });
    }
    Ok(CleanReport {
        schema: SCHEMA,
        removals,
        free_before,
        free_after: free_bytes(&env.home),
    })
}

/// The two host methods. A clean is refused on a locked-down host, like every act on the machine.
pub(crate) fn call(host: &Host, method: &str, params: &Value) -> Result<Value, ErrorBody> {
    match method {
        "host.clean_look" => {
            let env = Env::of_host(host)?;
            serde_json::to_value(look(&env))
                .map_err(|e| error("internal", format!("encoding the look: {e}")))
        }
        "host.clean_apply" => {
            if let Some(lock) = host.lockdown_status() {
                return Err(error(
                    "locked_down",
                    format!(
                        "this host is locked down ({}); nothing is cleaned until it is unlocked there",
                        lock.reason
                    ),
                ));
            }
            let ids: Vec<String> = params
                .get("ids")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .ok_or_else(|| error("invalid_params", "ids is a list of ids from a look"))?;
            if ids.is_empty() || ids.len() > MAX_IDS {
                return Err(error(
                    "invalid_params",
                    format!("give between 1 and {MAX_IDS} ids"),
                ));
            }
            let env = Env::of_host(host)?;
            let report = apply(&env, &ids)?;
            Ok(json!(report))
        }
        other => Err(error("unknown_method", format!("no method {other:?}"))),
    }
}
