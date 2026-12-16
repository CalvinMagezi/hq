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
/// What the task waits on when `local_build_needed` was raised before a branch/PR was published.
pub const WAITING_ON_BRANCH: &str = "published branch";
/// Prefix written onto `edge_sessions.blocked_reason` after a permanent promotion failure so
/// repeated supervisor sweeps do not loop on the same unpromotable session.
pub const PROMOTION_FAILED_PREFIX: &str = "promotion_failed";

/// The blocked reason for a session that needs the owner's computer.
pub fn reason(why: &str) -> String {
    format!("{LOCAL_BUILD_NEEDED}: {}", why.trim())
}

/// Whether a blocked reason is the escalation flag.
pub fn is_flag(blocked_reason: Option<&str>) -> bool {
    blocked_reason.is_some_and(|r| r.starts_with(LOCAL_BUILD_NEEDED))
}

/// Whether session `id` is an `hq-edge` session stopped on the flag and not yet handed over.
pub fn is_flagged_session(db: &Arc<Database>, id: &str) -> bool {
    let id = id.to_string();
    db.with_conn(move |c| {
        let Some(e) = hq_db::edge_sessions::get(c, &id)? else {
            return Ok(false);
        };
        if e.phase != "blocked" || !is_flag(e.blocked_reason.as_deref()) {
            return Ok(false);
        }
        Ok(!hq_db::tasks::was_handed_over(c, &id)?)
    })
    .unwrap_or(false)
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
    /// Parked until a computer answers or a branch is published. `fresh` is false when it was
    /// already parked on the same condition.
    Waiting { why: String, fresh: bool },
    /// Promotion to a reachable host failed permanently (or handover blocked/stopped for review).
    Failed { host: String, why: String },
    /// Not flagged, or already handed over.
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParkKind {
    Offline,
    NeedsBranch,
}

impl ParkKind {
    fn waiting_on(self) -> &'static str {
        match self {
            ParkKind::Offline => WAITING_ON,
            ParkKind::NeedsBranch => WAITING_ON_BRANCH,
        }
    }

    fn comment(self, why: &str) -> String {
        match self {
            ParkKind::Offline => format!(
                "HQ paused this work: it needs a build only your computer can run, and no computer is reachable ({why}). The branch and pull request stay as they are; HQ moves it to your computer when one comes back."
            ),
            ParkKind::NeedsBranch => format!(
                "HQ paused this work: it needs a build only your computer can run, but hq-edge stopped before pushing a branch or pull request ({why}). Push a branch or start a helper on your computer directly."
            ),
        }
    }
}

fn task_of(db: &Arc<Database>, session_id: &str) -> Option<String> {
    let id = session_id.to_string();
    db.with_conn(move |c| hq_db::edge_sessions::get(c, &id))
        .ok()
        .flatten()
        .and_then(|e| e.task_id)
}

fn park(db: &Arc<Database>, session_id: &str, kind: ParkKind, why: &str) -> Outcome {
    let Some(task) = task_of(db, session_id) else {
        return Outcome::Waiting {
            why: why.into(),
            fresh: false,
        };
    };
    let expected = kind.waiting_on();
    let t = task.clone();
    let already = db
        .with_conn(move |c| hq_db::tasks::get_task(c, &t))
        .ok()
        .flatten()
        .is_some_and(|t| t.waiting_on.as_deref() == Some(expected));
    if !already {
        let t = task.clone();
        let (w, text) = (expected.to_string(), reason(why));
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
        let line = kind.comment(why);
        let _ = db.with_conn(move |c| {
            hq_db::tasks::add_comment(c, &task, "harness-session", &line, None)
        });
    }
    Outcome::Waiting {
        why: why.into(),
        fresh: !already,
    }
}

/// Durable state transition once a flagged edge session has moved to a paired computer:
/// moves `edge_sessions.phase` to `handed_over` so repeated sweeps cannot re-trigger, and clears
/// any parked `waiting_on` marker on the task.
fn mark_promoted(db: &Arc<Database>, session_id: &str) {
    let id = session_id.to_string();
    let _ = db.with_conn(move |c| {
        hq_db::edge_sessions::set_phase(c, &id, super::phase::Phase::HandedOver.as_str())
    });
    if let Some(task) = task_of(db, session_id) {
        let t = task.clone();
        let parked = db
            .with_conn(move |c| hq_db::tasks::get_task(c, &t))
            .ok()
            .flatten()
            .is_some_and(|row| {
                matches!(
                    row.waiting_on.as_deref(),
                    Some(WAITING_ON) | Some(WAITING_ON_BRANCH)
                )
            });
        if parked {
            let _ = db.with_conn(move |c| {
                let ctx = hq_db::tasks::WriteCtx {
                    actor: Some("hq-handover"),
                    ..Default::default()
                };
                hq_db::tasks::update_task_as(
                    c,
                    &task,
                    &hq_db::tasks::TaskPatch {
                        waiting_on: Some(None),
                        ..Default::default()
                    },
                    None,
                    &ctx,
                )
                .map(|_| ())
            });
        }
    }
}

