//! Moving a goal's step to a computer that does not have the project yet.
//!
//! A goal lists computers and folders. When none of the listed ones takes a step (one is away,
//! one never had the project), HQ gets another computer ready instead of waiting: it looks for the
//! folder at the same place under that computer's home, and clones the goal's repository there
//! when nothing is there. A clone only adds a folder, and a folder that is already there is used
//! only when it is a working copy of the same repository.

use std::path::Path;
use std::sync::Arc;

use hq_core::config::HqConfig;
use hq_core::goal::Spec;
use hq_db::Database;
use hq_db::goals::{self, Goal};

use crate::agent_host::{ExecAsk, ExecOutcome, ExecWall, Host, HostBackend};
use crate::harness_session::placement::{self, Need, Verdict};
use crate::harness_session::placement_apply::{self, Ask};
use crate::harness_session::placement_folder::{exists, under_home};
use crate::harness_session::weight::Work;
use crate::harness_session::{Purpose, choose_edge};

/// A project folder ready on a computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brought {
    pub folder: String,
    /// HQ cloned it just now.
    pub cloned: bool,
}

const LOOK_SECS: u64 = 15;
const CLONE_SECS: u64 = 600;
const REASON_CHARS: usize = 200;

/// A GitHub owner or repository name that cannot be read as an option or a path.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The goal repository `folder` holds: the one named like the folder. No other guess is made.
pub fn repo_for<'a>(repos: &'a [String], folder: &str) -> Option<&'a str> {
    let name = Path::new(folder.trim_end_matches('/'))
        .file_name()?
        .to_str()?;
    repos.iter().map(String::as_str).find(|r| {
        r.split_once('/').is_some_and(|(owner, repo)| {
            plain(owner) && plain(repo) && repo.eq_ignore_ascii_case(name)
        })
    })
}

/// Where `folder` would be on the computer whose home is `home`. `None` for a folder that is not
/// under a home folder: HQ does not make folders anywhere else.
fn target(folder: &str, home: &str) -> Option<String> {
    let home = home.trim_end_matches('/');
    let folder = folder.trim_end_matches('/');
    let rel = match folder
        .strip_prefix("~/")
        .or_else(|| folder.strip_prefix(home).and_then(|r| r.strip_prefix('/')))
    {
        Some(rel) => rel,
        None => under_home(folder)?,
    };
    let fine = !home.is_empty() && !rel.is_empty() && !rel.split('/').any(|part| part == "..");
    fine.then(|| format!("{home}/{rel}"))
}

fn run(
    host: &dyn HostBackend,
    cwd: &str,
    argv: &[&str],
    secs: u64,
    wall: ExecWall,
) -> Result<ExecOutcome, String> {
    host.exec(&ExecAsk {
        argv: argv.iter().map(|a| a.to_string()).collect(),
        cwd: cwd.to_string(),
        timeout_secs: Some(secs),
        wall: Some(wall),
    })
    .map_err(|e| e.to_string())
}

/// Whether the copy at `path` has a commit and its origin is `repo`.
fn is_copy_of(host: &dyn HostBackend, path: &str, repo: &str) -> bool {
    let ask = |argv: &[&str]| {
        run(host, path, argv, LOOK_SECS, ExecWall::Closed)
            .ok()
            .filter(|done| done.exit_code == Some(0))
            .map(|done| done.stdout.trim().to_ascii_lowercase())
    };
    if ask(&["git", "rev-parse", "-q", "--verify", "HEAD"]).is_none() {
        return false;
    }
    let repo = repo.to_ascii_lowercase();
    ask(&["git", "config", "--get", "remote.origin.url"]).is_some_and(|url| {
        let url = url.trim_end_matches('/');
        let url = url.strip_suffix(".git").unwrap_or(url);
        url.strip_suffix(&repo)
            .is_some_and(|head| head.ends_with('/') || head.ends_with(':'))
    })
}

