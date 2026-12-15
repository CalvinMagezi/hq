//! `local_build_needed`: an `hq-edge` session that cannot go on because the work needs a build
//! only the owner's computer can run (a native toolchain, a device, a license, a long cache).
//!
//! The coder (or any step) says so by failing with a reason that starts `local_build_needed:`
//! ([`reason`]); the machine leaves the session `blocked` with that reason, the branch pushed.
//! [`escalate`] then looks for a paired computer that answers and has a coding lane that can take
//! work, and if there is one hands the work to it through Slice 3's handover engine
//! (`edge -> laptop`, same branch and pull request). If none answers, the task is parked as
//! waiting for a computer to reconnect, with nothing lost: the branch, the packet and the pull
//! request stay where they are. [`promote_waiting`] is the reconnect hook: the supervisor sweep
//! calls it, so a computer that comes back picks up what was parked. The decision is code over the
//! hosts and lanes; no model takes part.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use serde_json::Value;
use std::sync::Arc;

/// The word a blocked reason starts with.
pub const LOCAL_BUILD_NEEDED: &str = "local_build_needed";
/// What the task waits on while no computer answers (the same words a lost computer uses).
pub const WAITING_ON: &str = "laptop reconnect";

/// The blocked reason for a session that needs the owner's computer.
pub fn reason(why: &str) -> String {
    format!("{LOCAL_BUILD_NEEDED}: {}", why.trim())
}

/// Whether a blocked reason is the escalation flag.
pub fn is_flag(blocked_reason: Option<&str>) -> bool {
    blocked_reason.is_some_and(|r| r.starts_with(LOCAL_BUILD_NEEDED))
}

/// Whether session `id` is an `hq-edge` session stopped on the flag.
pub fn is_flagged_session(db: &Arc<Database>, id: &str) -> bool {
    let id = id.to_string();
    db.with_conn(move |c| hq_db::edge_sessions::get(c, &id))
        .ok()
        .flatten()
        .is_some_and(|e| e.phase == "blocked" && is_flag(e.blocked_reason.as_deref()))
}

/// What escalation needs from the outside.
#[async_trait]
pub trait Escalator: Send + Sync {
    /// A paired computer that answers right now and has a coding lane that can take work.
    async fn reachable_host(&self) -> Option<String>;
    /// Hands session `session_id`'s work to that computer; the engine's JSON reply.
    async fn promote(&self, session_id: &str, host: &str) -> Result<Value>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Moved to a helper on `host` as session `to_session`.
    Promoted { host: String, to_session: String },
    /// Parked until a computer answers. `fresh` is false when it was already parked.
    Waiting { why: String, fresh: bool },
    /// Not flagged, or already handed over.
    Nothing,
}

fn task_of(db: &Arc<Database>, session_id: &str) -> Option<String> {
    let id = session_id.to_string();
    db.with_conn(move |c| hq_db::edge_sessions::get(c, &id))
        .ok()
        .flatten()
        .and_then(|e| e.task_id)
}

fn park(db: &Arc<Database>, session_id: &str, why: &str) -> Outcome {
    let Some(task) = task_of(db, session_id) else {
        return Outcome::Waiting {
            why: why.into(),
            fresh: false,
        };
    };
    let t = task.clone();
    let already = db
        .with_conn(move |c| hq_db::tasks::get_task(c, &t))
        .ok()
        .flatten()
        .is_some_and(|t| t.waiting_on.as_deref() == Some(WAITING_ON));
    if !already {
        let t = task.clone();
        let (w, text) = (WAITING_ON.to_string(), reason(why));
        let _ = db.with_conn(move |c| {
            let ctx = hq_db::tasks::WriteCtx {
                actor: Some("hq-handover"),
                ..Default::default()
            };
            hq_db::tasks::update_task_as(
                c,
                &t,
                &hq_db::tasks::TaskPatch {
                    status: Some("blocked".into()),
                    blocked_reason: Some(Some(text)),
                    waiting_on: Some(Some(w)),
                    ..Default::default()
                },
                None,
                &ctx,
            )
            .map(|_| ())
        });
        let line = format!(
            "HQ paused this work: it needs a build only your computer can run, and no computer is reachable ({why}). The branch and pull request stay as they are; HQ moves it to your computer when one comes back."
        );
        let _ = db.with_conn(move |c| {
            hq_db::tasks::add_comment(c, &task, "harness-session", &line, None)
        });
    }
    Outcome::Waiting {
        why: why.into(),
        fresh: !already,
    }
}

