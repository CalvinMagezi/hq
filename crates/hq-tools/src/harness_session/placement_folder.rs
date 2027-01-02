//! Which computers can work in the folder a start names.
//!
//! Computers have their own home folders, so `/Users/<one>/Developer/app` on one is
//! `/Users/<other>/Developer/app` on another. The folder is looked for as written and then at the same
//! place under each home, by asking the computer. A start moves off the computer that has the
//! folder as written only when it asks for a worktree and the other copy has the commit the work
//! starts from, so nothing uncommitted or unpushed is left behind.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use hq_core::config::HqConfig;
use hq_db::Database;
use serde_json::{Value, json};

use super::placement::{Candidate, Holds, LaneFit, Seen};
use super::{CwdBound, autonomy, checkout};
use crate::agent_host::{ExecAsk, ExecOutcome, ExecWall, Host, HostBackend, WorktreeBase};

const LOOK_SECS: u64 = 10;

/// How the start changes when it goes to a computer that does not have the folder as written.
pub struct Move {
    pub cwd: String,
    /// The worktree, pinned to the commit the work starts from.
    pub worktree: Option<Value>,
}

/// The path under the home folder, for a folder under `/Users/<name>` or `/home/<name>`.
pub(crate) fn under_home(cwd: &str) -> Option<&str> {
    let rest = cwd
        .strip_prefix("/Users/")
        .or_else(|| cwd.strip_prefix("/home/"))?;
    let (_, rel) = rest.split_once('/')?;
    Some(rel.trim_end_matches('/')).filter(|r| !r.is_empty())
}

fn run(host: &dyn HostBackend, cwd: &str, argv: &[&str]) -> Result<ExecOutcome, Option<String>> {
    host.exec(&ExecAsk {
        argv: argv.iter().map(|a| a.to_string()).collect(),
        cwd: cwd.to_string(),
        timeout_secs: Some(LOOK_SECS),
        wall: Some(ExecWall::Closed),
    })
    .map_err(|e| e.code().map(str::to_string))
}

/// Whether `path` is a folder on `host`, or `None` when it cannot be asked.
pub(crate) fn exists(host: &dyn HostBackend, path: &str) -> Option<bool> {
    if let Some(known) = host.dir_exists(Path::new(path)) {
        return Some(known);
    }
    match run(host, path, &["true"]) {
        Ok(_) => Some(true),
        Err(Some(code)) if code == "cwd_missing" => Some(false),
        Err(_) => None,
    }
}

/// The commit a start in `cwd` would work from there.
fn start_commit(host: &dyn HostBackend, cwd: &str, worktree: &WorktreeBase) -> Option<String> {
    let refs = match worktree {
        WorktreeBase::Branch { name, from } => vec![
            format!("refs/heads/{name}"),
            from.clone().unwrap_or_else(|| "HEAD".to_string()),
        ],
        WorktreeBase::Detached(r) => vec![r.clone()],
    };
    let script =
        r#"for r in "$@"; do git rev-parse -q --verify "$r^{commit}" && exit 0; done; exit 3"#;
    let mut argv = vec!["sh", "-c", script, "sh"];
    argv.extend(refs.iter().map(String::as_str));
    let done = run(host, cwd, &argv).ok()?;
    let sha = done.stdout.trim();
    (done.exit_code == Some(0) && sha.len() >= 40 && sha.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| sha.to_string())
}

/// Whether the copy at `path` can carry the work: it has `commit` and no branch of the same name
/// that points elsewhere. With no commit to compare (the folder's own computer is away), it has to
/// be a repository that knows what a detached checkout asks for.
fn copy_will_do(
    host: &dyn HostBackend,
    path: &str,
    worktree: &WorktreeBase,
    commit: Option<&str>,
) -> bool {
    let branch = match worktree {
        WorktreeBase::Branch { name, .. } => name.as_str(),
        WorktreeBase::Detached(_) => "",
    };
    let done = match (commit, worktree) {
        (Some(commit), _) => {
            let script = r#"git cat-file -e "$1^{commit}" || exit 3
[ -z "$2" ] && exit 0
b=$(git rev-parse -q --verify "refs/heads/$2^{commit}") || exit 0
[ "$b" = "$1" ] || exit 3"#;
            run(host, path, &["sh", "-c", script, "sh", commit, branch])
        }
        (None, WorktreeBase::Detached(r)) => {
            let wanted = format!("{r}^{{commit}}");
            run(host, path, &["git", "rev-parse", "-q", "--verify", &wanted])
        }
        (None, WorktreeBase::Branch { .. }) => {
            run(host, path, &["git", "rev-parse", "-q", "--verify", "HEAD"])
        }
    };
    done.is_ok_and(|d| d.exit_code == Some(0))
}

