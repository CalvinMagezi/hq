//! A sandbox grant belongs to the session that asked for it. A helper that asked for access and
//! was approved is restarted by HQ (resumed, same conversation) to carry it, so stopping that
//! helper or starting another one on its task throws the access away: the replacement hits the
//! same wall and asks again. This is where HQ says so, in words naming the session, before that
//! happens. It widens nothing and changes no grant.

use anyhow::{Result, bail};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use hq_db::sandbox_grants as store;

/// Sessions of a task that could still be resumed, and what each holds.
struct Holder {
    id: String,
    label: String,
    pending: usize,
    approved: usize,
}

fn describe(h: &Holder) -> String {
    let name = if h.label.is_empty() {
        h.id.clone()
    } else {
        format!("{} ({})", h.label, h.id)
    };
    let mut parts = Vec::new();
    if h.pending > 0 {
        parts.push(format!("{} waiting for the owner", h.pending));
    }
    if h.approved > 0 {
        parts.push(format!("{} approved", h.approved));
    }
    format!("{name}: {}", parts.join(", "))
}

fn counts(db: &Database, row: &registry::HarnessSessionRow, now: i64) -> Option<Holder> {
    let held = store::held_by_session(db, &row.id, now).ok()?;
    if held.is_empty() {
        return None;
    }
    let pending = held.iter().filter(|g| g.state == store::PENDING).count();
    Some(Holder {
        id: row.id.clone(),
        label: row.label.clone(),
        pending,
        approved: held.len() - pending,
    })
}

/// The task's sessions that hold sandbox access: running ones, and stopped ones, which resume
/// with it. Exited and orphaned sessions are gone, and their access with them.
fn holders(db: &Database, task: &str, now: i64) -> Vec<Holder> {
    let rows = db
        .with_conn(|c| registry::list_for_mission(c, task))
        .unwrap_or_default();
    rows.iter()
        .filter(|r| r.status == registry::STATUS_RUNNING || r.status == registry::STATUS_STOPPED)
        .filter_map(|r| counts(db, r, now))
        .collect()
}

/// Refuses a new session on a task whose existing session holds sandbox access, and names it.
/// `task` is the resolved task id the new session would work on.
pub(super) fn check_spawn(db: &Database, task: &str, now: i64) -> Result<()> {
    let held = holders(db, task, now);
    if held.is_empty() {
        return Ok(());
    }
    let list = held.iter().map(describe).collect::<Vec<_>>().join("; ");
    bail!(
        "not started: a session already on this task holds sandbox access that applies to it alone ({list}). \
A new session would start without that access, hit the same wall and ask again. \
HQ restarts the session itself once the access is approved and it is idle, so wait for it (harness_session_status, harness_session_wait). \
If it is stopped, bring it back with harness_session_resume; do not replace it. \
If the owner declined the access, or you really mean to start over, revoke it first with `hq grants revoke` and then spawn again."
    )
}

/// What a lead is told when a session reports it is blocked and holds sandbox access, appended to
/// the note on the task. `None` when it holds none.
pub(super) fn blocked_addendum(db: &Database, session: &str, now: i64) -> Option<String> {
    let row = db.with_conn(|c| registry::get(c, session)).ok().flatten()?;
    let h = counts(db, &row, now)?;
    Some(format!(
        " Sandbox access is held by this session ({}). Do not stop it or start another session on this task: access applies to the session that asked, and HQ restarts this same session to apply it once it is approved and idle. Wait; a replacement would hit the same wall.",
        describe(&h)
    ))
}

/// A warning for the result of stopping a session that holds sandbox access.
pub(super) fn stop_note(db: &Database, session: &str, now: i64) -> Option<String> {
    let row = db.with_conn(|c| registry::get(c, session)).ok().flatten()?;
    let h = counts(db, &row, now)?;
    Some(format!(
        "This session holds sandbox access ({}). It stays with the session: continue the work with harness_session_resume on {}, not a new spawn, which would start without it.",
        describe(&h),
        row.id
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::grants::SandboxDelta;
    use hq_db::harness_sessions_registry::{NewSession, Placement};

    fn session(db: &Database, id: &str, task: &str) {
        db.with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id,
                    harness: "claude-code",
                    label: "helper",
                    cwd: "/repo",
                    mission_id: Some(task),
                    placement: Placement {
                        host: "local",
                        agent_name: id,
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
    }

    fn grant(db: &Database, session: &str, state: &str) {
        let delta = SandboxDelta::default();
        store::file(
            db,
            &store::NewGrant {
                session_id: session,
                task_id: Some("t1"),
                host: "local",
                repo: "/repo",
                capability: "egress",
                resource: "registry.example.com",
                delta: &delta,
                state,
                decided_by: store::BY_OWNER,
                helper_reason: "install",
                decision_note: "",
                expires_at: Some(10_000),
            },
            100,
        )
        .unwrap();
    }

    #[test]
    fn a_new_session_is_refused_while_the_tasks_session_holds_access() {
        for state in [store::PENDING, store::ACTIVE] {
            let db = Database::open_memory().unwrap();
            session(&db, "hs-1", "t1");
            grant(&db, "hs-1", state);
            let err = check_spawn(&db, "t1", 200).unwrap_err().to_string();
            assert!(err.contains("hs-1"), "{err}");
            assert!(err.contains("harness_session_resume"), "{err}");
            // Another task is unaffected.
            check_spawn(&db, "t2", 200).unwrap();
        }
    }

    #[test]
    fn nothing_is_refused_without_a_live_grant_or_a_live_session() {
        let db = Database::open_memory().unwrap();
        session(&db, "hs-1", "t1");
        check_spawn(&db, "t1", 200).unwrap();
        grant(&db, "hs-1", store::ACTIVE);
        // Expired grant: nothing left to lose.
        check_spawn(&db, "t1", 20_000).unwrap();
        // The session is gone: so is its access.
        db.with_conn(|c| registry::set_status(c, "hs-1", registry::STATUS_EXITED))
            .unwrap();
        check_spawn(&db, "t1", 200).unwrap();
    }

    #[test]
    fn a_stopped_session_still_holds_its_access_and_resumes_with_it() {
        let db = Database::open_memory().unwrap();
        session(&db, "hs-1", "t1");
        grant(&db, "hs-1", store::ACTIVE);
        db.with_conn(|c| registry::set_status(c, "hs-1", registry::STATUS_STOPPED))
            .unwrap();
        assert!(check_spawn(&db, "t1", 200).is_err());
        assert!(stop_note(&db, "hs-1", 200).unwrap().contains("resume"));
    }

    #[test]
    fn the_blocked_note_tells_the_lead_not_to_replace_the_session() {
        let db = Database::open_memory().unwrap();
        session(&db, "hs-1", "t1");
        assert!(blocked_addendum(&db, "hs-1", 200).is_none());
        grant(&db, "hs-1", store::PENDING);
        let text = blocked_addendum(&db, "hs-1", 200).unwrap();
        assert!(text.contains("Do not stop it or start another"), "{text}");
        assert!(text.contains("1 waiting for the owner"), "{text}");
    }
}