/// Acts on one flagged session: hand it to a reachable computer, or park it.
pub async fn escalate(
    db: &Arc<Database>,
    session_id: &str,
    esc: &dyn Escalator,
) -> Result<Outcome> {
    if !is_flagged_session(db, session_id) {
        return Ok(Outcome::Nothing);
    }
    let Some(host) = esc.reachable_host().await else {
        return Ok(park(db, session_id, "no paired computer answers"));
    };
    let reply = match esc.promote(session_id, &host).await {
        Ok(r) => r,
        // The computer answered but the move failed (no seat, publish refused): nothing was
        // stopped before the failure that matters, so park and try again next sweep.
        Err(e) => {
            return Ok(park(
                db,
                session_id,
                &format!("the move to {host} failed: {e:#}"),
            ));
        }
    };
    match reply["handover"].as_str() {
        Some("moved") => Ok(Outcome::Promoted {
            host,
            to_session: reply["to_session"].as_str().unwrap_or_default().to_string(),
        }),
        _ => {
            let why = reply["why"]
                .as_str()
                .unwrap_or("the handover did not go ahead")
                .to_string();
            Ok(park(db, session_id, &why))
        }
    }
}

/// The reconnect hook: tries every session parked on the flag. Returns what happened to each.
pub async fn promote_waiting(
    db: &Arc<Database>,
    esc: &dyn Escalator,
) -> Result<Vec<(String, Outcome)>> {
    let waiting =
        db.with_conn(|c| hq_db::edge_sessions::blocked_with_reason_prefix(c, LOCAL_BUILD_NEEDED))?;
    let mut done = Vec::new();
    for e in waiting {
        // Skip what a handover already moved: its registry row is stopped by the engine.
        let out = escalate(db, &e.session_id, esc).await?;
        // A parked session that is still parked is not news.
        if !matches!(
            out,
            Outcome::Waiting { fresh: false, .. } | Outcome::Nothing
        ) {
            done.push((e.session_id, out));
        }
    }
    Ok(done)
}

/// The real world: the configured computers, minus HQ's own host, and the handover engine.
pub struct LiveEscalator {
    pub db: Arc<Database>,
}

#[async_trait]
impl Escalator for LiveEscalator {
    async fn reachable_host(&self) -> Option<String> {
        let (db,) = (self.db.clone(),);
        crate::agent_host::blocking(move || {
            let cfg = hq_core::config::HqConfig::load().ok()?;
            let mut hosts = crate::agent_host::all_hosts().ok()?;
            // A computer called `laptop` first, then the rest in configured order.
            hosts.sort_by_key(|h| h.name() != "laptop");
            hosts
                .into_iter()
                .filter(|h| h.name() != hq_core::config::NATIVE_HOST)
                .filter(|h| crate::harness_session::choose_edge::host_up(&**h))
                .find(|h| {
                    crate::harness_session::choose::lanes_for(
                        &db,
                        &cfg,
                        &**h,
                        crate::harness_session::Purpose::Code,
                        None,
                    )
                    .iter()
                    .any(|l| l.unusable.is_none())
                })
                .map(|h| h.name().to_string())
        })
        .await
        .ok()
        .flatten()
    }

