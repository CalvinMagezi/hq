//! The advisory claim a worker's `owns` writes into its space (`hq_host::space_claims`).
//!
//! A worker started in its delegator's folder with `owns` writes only those paths. Declaring them
//! as a claim lets every other pane in the repository see the area is taken: the pre-edit hook of
//! `hq space` warns a session about to edit a claimed path, the delegator included. It is advice
//! and nothing is locked, so the hard rules stay where they were: `checkout::check_writers`
//! refuses overlapping writers at the start. A claim is written on the machine HQ runs on, in
//! the folder the desktop app's space notes live in; a hub that is not that machine leaves none
//! (docs/techdebt/owns-claim-same-machine.md).

use super::*;
use hq_host::{presence, space_claims};

/// How long a claim lives: a worker's whole run, not the half hour of a claim made by hand. It is
/// withdrawn when the worker ends, and this bounds one left by a crash.
const WORKER_CLAIM_SECS: i64 = 8 * 60 * 60;
/// Longest label kept, in characters.
const LABEL_CHARS: usize = 80;

/// Where claims are kept and the key of the repository `folder` is in. `None` outside a git
/// repository, or when the folder is not on this machine.
fn key_of(folder: &str) -> Option<String> {
    let repo = presence::repo_key(Path::new(folder))?;
    Some(presence::repo_hash(&repo))
}

/// Declares the paths session `session_id` owns in its folder, when it writes there with `owns`.
/// Blocking: it runs `git`. Best effort: a claim that cannot be written leaves the hard rules
/// in place and is only logged.
pub fn declare(db: &Arc<Database>, session_id: &str) {
    declare_in(db, session_id, &hq_core::presence::space_notes_dir());
}

fn declare_in(db: &Arc<Database>, session_id: &str, dir: &Path) {
    let id = session_id.to_string();
    let found = db.with_conn(move |c| {
        let row = registry::get(c, &id)?;
        let checkout = hq_db::session_checkouts::get(c, &id)?;
        Ok(row.zip(checkout))
    });
    let Ok(Some((row, checkout))) = found else {
        return;
    };
    if checkout.owns.is_empty() || checkout.worktree.is_some() {
        return;
    }
    let Some(key) = key_of(&row.cwd) else {
        return;
    };
    let now = chrono::Utc::now().timestamp();
    let label: String = presence::plain(&format!("owned by worker {} ({})", row.id, row.label))
        .chars()
        .take(LABEL_CHARS)
        .collect();
    let claim = space_claims::Claim {
        pane: row.agent_name.clone(),
        agent: row.harness.clone(),
        paths: checkout.owns,
        label,
        at: now,
        expires: now + WORKER_CLAIM_SECS,
    };
    if let Err(e) = space_claims::record_claim(dir, &key, claim, Some(Path::new(&row.cwd)), now) {
        tracing::debug!(session = session_id, error = %e, "owns: the claim was not written");
    }
}

/// Takes back the claim of a session that ended. Blocking, best effort.
pub fn withdraw(db: &Arc<Database>, session_id: &str) {
    withdraw_in(db, session_id, &hq_core::presence::space_notes_dir());
}

fn withdraw_in(db: &Arc<Database>, session_id: &str, dir: &Path) {
    let id = session_id.to_string();
    let Ok(Some(row)) = db.with_conn(move |c| registry::get(c, &id)) else {
        return;
    };
    let Some(key) = key_of(&row.cwd) else {
        return;
    };
    let now = chrono::Utc::now().timestamp();
    let _ = space_claims::remove_claim(dir, &key, &row.agent_name, now);
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::session_checkouts::{self as checkouts, NewCheckout};

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    fn worker(db: &Arc<Database>, folder: &Path, owns: &[&str], worktree: Option<&str>) -> String {
        let id = "hs-worker";
        let owns: Vec<String> = owns.iter().map(|s| s.to_string()).collect();
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id,
                    harness: "claude-code",
                    label: "auth worker",
                    cwd: folder.to_str().unwrap(),
                    mission_id: None,
                    placement: registry::Placement {
                        host: "native",
                        agent_name: "hs-worker-pane",
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: Some("code"),
                },
            )?;
            checkouts::record(
                c,
                &NewCheckout {
                    session_id: id,
                    folder: folder.to_str().unwrap(),
                    worktree,
                    repo: None,
                    branch: None,
                    detached: None,
                    owns: &owns,
                    head: None,
                },
            )
        })
        .unwrap();
        id.to_string()
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        std::fs::create_dir_all(dir.path().join("src/auth")).unwrap();
        dir
    }

    #[test]
    fn a_workers_owned_paths_become_a_claim_that_ends_with_it() {
        let notes = tempfile::tempdir().unwrap();
        let repo = repo();
        let db = Arc::new(Database::open_memory().unwrap());
        let id = worker(&db, repo.path(), &["src/auth"], None);
        declare_in(&db, &id, notes.path());
        let key = presence::repo_hash(&presence::repo_key(repo.path()).unwrap());
        let now = chrono::Utc::now().timestamp();
        let live = space_claims::read_live(notes.path(), &key, now);
        assert_eq!(live.len(), 1, "{live:?}");
        assert_eq!(live[0].pane, "hs-worker-pane");
        assert_eq!(live[0].paths, ["src/auth"]);
        assert!(live[0].label.contains("hs-worker"));
        // Anyone else about to edit a file under it is told whose it is.
        let other = space_claims::claimed_by_other(
            notes.path(),
            &key,
            Some("lead-pane"),
            "src/auth/login.rs",
            now,
        );
        assert!(other.is_some());
        withdraw_in(&db, &id, notes.path());
        assert!(space_claims::read_live(notes.path(), &key, now).is_empty());
    }

    #[test]
    fn a_worker_with_a_tree_of_its_own_or_no_paths_claims_nothing() {
        let notes = tempfile::tempdir().unwrap();
        let repo = repo();
        let key = presence::repo_hash(&presence::repo_key(repo.path()).unwrap());
        for (owns, tree) in [
            (vec!["src"], Some("/h/HQ/worktrees/app/hs-worker")),
            (vec![], None),
        ] {
            let db = Arc::new(Database::open_memory().unwrap());
            let id = worker(&db, repo.path(), &owns, tree);
            declare_in(&db, &id, notes.path());
            let now = chrono::Utc::now().timestamp();
            assert!(space_claims::read_live(notes.path(), &key, now).is_empty());
        }
    }

    #[test]
    fn a_folder_outside_any_repository_is_left_alone() {
        let notes = tempfile::tempdir().unwrap();
        let plain = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open_memory().unwrap());
        let id = worker(&db, plain.path(), &["src"], None);
        declare_in(&db, &id, notes.path());
        assert_eq!(std::fs::read_dir(notes.path()).unwrap().count(), 0);
    }
}
