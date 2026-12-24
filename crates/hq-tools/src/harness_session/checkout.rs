//! Where a coding session writes: its own git worktree, or the paths it owns in a folder it
//! shares (docs/plans/remote-driven-teams.md, phase 4). Two agents editing one working tree
//! overwrite each other, and one running `git stash` takes the other's changes with it, so
//! a second writer in a folder is refused unless the paths the two own do not overlap.
//! A worktree gives each its own tree on its own branch; a reviewer gets the commit it
//! reviews, detached. The host makes and removes worktrees; HQ records them here.

use super::*;
use crate::agent_host::{GitHead, WorktreeBase, WorktreeInfo};
use hq_db::session_checkouts::{self as checkouts, NewCheckout};
use hq_tool_api::util::arg_str_list;

/// Most paths one session may own.
const MAX_OWNS: usize = 50;

/// What the caller asked for in `worktree`.
pub fn parse_worktree(args: &Value) -> Result<Option<WorktreeBase>> {
    let Some(v) = args.get("worktree").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let field = |k: &str| v.get(k).and_then(Value::as_str).map(str::trim);
    let from = field("from").filter(|f| !f.is_empty());
    match (field("branch"), field("detached")) {
        (Some(b), None) if !b.is_empty() => Ok(Some(WorktreeBase::Branch {
            name: b.to_string(),
            from: from.map(str::to_string),
        })),
        (None, Some(r)) if !r.is_empty() => {
            if from.is_some() {
                bail!("from goes with branch; a detached checkout is already at its commit");
            }
            Ok(Some(WorktreeBase::Detached(r.to_string())))
        }
        _ => bail!(
            "worktree takes {{\"branch\": \"<name>\", \"from\": \"<ref>\"}} for a writer (from is optional) or {{\"detached\": \"<commit or ref>\"}} for a reviewer"
        ),
    }
}

/// `owns`: paths relative to the session's folder, without `..`. Trailing slashes and a
/// leading `./` are dropped, so `src/`, `./src` and `src` are one path.
pub fn parse_owns(args: &Value) -> Result<Vec<String>> {
    let raw = arg_str_list(args, "owns");
    if raw.len() > MAX_OWNS {
        bail!("owns takes at most {MAX_OWNS} paths");
    }
    let mut out = Vec::new();
    for p in raw {
        let clean = p
            .trim()
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_string();
        if clean.is_empty() || clean == "." {
            bail!(
                "owns paths are folders or files inside the session's folder, not the folder itself"
            );
        }
        if Path::new(&clean).is_absolute() || clean.split('/').any(|c| c == "..") {
            bail!("owns path '{p}' must be relative to the session's folder, without '..'");
        }
        if !out.contains(&clean) {
            out.push(clean);
        }
    }
    Ok(out)
}

/// Whether two writers' paths meet. No paths means the whole folder.
pub fn overlap(a: &[String], b: &[String]) -> bool {
    if a.is_empty() || b.is_empty() {
        return true;
    }
    let within = |x: &str, y: &str| x == y || x.starts_with(&format!("{y}/"));
    a.iter()
        .any(|x| b.iter().any(|y| within(x, y) || within(y, x)))
}

/// Refuses a writer whose paths overlap another running writer's in the same folder. Its own
/// parent is not counted: a session that delegated work in its folder waits on it. Nor is a
/// session still marked running that the host no longer has. Blocking: it may ask the host.
pub(super) fn check_writers(
    db: &Arc<Database>,
    host: &Host,
    folder: &str,
    parent: Option<&str>,
    owns: &[String],
) -> Result<()> {
    check_not_parents(db, parent, owns)?;
    let (h, f) = (host.name().to_string(), folder.to_string());
    let writers = db.with_conn(move |c| checkouts::writers_in(c, &h, &f))?;
    let mut listed: Option<std::result::Result<Vec<AgentInfo>, _>> = None;
    for w in writers {
        if parent == Some(w.session_id.as_str()) || !overlap(&w.owns, owns) {
            continue;
        }
        // Gone from its host, as the supervisor reads it, the session is about to be marked
        // exited. A host that cannot say counts it as there.
        let agents = listed.get_or_insert_with(|| host.agents());
        let mut start = "Start this one";
        if let Ok(agents) = agents {
            let there = agents
                .iter()
                .find(|a| a.name.as_deref() == Some(w.agent_name.as_str()) && !a.exited);
            let Some(there) = there else { continue };
            if there.status == AgentStatus::Done {
                start = "It has finished its turn: give it this work with harness_session_send, or read its result and end it with harness_session_stop. To keep both, start this one";
            }
        }
        let theirs = if w.owns.is_empty() {
            "the whole folder".to_string()
        } else {
            w.owns.join(", ")
        };
        bail!(
            "session {} ('{}') already writes in {folder} ({theirs}). Two agents in one working tree overwrite each other. {start} in its own worktree with worktree: {{\"branch\": \"<new branch>\"}} (a reviewer: {{\"detached\": \"<commit>\"}}), or give both sessions owns paths that do not overlap.",
            w.session_id,
            if w.label.is_empty() {
                "unlabelled"
            } else {
                &w.label
            },
        );
    }
    Ok(())
}