    async fn promote(&self, session_id: &str, host: &str) -> Result<Value> {
        let cfg = hq_core::config::HqConfig::load()?;
        let world = crate::harness_session::handover::live::Live {
            db: self.db.clone(),
            cfg,
            host: crate::agent_host::host(Some(host))?,
        };
        crate::harness_session::handover::engine::handover(
            &self.db,
            &world,
            crate::harness_session::handover::engine::Request {
                session_id: session_id.to_string(),
                to: None,
                cause: crate::harness_session::handover::decide::Cause::LaneFailure {
                    kind: LOCAL_BUILD_NEEDED.into(),
                    sig: None,
                },
                repo: None,
                do_not_repeat: vec!["the build needs a computer, not hq-edge".to_string()],
                grace_secs: crate::harness_session::handover::decide::DEFAULT_GRACE_SECS,
                now: chrono::Utc::now().timestamp(),
            },
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::tasks as t;
    use std::sync::Mutex;

    /// A world whose only computer comes and goes.
    struct Fake {
        host: Mutex<Option<String>>,
        moved: Mutex<Vec<(String, String)>>,
    }

    #[async_trait]
    impl Escalator for Fake {
        async fn reachable_host(&self) -> Option<String> {
            self.host.lock().unwrap().clone()
        }
        async fn promote(&self, session_id: &str, host: &str) -> Result<Value> {
            self.moved
                .lock()
                .unwrap()
                .push((session_id.into(), host.into()));
            Ok(serde_json::json!({ "handover": "moved", "to_session": "hs-laptop-1" }))
        }
    }

    fn fake(host: Option<&str>) -> Fake {
        Fake {
            host: Mutex::new(host.map(str::to_string)),
            moved: Mutex::default(),
        }
    }

    /// A task with a blocked edge session flagged `local_build_needed`.
    fn flagged() -> (Arc<Database>, String) {
        let db = Arc::new(Database::open_memory().unwrap());
        let task = db
            .with_conn(|c| {
                let init =
                    crate::task_placement::find_or_create_initiative(c, "personal", None, "Inbox")?;
                let task = t::create_task(
                    c,
                    "tk-es-1",
                    &init.id,
                    &t::NewTask {
                        title: "Ship the app",
                        description: "Repository: example/app",
                        created_by: "test",
                        ..Default::default()
                    },
                )?;
                Ok(task.id)
            })
            .unwrap();
        let t2 = task.clone();
        db.with_conn(move |c| {
            hq_db::harness_sessions_registry::insert(
                c,
                &hq_db::harness_sessions_registry::NewSession {
                    id: "hs-edge",
                    harness: "hq-edge",
                    label: "edge",
                    cwd: "edge-work/hs-edge",
                    mission_id: Some(&t2),
                    placement: hq_db::harness_sessions_registry::Placement {
                        host: "local",
                        agent_name: "hs-edge",
                        workspace_id: "",
                        pane_id: "",
                    },
                    purpose: None,
                },
            )?;
            hq_db::edge_sessions::insert(
                c,
                "hs-edge",
                "example/app",
                "hq/tk-es-1",
                Some(&t2),
                "blocked",
                3,
            )?;
            hq_db::edge_sessions::record_pr(c, "hs-edge", "https://github.com/example/app/pull/3")?;
            hq_db::edge_sessions::set_blocked(c, "hs-edge", &reason("needs the iOS toolchain"))
        })
        .unwrap();
        (db, task)
    }

    #[tokio::test]
    async fn a_reachable_computer_takes_the_work_at_once() {
        let (db, _) = flagged();
        let esc = fake(Some("laptop"));
        let out = escalate(&db, "hs-edge", &esc).await.unwrap();
        assert_eq!(
            out,
            Outcome::Promoted {
                host: "laptop".into(),
                to_session: "hs-laptop-1".into()
            }
        );
        assert_eq!(
            *esc.moved.lock().unwrap(),
            [("hs-edge".into(), "laptop".into())]
        );
    }

    #[tokio::test]
    async fn with_no_computer_the_task_waits_once_and_loses_nothing() {
        let (db, task) = flagged();
        let esc = fake(None);
        let out = escalate(&db, "hs-edge", &esc).await.unwrap();
        assert!(
            matches!(out, Outcome::Waiting { fresh: true, .. }),
            "{out:?}"
        );
        let row = db
            .with_conn(|c| hq_db::tasks::get_task(c, &task))
            .unwrap()
            .unwrap();
        assert_eq!(row.status, "blocked");
        assert_eq!(row.waiting_on.as_deref(), Some(WAITING_ON));
        // The edge session still holds its branch, pull request and flag.
        let e = db
            .with_conn(|c| hq_db::edge_sessions::get(c, "hs-edge"))
            .unwrap()
            .unwrap();
        assert_eq!(e.branch, "hq/tk-es-1");
        assert!(e.pr_url.is_some() && is_flag(e.blocked_reason.as_deref()));
        // A second pass is quiet: no second comment, nothing reported.
        let again = escalate(&db, "hs-edge", &esc).await.unwrap();
        assert!(matches!(again, Outcome::Waiting { fresh: false, .. }));
        assert!(promote_waiting(&db, &esc).await.unwrap().is_empty());
        assert!(esc.moved.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_computer_coming_back_promotes_what_was_parked() {
        let (db, _) = flagged();
        let esc = fake(None);
        // First pass parks it (news once); nothing moved yet.
        let first = promote_waiting(&db, &esc).await.unwrap();
        assert!(
            first
                .iter()
                .all(|(_, o)| matches!(o, Outcome::Waiting { .. }))
        );
        assert!(esc.moved.lock().unwrap().is_empty());
        *esc.host.lock().unwrap() = Some("laptop".into());
        let done = promote_waiting(&db, &esc).await.unwrap();
        assert_eq!(done.len(), 1, "{done:?}");
        assert!(matches!(&done[0].1, Outcome::Promoted { host, .. } if host == "laptop"));
    }

    #[tokio::test]
    async fn an_unflagged_session_is_left_alone() {
        let (db, _) = flagged();
        db.with_conn(|c| hq_db::edge_sessions::set_blocked(c, "hs-edge", "CI still fails"))
            .unwrap();
        let esc = fake(Some("laptop"));
        assert_eq!(
            escalate(&db, "hs-edge", &esc).await.unwrap(),
            Outcome::Nothing
        );
        assert!(promote_waiting(&db, &esc).await.unwrap().is_empty());
    }
}