/// What git said went wrong, on one line.
fn said(done: &ExecOutcome) -> String {
    if done.timed_out {
        return format!("git clone took longer than {} minutes", CLONE_SECS / 60);
    }
    let line = done
        .stderr
        .lines()
        .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
        .or_else(|| done.stderr.lines().rfind(|l| !l.trim().is_empty()))
        .unwrap_or("git clone failed");
    line.chars().take(REASON_CHARS).collect()
}

/// Makes `repo` ready on `host` where `folder` would be.
pub fn bring(host: &dyn HostBackend, folder: &str, repo: &str) -> Result<Brought, String> {
    if !repo
        .split_once('/')
        .is_some_and(|(owner, name)| plain(owner) && plain(name))
    {
        return Err(format!("{repo} is not a repository name"));
    }
    let home = host
        .realpaths(&[])
        .map(|paths| paths.home)
        .ok_or("it does not answer")?;
    let folder = target(folder, &home)
        .ok_or_else(|| format!("{folder} is not under a home folder, so HQ does not make it"))?;
    match exists(host, &folder) {
        Some(true) if is_copy_of(host, &folder, repo) => {
            return Ok(Brought {
                folder,
                cloned: false,
            });
        }
        Some(true) => {
            return Err(format!(
                "{folder} is there but is not a working copy of {repo}"
            ));
        }
        Some(false) => {}
        None => return Err("it does not answer".into()),
    }
    let url = format!("https://github.com/{repo}.git");
    let done = run(
        host,
        &home,
        &["git", "clone", "--", &url, &folder],
        CLONE_SECS,
        ExecWall::Logins,
    )?;
    if done.exit_code != Some(0) {
        return Err(said(&done));
    }
    Ok(Brought {
        folder,
        cloned: true,
    })
}

/// The computers that could take a helper for this work now, best first.
pub fn ready_computers(
    db: &Arc<Database>,
    cfg: &HqConfig,
    hosts: &[Host],
    purpose: Purpose,
    repo: Option<&str>,
    now: i64,
) -> Vec<String> {
    let work = Work::standard();
    let ask = Ask {
        purpose,
        work: &work,
        harness: None,
        cwd: None,
        repo,
    };
    let mut candidates = placement_apply::candidates(db, cfg, hosts, &ask, now);
    let need = Need::new(cfg.agent_host.placement.need_gib(), work.weight, false);
    let mut out = Vec::new();
    while let Verdict::Placed(placed) = placement::place(&candidates, &need) {
        candidates.retain(|c| c.name != placed.host);
        // The last look can be minutes old, and a computer that was just shut still reads as seen.
        if hosts
            .iter()
            .any(|h| h.name() == placed.host && choose_edge::host_up(&**h))
        {
            out.push(placed.host);
        }
    }
    out
}

/// `spec` with the computers and project folders the goal's work moved to. Only a list that
/// already names some gets more: an empty list means any, and one entry would narrow it.
pub fn widened(spec: &Spec, places: &[(String, Option<String>)]) -> Spec {
    let mut spec = spec.clone();
    let scope = &mut spec.in_scope;
    for (host, folder) in places {
        // First, so a check that names no computer asks where the work was done.
        if !scope.hosts.is_empty() && !scope.hosts.contains(host) {
            scope.hosts.insert(0, host.clone());
        }
        if let Some(folder) = folder
            && !scope.folders.is_empty()
            && !scope.folders.contains(folder)
            && repo_for(&scope.repos, folder).is_some()
        {
            scope.folders.push(folder.clone());
        }
    }
    spec
}

/// The goal as its checks and charter should see it: with where its helpers have worked.
pub fn as_worked(db: &Database, goal: &Goal) -> anyhow::Result<Goal> {
    let places = db.with_conn(|c| goals::helper_places(c, &goal.id, false))?;
    let mut goal = goal.clone();
    goal.spec = widened(&goal.spec, &places);
    Ok(goal)
}

#[cfg(test)]
#[path = "reach_tests.rs"]
mod tests;