/// Records a permanent promotion failure: clears the `local_build_needed` prefix on the edge
/// session so subsequent sweeps do not loop on it, updates the task to wait on the owner, and
/// posts the concrete error.
fn fail_promotion(db: &Arc<Database>, session_id: &str, host: &str, why: &str) -> Outcome {
    let id = session_id.to_string();
    let failed_reason = format!("{PROMOTION_FAILED_PREFIX}: {why}");
    let _ = db.with_conn(move |c| hq_db::edge_sessions::set_blocked(c, &id, &failed_reason));
    if let Some(task) = task_of(db, session_id) {
        let t = task.clone();
        let text = format!("could not move hq-edge work to {host}: {why}");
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
                    waiting_on: Some(Some("owner".into())),
                    ..Default::default()
                },
                None,
                &ctx,
            )
            .map(|_| ())
        });
        let line = format!(
            "HQ could not move this hq-edge work to {host}: {why}. The branch and pull request stay as they are; fix the issue on {host} or hand it over manually."
        );
        let _ = db.with_conn(move |c| {
            hq_db::tasks::add_comment(c, &task, "harness-session", &line, None)
        });
    }
    Outcome::Failed {
        host: host.to_string(),
        why: why.to_string(),
    }
}

fn is_transient_error(why: &str) -> bool {
    let lower = why.to_ascii_lowercase();
    [
        "unreachable",
        "offline",
        "is resting",
        "no other lane",
        "usage limit",
        "rate limit",
        "timed out",
        "connection refused",
        "connection reset",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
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
    let id = session_id.to_string();
    let row = db.with_conn(move |c| hq_db::edge_sessions::get(c, &id))?;
    let Some(row) = row else {
        return Ok(Outcome::Nothing);
    };
    if row.pr_url.is_none() {
        return Ok(park(
            db,
            session_id,
            ParkKind::NeedsBranch,
            "hq-edge stopped before pushing a branch or pull request",
        ));
    }
    let Some(host) = esc.reachable_host().await else {
        return Ok(park(
            db,
            session_id,
            ParkKind::Offline,
            "no paired computer answers",
        ));
    };
    let reply = match esc.promote(session_id, &host).await {
        Ok(r) => r,
        Err(e) => {
            let why = format!("{e:#}");
            if is_transient_error(&why) {
                return Ok(park(
                    db,
                    session_id,
                    ParkKind::Offline,
                    &format!("the move to {host} failed: {why}"),
                ));
            }
            return Ok(fail_promotion(db, session_id, &host, &why));
        }
    };
    match reply["handover"].as_str() {
        Some("moved") => {
            mark_promoted(db, session_id);
            Ok(Outcome::Promoted {
                host,
                to_session: reply["to_session"].as_str().unwrap_or_default().to_string(),
            })
        }
        Some("waiting") => {
            let why = reply["why"]
                .as_str()
                .unwrap_or("the handover is waiting")
                .to_string();
            let lower = why.to_ascii_lowercase();
            let kind = if lower.contains("pushed nothing") || lower.contains("no branch") {
                ParkKind::NeedsBranch
            } else {
                ParkKind::Offline
            };
            Ok(park(db, session_id, kind, &why))
        }
        Some("paused") => {
            let why = reply["why"]
                .as_str()
                .unwrap_or("the handover paused")
                .to_string();
            Ok(park(db, session_id, ParkKind::Offline, &why))
        }
        _ => {
            let why = reply["why"]
                .as_str()
                .unwrap_or("the handover did not go ahead")
                .to_string();
            Ok(fail_promotion(db, session_id, &host, &why))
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
                target_folder: None,
                untrusted_turn: false,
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

    #[tokio::test]
    async fn promoted_session_transitions_to_handed_over_and_never_retriggers() {
        let (db, task) = flagged();
        let esc = fake(None);
        // Park once while offline.
        let parked = escalate(&db, "hs-edge", &esc).await.unwrap();
        assert!(matches!(parked, Outcome::Waiting { fresh: true, .. }));
        // Laptop comes back and promotes once.
        *esc.host.lock().unwrap() = Some("laptop".into());
        let first = promote_waiting(&db, &esc).await.unwrap();
        assert_eq!(first.len(), 1);
        assert!(matches!(
            &first[0].1,
            Outcome::Promoted { host, to_session } if host == "laptop" && to_session == "hs-laptop-1"
        ));
        // Edge row transitioned durably to handed_over and task waiting_on cleared.
        let edge = db
            .with_conn(|c| hq_db::edge_sessions::get(c, "hs-edge"))
            .unwrap()
            .unwrap();
        assert_eq!(edge.phase, "handed_over");
        assert!(!is_flagged_session(&db, "hs-edge"));
        let row = db
            .with_conn(|c| hq_db::tasks::get_task(c, &task))
            .unwrap()
            .unwrap();
        assert_eq!(row.waiting_on, None);
        // Repeated sweeps and direct escalate calls cannot re-trigger or loop.
        assert_eq!(
            escalate(&db, "hs-edge", &esc).await.unwrap(),
            Outcome::Nothing
        );
        assert!(promote_waiting(&db, &esc).await.unwrap().is_empty());
        assert_eq!(esc.moved.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn already_recorded_handover_row_blocks_re_promotion_even_if_phase_is_blocked() {
        let (db, task) = flagged();
        db.with_conn(|c| {
            hq_db::tasks::record_handover(
                c,
                &hq_db::tasks::NewHandover {
                    task_id: &task,
                    from_session: "hs-edge",
                    to_session: Some("hs-laptop-9"),
                    from_harness: "hq-edge",
                    to_harness: Some("claude-code"),
                    path: "edge_to_laptop",
                    trigger: "auto",
                    outcome: hq_db::tasks::Outcome::Moved,
                    error_sig: None,
                    at: 1000,
                },
            )
            .map(|_| ())
        })
        .unwrap();
        let esc = fake(Some("laptop"));
        assert!(!is_flagged_session(&db, "hs-edge"));
        assert_eq!(
            escalate(&db, "hs-edge", &esc).await.unwrap(),
            Outcome::Nothing
        );
        assert!(promote_waiting(&db, &esc).await.unwrap().is_empty());
        assert!(esc.moved.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn pre_publish_local_build_needed_parks_for_branch_not_offline() {
        let (db, task) = flagged();
        // Clear pr_url to simulate blocking before publish.
        db.with_conn(|c| {
            c.execute(
                "UPDATE edge_sessions SET pr_url = NULL WHERE session_id = 'hs-edge'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        // Even with a reachable laptop, pre-publish must not claim offline or call promote.
        let esc = fake(Some("laptop"));
        let out = escalate(&db, "hs-edge", &esc).await.unwrap();
        assert!(
            matches!(out, Outcome::Waiting { fresh: true, .. }),
            "{out:?}"
        );
        assert!(esc.moved.lock().unwrap().is_empty());
        let row = db
            .with_conn(|c| hq_db::tasks::get_task(c, &task))
            .unwrap()
            .unwrap();
        assert_eq!(row.waiting_on.as_deref(), Some(WAITING_ON_BRANCH));
        let comments = db
            .with_conn(|c| hq_db::tasks::list_comments(c, &task))
            .unwrap();
        let last = comments.last().unwrap().body.as_str();
        assert!(
            last.contains("before pushing a branch") && !last.contains("no computer is reachable"),
            "{last}"
        );
        // Second sweep is quiet while still unpublished.
        assert!(promote_waiting(&db, &esc).await.unwrap().is_empty());
        // Once a PR is recorded, the next sweep promotes cleanly.
        db.with_conn(|c| {
            hq_db::edge_sessions::record_pr(c, "hs-edge", "https://github.com/example/app/pull/4")
        })
        .unwrap();
        let promoted = promote_waiting(&db, &esc).await.unwrap();
        assert_eq!(promoted.len(), 1);
        assert!(matches!(&promoted[0].1, Outcome::Promoted { host, .. } if host == "laptop"));
    }

    #[tokio::test]
    async fn permanent_promotion_error_surfaces_as_failed_and_does_not_loop() {
        struct Failing {
            host: Mutex<Option<String>>,
            calls: Mutex<usize>,
            error: String,
        }
        #[async_trait]
        impl Escalator for Failing {
            async fn reachable_host(&self) -> Option<String> {
                self.host.lock().unwrap().clone()
            }
            async fn promote(&self, _session_id: &str, _host: &str) -> Result<Value> {
                *self.calls.lock().unwrap() += 1;
                anyhow::bail!("{}", self.error)
            }
        }

        let (db, task) = flagged();
        let esc = Failing {
            host: Mutex::new(None),
            calls: Mutex::new(0),
            error: "no local git checkout of example/app was found on host 'laptop'".into(),
        };
        // First park while offline so waiting_on == "laptop reconnect".
        let first = promote_waiting(&db, &esc).await.unwrap();
        assert_eq!(first.len(), 1);
        assert!(matches!(first[0].1, Outcome::Waiting { fresh: true, .. }));
        // Laptop comes back, permanent error occurs: must NOT be swallowed as Waiting{fresh:false}.
        *esc.host.lock().unwrap() = Some("laptop".into());
        let second = promote_waiting(&db, &esc).await.unwrap();
        assert_eq!(second.len(), 1, "permanent failure must be surfaced");
        assert!(
            matches!(&second[0].1, Outcome::Failed { host, why } if host == "laptop" && why.contains("no local git checkout")),
            "{second:?}"
        );
        let row = db
            .with_conn(|c| hq_db::tasks::get_task(c, &task))
            .unwrap()
            .unwrap();
        assert_eq!(row.waiting_on.as_deref(), Some("owner"));
        // Subsequent sweep does not loop on the permanently failed session.
        assert!(promote_waiting(&db, &esc).await.unwrap().is_empty());
        assert_eq!(*esc.calls.lock().unwrap(), 1);
    }
}