fn pinned(worktree: &WorktreeBase, commit: Option<&str>) -> Value {
    match worktree {
        WorktreeBase::Branch { name, from } => match commit.or(from.as_deref()) {
            Some(from) => json!({ "branch": name, "from": from }),
            None => json!({ "branch": name }),
        },
        WorktreeBase::Detached(r) => json!({ "detached": commit.unwrap_or(r) }),
    }
}

/// Whether this caller may start in `path` on `host` with no new question to the owner.
fn allowed(db: &Database, cfg: &HqConfig, host: &Host, path: &str, args: &Value) -> bool {
    let bound = CwdBound::of(args);
    let unbounded = match bound {
        CwdBound::Any => true,
        CwdBound::Handoff => cfg.agent_host.handoff_cwd_allow.is_empty(),
        CwdBound::Connector => false,
    };
    if unbounded || autonomy::trusted_start(&cfg.agent_host, Path::new(path)) {
        return true;
    }
    let mut folders = if bound == CwdBound::Connector {
        let root = host.workspace().ok();
        let root = root.as_ref().and_then(|w| w["root"].as_str());
        super::connector_folders(&cfg.agent_host, root)
    } else {
        cfg.agent_host.clone()
    };
    let requester =
        super::connector_label(args).unwrap_or(super::folder_request::HANDOFF_REQUESTER);
    if let Ok(grants) =
        super::folder_request::granted_folders(db, host.name(), requester, Some(path))
    {
        folders.handoff_cwd_allow.extend(grants);
    }
    super::require_cwd_in(Some(path), &folders, bound).is_ok()
}

/// Sets each candidate's `holds` for `cwd` and returns how the start changes on the ones that
/// would take it from another computer's copy.
pub(super) fn look(
    db: &Arc<Database>,
    cfg: &HqConfig,
    hosts: &[Host],
    candidates: &mut [Candidate],
    cwd: &str,
    args: &Value,
    sealed: bool,
) -> HashMap<String, Move> {
    let mut moves = HashMap::new();
    // Only computers that could take the work are asked: a silent one would hold up the start.
    let can_ask = |c: &Candidate| {
        c.seen != Seen::Silent
            && matches!(c.lane, LaneFit::Usable)
            && !(sealed && c.facts.as_ref().and_then(|f| f.sandbox) == Some(false))
    };
    let as_written: Vec<Option<bool>> = candidates
        .iter()
        .zip(hosts)
        .map(|(c, h)| can_ask(c).then(|| exists(&**h, cwd)).flatten())
        .collect();
    // The computer the folder was named from: the usual one when both have that path.
    let source = (0..candidates.len())
        .filter(|&i| as_written[i] == Some(true))
        .max_by_key(|&i| candidates[i].is_default);
    let worktree = checkout::parse_worktree(args).ok().flatten();
    let commit = source
        .zip(worktree.as_ref())
        .and_then(|(i, w)| start_commit(&*hosts[i], cwd, w));
    for (i, (c, host)) in candidates.iter_mut().zip(hosts).enumerate() {
        if source == Some(i) {
            c.holds = Holds::Yes;
            continue;
        }
        let path = match as_written[i] {
            None => continue,
            Some(true) => cwd.to_string(),
            Some(false) => {
                let there = under_home(cwd)
                    .zip(host.realpaths(&[]))
                    .map(|(rel, real)| format!("{}/{rel}", real.home.trim_end_matches('/')));
                match there.filter(|p| p != cwd && exists(&**host, p) == Some(true)) {
                    Some(p) => p,
                    None => {
                        c.holds = Holds::No;
                        continue;
                    }
                }
            }
        };
        let Some(worktree) = &worktree else {
            c.holds = Holds::NeedsWorktree;
            continue;
        };
        // A source that could not say which commit it is at leaves nothing to compare against.
        let comparable = source.is_none() || commit.is_some();
        c.holds = if !comparable || !copy_will_do(&**host, &path, worktree, commit.as_deref()) {
            Holds::Behind
        } else if !allowed(db, cfg, host, &path, args) {
            Holds::NotAllowed
        } else {
            moves.insert(
                c.name.clone(),
                Move {
                    cwd: path,
                    worktree: Some(pinned(worktree, commit.as_deref())),
                },
            );
            Holds::Yes
        };
    }
    moves
}

#[cfg(test)]
#[path = "placement_folder_tests.rs"]
mod tests;