/// A worker's paths are its own while it runs, so they cannot be paths its delegator owns: the
/// delegator would be writing inside a worker's `owns`. The delegator's own paths are the ones it
/// was started with. A delegator that holds the whole folder (no `owns`) is not refused: it hands
/// the worker's paths over by this very start, and is told so (`flag_held`).
fn check_not_parents(db: &Arc<Database>, parent: Option<&str>, owns: &[String]) -> Result<()> {
    let Some(parent) = parent else {
        return Ok(());
    };
    if owns.is_empty() {
        return Ok(());
    }
    let id = parent.to_string();
    let theirs = db
        .with_conn(move |c| checkouts::get(c, &id))
        .ok()
        .flatten()
        .filter(|c| c.worktree.is_none())
        .map(|c| c.owns)
        .unwrap_or_default();
    if theirs.is_empty() || !overlap(&theirs, owns) {
        return Ok(());
    }
    bail!(
        "you own {} in this folder, and the worker's owns ({}) meet it. A worker's paths are its own while it runs and you may not write inside them. Give the worker paths you do not own, or start it in a worktree of its own.",
        theirs.join(", "),
        owns.join(", "),
    );
}

/// The paths the running workers `parent` started hold in the folder they share with it.
pub fn held_by_workers(db: &Arc<Database>, parent: &str) -> Vec<super::turn_changes::Held> {
    let id = parent.to_string();
    db.with_conn(move |c| checkouts::held_by_children(c, &id))
        .map(|held| held.into_iter().map(Into::into).collect())
        .unwrap_or_default()
}

/// What a caller is told about a session's worktree.
pub(super) fn describe(w: &WorktreeInfo, base: &WorktreeBase) -> Value {
    let mut v = json!({ "path": w.path, "repo": w.repo, "head": w.head, "created": w.created });
    match base {
        WorktreeBase::Branch { name, from } => {
            v["branch"] = json!(name);
            if let Some(from) = from {
                v["from"] = json!(from);
            }
        }
        WorktreeBase::Detached(r) => v["detached"] = json!(r),
    }
    if !w.copied.is_empty() {
        v["copied"] = json!(w.copied);
    }
    if !w.not_copied.is_empty() {
        v["not_copied"] = json!(w.not_copied);
    }
    v
}

/// Records where a session that just started writes, and the commit it started at.
pub(super) fn record(
    db: &Arc<Database>,
    session_id: &str,
    folder: &str,
    worktree: Option<(&WorktreeInfo, &WorktreeBase)>,
    owns: &[String],
    head: Option<&str>,
) {
    let (branch, detached) = match worktree.map(|(_, b)| b) {
        Some(WorktreeBase::Branch { name, .. }) => (Some(name.as_str()), None),
        Some(WorktreeBase::Detached(r)) => (None, Some(r.as_str())),
        None => (None, None),
    };
    let info = worktree.map(|(i, _)| i);
    let recorded = db.with_conn(|c| {
        checkouts::record(
            c,
            &NewCheckout {
                session_id,
                folder,
                worktree: info.map(|i| i.path.as_str()),
                repo: info.map(|i| i.repo.as_str()),
                branch,
                detached,
                owns,
                head: head.filter(|h| !h.is_empty()),
            },
        )
    });
    if let Err(e) = recorded {
        tracing::warn!(session = session_id, error = %e, "where the session writes was not recorded");
    }
}

/// Removes a stopped or exited session's worktree when it has nothing uncommitted and no finished
/// file git ignores. The branch keeps every commit. Returns what to tell the caller, if it had a worktree.
pub fn release(db: &Arc<Database>, host: &Host, session_id: &str) -> Option<Value> {
    super::owns_claim::withdraw(db, session_id);
    let id = session_id.to_string();
    let checkout = db
        .with_conn(move |c| checkouts::get(c, &id))
        .ok()
        .flatten()?;
    let path = checkout.worktree.clone()?;
    if checkout.removed_at.is_some() {
        return None;
    }
    match host.worktree_remove(&path) {
        Ok(r) if r.removed => {
            let id = session_id.to_string();
            let _ = db.with_conn(move |c| checkouts::mark_removed(c, &id));
            Some(json!({ "removed": path, "branch": checkout.branch }))
        }
        Ok(r) if !r.ignored.is_empty() => Some(json!({
            "kept": path,
            "ignored": r.ignored,
            "note": "it has files git ignores, so they are on no branch and it was kept; copy what is wanted out of it, then remove it with `git worktree remove`",
        })),
        Ok(_) => Some(json!({
            "kept": path,
            "note": "it has changes nobody committed, so it was kept; commit or discard them there, then remove it with `git worktree remove`",
        })),
        Err(e) => {
            tracing::warn!(session = session_id, error = %e, "worktree not removed");
            Some(json!({ "kept": path, "note": format!("could not remove it: {e}") }))
        }
    }
}

/// The worktree a resumed session starts in again: made anew on its branch (or commit) when it
/// was removed at the stop, found as it was otherwise. `None` for a session without one.
pub(super) fn reopen(db: &Arc<Database>, host: &Host, session_id: &str) -> Result<Option<String>> {
    let id = session_id.to_string();
    let Some(checkout) = db.with_conn(move |c| checkouts::get(c, &id))? else {
        return Ok(None);
    };
    let (Some(_), Some(repo)) = (&checkout.worktree, &checkout.repo) else {
        return Ok(None);
    };
    let base = match (&checkout.branch, &checkout.detached) {
        (Some(b), _) => WorktreeBase::Branch {
            name: b.clone(),
            from: None,
        },
        (None, Some(r)) => {
            WorktreeBase::Detached(checkout.last_head.clone().unwrap_or_else(|| r.clone()))
        }
        (None, None) => return Ok(None),
    };
    let info = host.worktree_add(repo, session_id, &base)?;
    record(
        db,
        session_id,
        &checkout.folder,
        Some((&info, &base)),
        &checkout.owns,
        checkout.last_head.as_deref().or(Some(info.head.as_str())),
    );
    Ok(Some(info.path))
}

/// Whether HQ keeps track of where `session_id` writes (a session started before this existed,
/// or not a coding session, has no record).
pub fn tracked(db: &Arc<Database>, session_id: &str) -> bool {
    let id = session_id.to_string();
    db.with_conn(move |c| checkouts::get(c, &id))
        .ok()
        .flatten()
        .is_some()
}

/// How far back a repeated commit is looked for.
const EVENTS_SCANNED: usize = 500;

/// Notes the commit a session's folder is at after a finished turn. True when it is a commit
/// the session made since the last one noted: it is recorded as a `commit` event once.
pub fn note_commit(db: &Arc<Database>, session_id: &str, head: &GitHead) -> bool {
    let (id, sha) = (session_id.to_string(), head.sha.clone());
    let Ok(Some(before)) = db.with_conn(move |c| checkouts::note_head(c, &id, &sha)) else {
        return false;
    };
    // The first commit seen is where the session started, not something it made.
    if before.is_none() {
        return false;
    }
    record_commit(db, session_id, head);
    true
}

/// Logs `head` as the session's own commit when it moved past where the session started, without
/// marking it noted, so the finished turn still names it. For a report made before that turn.
pub fn log_commit(db: &Arc<Database>, session_id: &str, head: &GitHead) {
    let id = session_id.to_string();
    let start = db
        .with_conn(move |c| checkouts::get(c, &id))
        .ok()
        .flatten()
        .and_then(|c| c.start_head);
    if start.is_some_and(|s| s != head.sha) {
        record_commit(db, session_id, head);
    }
}

/// One `commit` event per sha.
fn record_commit(db: &Arc<Database>, session_id: &str, head: &GitHead) {
    let detail =
        json!({ "sha": head.sha, "subject": head.subject, "branch": head.branch }).to_string();
    let _ = db.with_conn(|c| {
        let logged = registry::list_events(c, session_id, EVENTS_SCANNED)?
            .iter()
            .any(|e| {
                e.kind == "commit" && e.detail.as_deref().is_some_and(|d| d.contains(&head.sha))
            });
        if !logged {
            registry::record_event(c, session_id, "commit", "supervisor", Some(&detail))?;
        }
        Ok(())
    });
}

/// "committed 1a2b3c4 (subject) on branch b": how a commit is named to whoever watches.
pub fn commit_line(head: &GitHead) -> String {
    let short: String = head.sha.chars().take(12).collect();
    match &head.branch {
        Some(b) => format!("committed {short} \"{}\" on branch {b}", head.subject),
        None => format!("committed {short} \"{}\"", head.subject),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_logged_at_the_report_is_still_named_by_the_turn_and_counted_once() {
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: "hs-w",
                    harness: "codex",
                    label: "w",
                    cwd: "/w",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "local",
                        agent_name: "hs-w",
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
        record(&db, "hs-w", "/w", None, &[], Some("aaa"));
        let head = |sha: &str| GitHead {
            sha: sha.into(),
            subject: "work".into(),
            branch: None,
        };
        let commits = || {
            db.with_conn(|c| registry::list_events(c, "hs-w", EVENTS_SCANNED))
                .unwrap()
                .iter()
                .filter(|e| e.kind == "commit")
                .count()
        };
        log_commit(&db, "hs-w", &head("aaa"));
        assert_eq!(commits(), 0, "the commit it started at is not its own");
        log_commit(&db, "hs-w", &head("bbb"));
        assert!(note_commit(&db, "hs-w", &head("bbb")));
        assert_eq!(commits(), 1);
    }
}
