use super::*;
use hq_db::Database;
use hq_db::harness_sessions_registry::{NewSession, Placement};
use std::sync::Mutex as StdMutex;

pub(super) const THREAD: &str = "thread-1";
pub(super) const FOLDER: &str = "/Users/example/repo";
pub(super) const BRANCH: &str = "hq/feature";
pub(super) const HEAD: &str = "abc123";
pub(super) const PR_URL: &str = "https://github.com/example/repo/pull/7";
pub(super) const NOW: i64 = 1_000;

pub(super) fn pass() -> String {
    r#"{"criteria":[{"text":"works","result":"pass"}],"summary":"ok"}"#.to_string()
}

pub(super) fn fail() -> String {
    r#"{"criteria":[{"text":"has tests","result":"fail","note":"none added"}]}"#.to_string()
}

#[derive(Default)]
pub(super) struct FakeOps {
    pub(super) calls: StdMutex<Vec<(String, Value)>>,
    pub(super) stops: StdMutex<Vec<String>>,
    pub(super) next_id: StdMutex<u32>,
    /// What `harness_session_publish` answers.
    pub(super) publish: StdMutex<Option<Value>>,
    pub(super) fail_spawn: bool,
    /// What `machine_busy` answers: the reason a new helper should wait, or nothing.
    pub(super) busy: StdMutex<Option<String>>,
    /// When set, a start fails with this text instead of "no host".
    pub(super) spawn_error: StdMutex<Option<String>>,
    pub(super) db: Option<Arc<Database>>,
    /// What `git remote get-url origin` names on any computer; `None` is a folder with no GitHub origin.
    pub(super) origin: Option<String>,
    /// What the worktree of an exited builder looks like.
    pub(super) worktree: StdMutex<Option<hq_tools::agent_host::WorktreeStatus>>,
    /// What a read of any pull request says: `OPEN`, `MERGED` or `CLOSED`.
    pub(super) pr_state: StdMutex<Option<String>>,
    /// What the repository folder says of the branch: its tip and the commits no remote holds.
    pub(super) unpushed: StdMutex<Option<(String, u32)>>,
    /// Answers for `harness_session_publish`, in order; the last one repeats. Overrides `publish`.
    pub(super) publish_script: StdMutex<Vec<Result<Value, String>>>,
}

impl FakeOps {
    pub(super) fn calls_to(&self, tool: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(t, _)| t == tool)
            .map(|(_, a)| a.clone())
            .collect()
    }
    pub(super) fn stopped(&self) -> Vec<String> {
        self.stops.lock().unwrap().clone()
    }
}

#[async_trait]
impl Ops for FakeOps {
    async fn call(&self, tool: &str, args: Value) -> anyhow::Result<Value> {
        self.calls
            .lock()
            .unwrap()
            .push((tool.to_string(), args.clone()));
        if tool == PUBLISH_TOOL {
            let mut script = self.publish_script.lock().unwrap();
            if !script.is_empty() {
                let next = if script.len() > 1 {
                    script.remove(0)
                } else {
                    script[0].clone()
                };
                return next.map_err(|e| anyhow::anyhow!(e));
            }
            return Ok(self
                .publish
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| json!({"status": "published", "url": PR_URL})));
        }
        if let Some(e) = self.spawn_error.lock().unwrap().clone() {
            anyhow::bail!("{e}");
        }
        if self.fail_spawn {
            anyhow::bail!("no host");
        }
        let id = {
            let mut n = self.next_id.lock().unwrap();
            *n += 1;
            format!("hs-new{n}")
        };
        if let Some(db) = &self.db {
            let purpose = args["purpose"].as_str().unwrap_or("code").to_string();
            insert_session(db, &id, &purpose, args["task_id"].as_str());
        }
        Ok(json!({"session_id": id}))
    }
    async fn stop(&self, session: &str) -> anyhow::Result<()> {
        self.stops.lock().unwrap().push(session.to_string());
        Ok(())
    }
    async fn origin_repo(&self, _host: &str, _folder: &str) -> Option<String> {
        self.origin.clone()
    }
    async fn pr_state(&self, _host: Option<&str>, _repo: &str, _number: u64) -> Option<String> {
        self.pr_state.lock().unwrap().clone()
    }
    async fn unpushed(&self, _host: &str, _folder: &str, _branch: &str) -> Option<(String, u32)> {
        self.unpushed.lock().unwrap().clone()
    }
    async fn machine_busy(&self, _host: &str) -> Option<String> {
        self.busy.lock().unwrap().clone()
    }
    async fn worktree(
        &self,
        _host: &str,
        _path: &str,
        _against: Option<&str>,
    ) -> anyhow::Result<hq_tools::agent_host::WorktreeStatus> {
        self.worktree
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("host unreachable"))
    }
}

pub(super) fn insert_session(db: &Database, id: &str, purpose: &str, mission: Option<&str>) {
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id,
                harness: "claude-code",
                label: "",
                cwd: FOLDER,
                mission_id: mission,
                placement: Placement {
                    host: "laptop",
                    agent_name: id,
                    workspace_id: id,
                    pane_id: id,
                },
                purpose: Some(purpose),
            },
        )
    })
    .unwrap();
}

pub(super) fn new_task(db: &Database, id: &str, title: &str) -> Task {
    db.with_conn(|c| {
        t::create_task(
            c,
            id,
            "in-1",
            &t::NewTask {
                title,
                description: "criteria",
                priority: None,
                due_date: None,
                start_date: None,
                parent_task_id: None,
                tags: &[],
                assignees: &[],
                created_by: "test",
                external_id: None,
                estimate_minutes: None,
                long_horizon: false,
            },
        )
    })
    .unwrap()
}

pub(super) fn world() -> (Arc<Database>, CardRow) {
    let db = Arc::new(Database::open_memory().unwrap());
    db.with_conn(|c| {
        t::create_space(c, "sp-1", "Space", "space")?;
        t::create_initiative(c, "in-1", "sp-1", None, "Init", "init", "T")?;
        Ok(())
    })
    .unwrap();
    let card = job_cards::create(
        &db,
        &format!("web:{THREAD}"),
        (FOLDER, "laptop", "example/repo", BRANCH),
        (3600, 4),
        NOW,
    )
    .unwrap();
    (db, card)
}

pub(super) fn grant_repo(db: &Database) {
    hq_db::sandbox_grants::add_rule(
        db,
        &format!("{}example/repo", hq_db::sandbox_grants::REPO_SCOPE),
        "egress",
        "registry.npmjs.org:443",
        "standing grant",
        NOW,
        Some(NOW + 500),
    )
    .unwrap();
}

pub(super) fn ctx<'a>(db: &'a Database, ops: &'a FakeOps, cap: i64) -> Ctx<'a> {
    Ctx {
        db,
        ops,
        thread: THREAD,
        now: NOW,
        cap,
        allowed_repos: &[],
    }
}

fn scope_of(card: &CardRow) -> Scope {
    Scope::from_card(card)
}

pub(super) fn row(db: &Database, id: &str) -> HarnessSessionRow {
    db.with_conn(|c| registry::get(c, id)).unwrap().unwrap()
}

/// A driven builder on `task` that committed `HEAD` on the branch and has a done report.
pub(super) fn builder(db: &Database, id: &str, task: &Task) {
    if db.with_conn(|c| registry::get(c, id)).unwrap().is_none() {
        insert_session(db, id, "code", Some(&task.display_id));
    }
    db.with_conn(|c| {
        registry::set_owner(c, id, Some(THREAD))?;
        registry::set_drive(c, id, true)?;
        session_checkouts::record(
            c,
            &session_checkouts::NewCheckout {
                session_id: id,
                folder: FOLDER,
                worktree: Some("/Users/example/wt"),
                repo: Some(FOLDER),
                branch: Some(BRANCH),
                detached: None,
                owns: &[],
                head: Some(HEAD),
            },
        )?;
        settle::store_done_report(
            c,
            id,
            &settle::DoneReport {
                summary: "added the thing".into(),
                artifacts: vec![],
                ..Default::default()
            },
        )?;
        Ok(())
    })
    .unwrap();
}

pub(super) fn status_of(db: &Database, task: &Task) -> String {
    db.with_conn(|c| t::get_task(c, &task.id))
        .unwrap()
        .unwrap()
        .status
}

/// Builder -> reviewer, as `builder_done` leaves them.
async fn reviewing(db: &Arc<Database>, card: &CardRow, ops: &FakeOps) -> (Task, String) {
    let task = new_task(db, "tk-1", "Add thing");
    builder(db, "hs-b", &task);
    let out = builder_done(
        &ctx(db, ops, 3),
        &row(db, "hs-b"),
        &task,
        &scope_of(card),
        None,
    )
    .await;
    assert!(out.notices.is_empty(), "{out:?}");
    let reviewer = event_detail(db, "hs-b", EVENT_REVIEW_STARTED).unwrap();
    (task, reviewer)
}

pub(super) fn file_verdict(db: &Database, reviewer: &str, verdict: &str) {
    db.with_conn(|c| {
        settle::store_review_verdict(c, reviewer, verdict)?;
        registry::set_wake(c, reviewer, settle::WAKE_REVIEW_REPORTED)
    })
    .unwrap();
}

#[test]
fn a_verdict_is_approved_only_when_every_criterion_passes() {
    assert_eq!(parse_verdict(&pass()), Verdict::Approved);
    assert!(
        matches!(parse_verdict(&fail()), Verdict::ChangesNeeded(f) if f.contains("none added"))
    );
    let unclear = r#"{"criteria":[{"text":"a","result":"pass"},{"text":"b","result":"unclear"}]}"#;
    assert!(
        matches!(parse_verdict(unclear), Verdict::Unsettled(p) if p.len() == 1 && p[0].contains("b (unclear)"))
    );
    // A failure with an unclear point beside it is one round of fixes, the unclear point included.
    let both =
        r#"{"criteria":[{"text":"a","result":"fail","note":"x"},{"text":"b","result":"unclear"}]}"#;
    assert!(
        matches!(parse_verdict(both), Verdict::ChangesNeeded(f) if f.contains("a (fail)") && f.contains("b (unclear)"))
    );
    let flag = r#"{"criteria":[{"text":"a","result":"pass"}],"flags_addressed":[{"kind":"x","justified":false}]}"#;
    assert!(matches!(parse_verdict(flag), Verdict::ChangesNeeded(_)));
    for bad in ["not json", r#"{"criteria":[]}"#, "{}"] {
        assert!(
            matches!(parse_verdict(bad), Verdict::ChangesNeeded(_)),
            "{bad}"
        );
    }
}

#[test]
fn the_state_machine_fixes_twice_then_parks() {
    let changes = Verdict::ChangesNeeded("x".into());
    assert_eq!(step(Some(&Verdict::Approved), 0), Action::Publish);
    assert_eq!(step(Some(&Verdict::Approved), 2), Action::Publish);
    assert_eq!(step(Some(&changes), 0), Action::Fix { round: 1 });
    assert_eq!(step(Some(&changes), 1), Action::Fix { round: 2 });
    assert_eq!(step(Some(&changes), 2), Action::Park);
    assert_eq!(step(None, 2), Action::Park);
    // An unclear point gets one round to be shown, then the change goes on without holding.
    let open = Verdict::Unsettled(vec!["b (unclear)".into()]);
    assert_eq!(step(Some(&open), 0), Action::Fix { round: 1 });
    assert_eq!(step(Some(&open), 1), Action::Publish);
    assert_eq!(step(Some(&open), 2), Action::Publish);
}

fn unclear() -> String {
    r#"{"criteria":[{"text":"works","result":"pass"},{"text":"survives a restart","result":"unclear","note":"needs a real device"}]}"#.to_string()
}

#[tokio::test]
async fn an_unclear_point_gets_one_fix_round_then_publishes_with_follow_ups_that_wait_for_the_merge()
 {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let (task, reviewer) = reviewing(&db, &card, &ops).await;
    file_verdict(&db, &reviewer, &unclear());
    let first = review_reported(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        Some(&scope_of(&card)),
    )
    .await;
    assert!(first.notices.is_empty(), "{first:?}");
    assert!(
        ops.calls_to(PUBLISH_TOOL).is_empty(),
        "the first time it is a fix round"
    );
    assert_eq!(ops.calls_to(SPAWN_TOOL).last().unwrap()["purpose"], "code");
    let fixer = event_detail_of_fix(&db, 1);
    builder(&db, &fixer, &task);
    builder_done(
        &ctx(&db, &ops, 3),
        &row(&db, &fixer),
        &task,
        &scope_of(&card),
        None,
    )
    .await;
    let second = event_detail(&db, &fixer, EVENT_REVIEW_STARTED).unwrap();
    file_verdict(&db, &second, &unclear());
    let out = review_reported(
        &ctx(&db, &ops, 3),
        &row(&db, &second),
        Some(&task),
        Some(&scope_of(&card)),
    )
    .await;
    let published = ops.calls_to(PUBLISH_TOOL);
    assert_eq!(published.len(), 1, "{out:?}");
    let body = published[0]["body"].as_str().unwrap();
    assert!(
        body.contains("could not settle") && body.contains("survives a restart"),
        "{body}"
    );
    assert!(!body.contains("no open findings"));
    assert_eq!(status_of(&db, &task), t::STATUS_READY_FOR_REVIEW);
    // One follow-up, under the slice, waiting on it, so it cannot start before the merge.
    let kids = db.with_conn(|c| t::list_subtasks(c, &task.id)).unwrap();
    assert_eq!(kids.len(), 1);
    assert!(kids[0].title.starts_with("Settle: survives a restart"));
    assert_eq!(kids[0].created_by, "hq-pipeline");
    assert!(kids[0].description.contains("needs a real device"));
    let waits = db.with_conn(|c| t::list_dependents(c, &task.id)).unwrap();
    assert_eq!(waits.len(), 1);
    assert!(
        slots::ready_tasks(&db, &task.initiative_id, 5)
            .iter()
            .all(|r| r.id != kids[0].id),
        "not ready while the slice is open"
    );
    assert!(out.digest.iter().any(|l| l.contains("Filed")), "{out:?}");
    // The same verdict read again files nothing twice.
    let again = followups::file(
        &ctx(&db, &ops, 3),
        &task,
        &followups::points_of(&db, &second),
    );
    assert!(again.is_empty());
    assert_eq!(
        db.with_conn(|c| t::list_subtasks(c, &task.id))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_follow_up_never_files_follow_ups_and_the_cap_is_three() {
    let (db, _card) = world();
    let ops = FakeOps::default();
    let task = new_task(&db, "tk-9", "Big slice");
    let points: Vec<String> = (0..5).map(|i| format!("point {i} (unclear)")).collect();
    let lines = followups::file(&ctx(&db, &ops, 3), &task, &points);
    assert_eq!(lines.len(), 1);
    let kids = db.with_conn(|c| t::list_subtasks(c, &task.id)).unwrap();
    assert_eq!(kids.len(), followups::MAX_PER_SLICE);
    let child = &kids[0];
    let lines = followups::file(&ctx(&db, &ops, 3), child, &points);
    assert!(lines[0].contains("not filed again"), "{lines:?}");
    assert_eq!(
        db.with_conn(|c| t::list_subtasks(c, &child.id))
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn pr_addresses_are_read() {
    assert_eq!(parse_pr_url(PR_URL), Some(("example/repo".to_string(), 7)));
    assert_eq!(
        parse_pr_url("https://github.com/example/repo/issues/7"),
        None
    );
}

#[tokio::test]
async fn a_finished_builder_gets_one_detached_review_and_keeps_its_worktree() {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let (task, reviewer) = reviewing(&db, &card, &ops).await;
    let spawns = ops.calls_to(SPAWN_TOOL);
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0]["purpose"], "review");
    assert_eq!(spawns[0]["worktree"]["detached"], HEAD);
    assert_eq!(spawns[0]["task_id"], task.display_id);
    // The runtime tells the router which builder this review is for, so it can read the diff and
    // keep the review off the builder's own agent.
    assert_eq!(
        spawns[0][hq_tools::harness_session::review_profile::REVIEW_OF_ARG],
        "hs-b"
    );
    assert!(ops.stopped().is_empty(), "the builder keeps its worktree");
    assert!(has_event(&db, &reviewer, EVENT_REVIEWER));
    // A second pass over the same wake starts nothing.
    let again = builder_done(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-b"),
        &task,
        &scope_of(&card),
        None,
    )
    .await;
    assert!(again.digest.is_empty());
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1);
}

#[tokio::test]
async fn an_approved_review_publishes_watches_and_stops_at_ready_for_review() {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let (task, reviewer) = reviewing(&db, &card, &ops).await;
    // What the spawn tool does when it starts a review: open its record.
    db.with_conn(|c| {
        hq_db::review_outcomes::open(
            c,
            &hq_db::review_outcomes::NewRun {
                reviewer_session: &reviewer,
                builder_session: "hs-b",
                task_key: Some(&task.display_id),
                harness: "codex",
                stack_tags: &["rust".to_string()],
                now: NOW,
            },
        )
    })
    .unwrap();
    file_verdict(&db, &reviewer, &pass());
    let out = review_reported(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        Some(&scope_of(&card)),
    )
    .await;
    let published = ops.calls_to(PUBLISH_TOOL);
    assert_eq!(published.len(), 1);
    assert_eq!(published[0][CALLER_SESSION_ARG], "hs-b");
    assert_eq!(status_of(&db, &task), t::STATUS_READY_FOR_REVIEW);
    let watches = pr_watches::watching(&db).unwrap();
    assert_eq!(watches.len(), 1);
    assert_eq!(watches[0].prs[0].number, 7);
    assert_eq!(watches[0].owner_thread.as_deref(), Some(THREAD));
    assert_eq!(ops.stopped(), ["hs-b"]);
    assert!(out.freed && out.notices.is_empty());
    assert!(out.digest[0].contains(PR_URL));
    // The review is kept with its verdict and the pull request it led to, for scoring its lane.
    let kept: (Option<String>, Option<String>, Option<i64>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT verdict, repo, pr FROM review_runs WHERE reviewer_session = ?1",
                [&reviewer],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        kept,
        (
            Some("approved".into()),
            Some("example/repo".into()),
            Some(7)
        )
    );
    // Settled once: the same wake again does nothing.
    let again = review_reported(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        Some(&scope_of(&card)),
    )
    .await;
    assert!(again.digest.is_empty() && !again.freed);
    assert_eq!(ops.calls_to(PUBLISH_TOOL).len(), 1);
}

#[tokio::test]
async fn changes_needed_starts_a_fix_on_the_card_branch_for_two_rounds_then_parks() {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let (task, mut reviewer) = reviewing(&db, &card, &ops).await;
    let mut builder_id = "hs-b".to_string();
    for round in 1..=MAX_FIX_ROUNDS {
        file_verdict(&db, &reviewer, &fail());
        let out = review_reported(
            &ctx(&db, &ops, 3),
            &row(&db, &reviewer),
            Some(&task),
            Some(&scope_of(&card)),
        )
        .await;
        assert!(out.notices.is_empty(), "round {round}: {out:?}");
        let fixes = ops.calls_to(SPAWN_TOOL);
        let fix = fixes.last().unwrap();
        assert_eq!(fix["job_card"], true);
        assert_eq!(fix[SCOPE_ARG], format!("web:{THREAD}"));
        assert_eq!(fix["purpose"], "code");
        assert!(
            ops.stopped().contains(&builder_id),
            "the branch is released first"
        );
        // The fix reports done and gets reviewed again.
        builder_id = event_detail_of_fix(&db, round);
        builder(&db, &builder_id, &task);
        builder_done(
            &ctx(&db, &ops, 3),
            &row(&db, &builder_id),
            &task,
            &scope_of(&card),
            None,
        )
        .await;
        reviewer = event_detail(&db, &builder_id, EVENT_REVIEW_STARTED).unwrap();
    }
    assert_eq!(
        auto_fix_rounds::count(&db, &round_key(&task)).unwrap(),
        MAX_FIX_ROUNDS
    );
    file_verdict(&db, &reviewer, &fail());
    let spawns_before = ops.calls_to(SPAWN_TOOL).len();
    let out = review_reported(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        Some(&scope_of(&card)),
    )
    .await;
    assert_eq!(
        ops.calls_to(SPAWN_TOOL).len(),
        spawns_before,
        "round 3 starts nothing"
    );
    assert_eq!(out.notices.len(), 1);
    assert!(out.notices[0].contains("Needs you"));
    assert_eq!(status_of(&db, &task), t::STATUS_BLOCKED);
    assert!(ops.calls_to(PUBLISH_TOOL).is_empty());
}

/// The session a fix round started, found by its marker event.
fn event_detail_of_fix(db: &Database, round: u32) -> String {
    let rows = db
        .with_conn(|c| registry::list_for_thread(c, THREAD))
        .unwrap();
    rows.into_iter()
        .find(|r| event_detail(db, &r.id, EVENT_FIX).as_deref() == Some(&round.to_string()))
        .expect("a fix session")
        .id
}

#[tokio::test]
async fn a_reviewer_is_closed_at_once_even_when_no_pipeline_owns_it() {
    let (db, _card) = world();
    let ops = FakeOps::default();
    insert_session(&db, "hs-r", "review", None);
    db.with_conn(|c| registry::set_owner(c, "hs-r", Some(THREAD)))
        .unwrap();
    file_verdict(&db, "hs-r", &pass());
    let handled = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-r"),
        None,
        settle::WAKE_REVIEW_REPORTED,
    )
    .await;
    assert!(
        handled.is_none(),
        "a plain reviewer's verdict still reaches HQ"
    );
    assert_eq!(ops.stopped(), ["hs-r"], "closed without the idle grace");
    // And the wake that report_review leaves is one the driver picks up.
    let due = db
        .with_conn(|c| registry::list_due_for_driver(c, 5))
        .unwrap();
    assert!(due.iter().any(|r| r.id == "hs-r"));
}

#[tokio::test]
async fn a_pipeline_reviewer_is_closed_and_acted_on_in_one_step() {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let (task, reviewer) = reviewing(&db, &card, &ops).await;
    file_verdict(&db, &reviewer, &pass());
    let r = row(&db, &reviewer);
    let out = route(
        &ctx(&db, &ops, 3),
        &r,
        Some(&task),
        settle::WAKE_REVIEW_REPORTED,
    )
    .await;
    assert!(out.is_some());
    assert!(ops.stopped().contains(&reviewer));
    // A late "finished" wake on the closed reviewer is swallowed, not echoed to the chat.
    let late = route(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        "finished",
    )
    .await;
    assert!(late.is_some_and(|o| o.digest.is_empty()));
}

#[test]
fn a_freed_slot_respects_the_cap_and_skips_blocked_and_waiting_tasks() {
    let (db, _card) = world();
    let a = new_task(&db, "tk-a", "ready");
    let blocked = new_task(&db, "tk-b", "blocked");
    let waiting = new_task(&db, "tk-c", "waiting on a");
    db.with_conn(|c| {
        t::update_task(
            c,
            &blocked.id,
            &t::TaskPatch {
                status: Some(t::STATUS_BLOCKED.into()),
                blocked_reason: Some(Some("stuck".into())),
                ..t::TaskPatch::default()
            },
            None,
        )?;
        t::add_dependency(c, &waiting.id, &a.id, "test")
    })
    .unwrap();
    let ready: Vec<String> = slots::ready_tasks(&db, "in-1", 10)
        .into_iter()
        .map(|t| t.display_id)
        .collect();
    assert_eq!(ready, std::slice::from_ref(&a.display_id));
}

#[tokio::test]
async fn refill_starts_only_as_many_tasks_as_there_are_free_slots() {
    let (db, card) = world();
    for n in 0..3 {
        new_task(&db, &format!("tk-{n}"), &format!("task {n}"));
    }
    grant_repo(&db);
    insert_session(&db, "hs-busy", "code", None);
    db.with_conn(|c| {
        registry::set_owner(c, "hs-busy", Some(THREAD))?;
        registry::set_drive(c, "hs-busy", true)
    })
    .unwrap();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    // Cap 2 with one driven session running leaves one slot.
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 2), &card, "in-1").await;
    let spawns = ops.calls_to(SPAWN_TOOL);
    assert_eq!(spawns.len(), 1);
    assert_eq!(lines.len(), 1);
    // The task gets a branch of its own, never the card's branch whose PR is under review.
    let branch = spawns[0]["worktree"]["branch"].as_str().unwrap();
    assert!(
        branch.starts_with("hq/") && branch != card.branch,
        "{branch}"
    );
    assert!(spawns[0].get("job_card").is_none());
    // At the cap nothing more starts.
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 2), &card, "in-1").await;
    assert!(lines.is_empty());
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1);
}

#[tokio::test]
async fn refill_without_a_repository_grant_starts_nothing_and_says_so() {
    let (db, card) = world();
    new_task(&db, "tk-0", "task 0");
    let ops = FakeOps::default();
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
    assert!(lines[0].contains("repository grant"), "{lines:?}");
}

#[tokio::test]
async fn a_finished_turn_after_report_done_starts_the_review_but_one_without_a_report_does_not() {
    let (db, _card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    // No report: a finished turn is work in progress, left to the ordinary flow.
    insert_session(&db, "hs-w", "code", Some(&task.display_id));
    db.with_conn(|c| {
        registry::set_owner(c, "hs-w", Some(THREAD))?;
        registry::set_drive(c, "hs-w", true)
    })
    .unwrap();
    let working = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-w"),
        Some(&task),
        WAKE_FINISHED,
    )
    .await;
    assert!(working.is_none());
    for wake in [WAKE_FINISHED, settle::WAKE_FINISH_PING] {
        let out = route(&ctx(&db, &ops, 3), &row(&db, "hs-b"), Some(&task), wake).await;
        assert!(out.is_some(), "{wake}");
    }
    assert_eq!(
        ops.calls_to(SPAWN_TOOL).len(),
        1,
        "one review however many wakes"
    );
}

#[tokio::test]
async fn a_start_that_fails_is_named_and_skipped() {
    let (db, card) = world();
    grant_repo(&db);
    new_task(&db, "tk-0", "task 0");
    let ops = FakeOps {
        fail_spawn: true,
        ..FakeOps::default()
    };
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("Could not start"));
}

#[tokio::test]
async fn queued_work_waits_for_power_and_starts_when_the_charger_is_back() {
    let (db, card) = world();
    grant_repo(&db);
    new_task(&db, "tk-0", "task 0");
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let report = |on_charger: bool, at: i64| {
        let facts = json!({
            "schema": 1, "platform": "macos", "taken_at": at,
            "power": { "battery_percent": 12, "on_charger": on_charger }
        });
        hq_tools::machines::record_device_facts(&db, "laptop", "laptop", &facts, at).unwrap();
    };
    report(false, NOW);
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
    assert!(
        lines.len() == 1 && lines[0].contains("laptop: battery at 12%"),
        "{lines:?}"
    );
    let wait = hq_db::refill_waits::due(&db, i64::MAX).unwrap().remove(0);
    report(true, wait.next_at);
    let started = slots::retry_one(&ctx_at(&db, &ops, wait.next_at), &wait).await;
    assert!(
        started.iter().any(|l| l.starts_with("Started")),
        "{started:?}"
    );
}

const NO_LANE: &str = "no agent can take code work right now: codex (at its quota block line), claude-code (resting for about 40 more minutes: login). Name one with harness, or fix the first";

#[tokio::test]
async fn work_that_no_lane_can_take_waits_and_starts_by_itself_when_one_is_free() {
    let (db, card) = world();
    grant_repo(&db);
    new_task(&db, "tk-0", "task 0");
    new_task(&db, "tk-1", "task 1");
    let ops = FakeOps {
        db: Some(db.clone()),
        spawn_error: StdMutex::new(Some(NO_LANE.to_string())),
        ..FakeOps::default()
    };
    // The refill meets the wall once and stops: the second task is not tried.
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1);
    assert!(
        lines.iter().any(|l| l.contains("tries again by itself")),
        "{lines:?}"
    );
    // A second refill that fails the same way does not say it again.
    let again = slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    assert!(
        !again.iter().any(|l| l.contains("tries again by itself")),
        "{again:?}"
    );
    let waits = hq_db::refill_waits::due(&db, i64::MAX).unwrap();
    assert_eq!(waits.len(), 1);
    // Due, still no lane: quiet, scheduled further out.
    let wait = waits[0].clone();
    let at = wait.next_at;
    let quiet = slots::retry_one(&ctx_at(&db, &ops, at), &wait).await;
    assert!(quiet.is_empty(), "{quiet:?}");
    let later = hq_db::refill_waits::due(&db, i64::MAX).unwrap();
    assert_eq!(later[0].tries, 1);
    assert!(later[0].next_at > at + 200);
    // A lane is free: the work starts and the wait is gone.
    *ops.spawn_error.lock().unwrap() = None;
    let started = slots::retry_one(&ctx_at(&db, &ops, later[0].next_at), &later[0]).await;
    assert!(
        started.iter().any(|l| l.starts_with("Started")),
        "{started:?}"
    );
    assert!(hq_db::refill_waits::due(&db, i64::MAX).unwrap().is_empty());
}

/// Never stuck: when every lane is spent the work is queued with a wake at the earliest reset, the
/// owner is told once when that is, and a charter in force keeps the time and the line. Nothing
/// asks the owner and nothing stops.
#[tokio::test]
async fn a_wait_for_a_lane_wakes_at_the_earliest_reset_and_the_charter_keeps_the_line() {
    use hq_core::quota::{Confidence, LaneQuota, QuotaSource, QuotaWindow, WindowKind};
    let (db, _) = world();
    new_task(&db, "tk-0", "task 0");
    let real_now = chrono::Utc::now();
    let stamp = real_now.timestamp();
    hq_db::sandbox_grants::add_rule(
        &db,
        &format!("{}example/repo", hq_db::sandbox_grants::REPO_SCOPE),
        "egress",
        "registry.npmjs.org:443",
        "standing grant",
        stamp,
        Some(stamp + 86_400),
    )
    .unwrap();
    // The card the world made is long over by the real clock: a fresh one, as an owner would.
    let card = job_cards::create(
        &db,
        &format!("web:{THREAD}"),
        (FOLDER, "laptop", "example/repo", BRANCH),
        (3600, 4),
        stamp,
    )
    .unwrap();
    for (lane, minutes) in [("claude", 90), ("codex", 25)] {
        let q = LaneQuota {
            lane: lane.into(),
            account: None,
            windows: vec![QuotaWindow {
                pool: None,
                label: "5 hours".into(),
                kind: WindowKind::FiveHour,
                used_percent: Some(99.0),
                remaining: None,
                resets_at: Some(real_now + chrono::Duration::minutes(minutes)),
            }],
            source: QuotaSource::Api,
            observed_at: real_now,
            confidence: Confidence::Live,
            reason: None,
        };
        db.with_conn(|c| hq_db::lane_quota_samples::insert(c, "laptop", &q))
            .unwrap();
    }
    let charter = hq_core::charter::Charter::from_fields(hq_core::charter::Fields {
        goal: "Build the launcher",
        scope: hq_core::charter::Scope {
            hosts: vec![],
            folders: vec![FOLDER.into()],
            repos: vec!["example/repo".into()],
            tasks: vec![],
        },
        ..Default::default()
    })
    .unwrap();
    let row = hq_db::charters::create(
        &db,
        &format!("web:{THREAD}"),
        &charter,
        real_now.timestamp(),
    )
    .unwrap();
    let ops = FakeOps {
        db: Some(db.clone()),
        spawn_error: StdMutex::new(Some(NO_LANE.to_string())),
        ..FakeOps::default()
    };
    let lines =
        slots::refill_from_queue(&ctx_at(&db, &ops, real_now.timestamp()), &card, "in-1").await;
    let said = lines
        .iter()
        .find(|l| l.contains("tries again by itself"))
        .unwrap_or_else(|| panic!("said once: {lines:?}"));
    assert!(
        said.contains("earliest opening is codex, in about 25 minutes"),
        "{said}"
    );
    // The next try is just after the codex window resets, not at the gap.
    let wait = hq_db::refill_waits::due(&db, i64::MAX).unwrap().remove(0);
    assert_eq!(
        wait.next_at,
        real_now.timestamp() + 120,
        "the first gap is shorter still"
    );
    // Later tries wake at the reset (25 minutes) rather than the 30 minute gap.
    let at = real_now.timestamp() + 1;
    let quiet = slots::retry_one(&ctx_at(&db, &ops, at), &wait).await;
    assert!(quiet.is_empty(), "{quiet:?}");
    // The charter kept the wake time and the line for its brief.
    let stored = hq_db::charters::get(&db, &row.id).unwrap().unwrap();
    assert!(
        stored
            .wait_line
            .as_deref()
            .is_some_and(|l| l.contains("earliest opening"))
    );
    let reset = (real_now + chrono::Duration::minutes(25)).timestamp();
    assert!((stored.next_wake_at.unwrap() - reset).abs() <= 2);
    // A lane is free again: the wait and the charter's note of it are gone.
    *ops.spawn_error.lock().unwrap() = None;
    let later = hq_db::refill_waits::due(&db, i64::MAX).unwrap().remove(0);
    let started = slots::retry_one(&ctx_at(&db, &ops, at + 600), &later).await;
    assert!(
        started.iter().any(|l| l.starts_with("Started")),
        "{started:?}"
    );
    let stored = hq_db::charters::get(&db, &row.id).unwrap().unwrap();
    assert!(stored.wait_line.is_none() && stored.next_wake_at.is_none());
}

#[tokio::test]
async fn a_swamped_computer_holds_queued_work_and_lets_it_go_when_it_eases() {
    let (db, card) = world();
    grant_repo(&db);
    new_task(&db, "tk-0", "task 0");
    let ops = FakeOps {
        db: Some(db.clone()),
        busy: StdMutex::new(Some("its load is 20.0 on 8 cores".to_string())),
        ..FakeOps::default()
    };
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    assert!(
        ops.calls_to(SPAWN_TOOL).is_empty(),
        "nothing started on a swamped machine"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("is busy (its load is 20.0")),
        "{lines:?}"
    );
    let wait = hq_db::refill_waits::due(&db, i64::MAX).unwrap().remove(0);
    // Still swamped: quiet. Eased: the work starts.
    assert!(
        slots::retry_one(&ctx_at(&db, &ops, wait.next_at), &wait)
            .await
            .is_empty()
    );
    *ops.busy.lock().unwrap() = None;
    let wait = hq_db::refill_waits::due(&db, i64::MAX).unwrap().remove(0);
    let lines = slots::retry_one(&ctx_at(&db, &ops, wait.next_at), &wait).await;
    assert!(lines.iter().any(|l| l.starts_with("Started")), "{lines:?}");
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1);
}

#[tokio::test]
async fn a_wait_for_a_lane_is_dropped_when_the_card_ends_or_a_day_passes() {
    let (db, short) = world();
    grant_repo(&db);
    new_task(&db, "tk-0", "task 0");
    let day = hq_db::refill_waits::GIVE_UP_SECS;
    let card = job_cards::create(
        &db,
        &format!("web:{THREAD}"),
        (FOLDER, "laptop", "example/repo", BRANCH),
        (2 * day, 4),
        NOW,
    )
    .unwrap();
    let ops = FakeOps {
        spawn_error: StdMutex::new(Some(NO_LANE.to_string())),
        ..FakeOps::default()
    };
    slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    let wait = hq_db::refill_waits::due(&db, i64::MAX).unwrap().remove(0);
    let lines = slots::retry_one(&ctx_at(&db, &ops, wait.since + day + 1), &wait).await;
    assert!(lines[0].contains("stopped waiting"), "{lines:?}");
    assert!(hq_db::refill_waits::due(&db, i64::MAX).unwrap().is_empty());
    // A wait whose card has ended is dropped without a word.
    slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    let wait = hq_db::refill_waits::due(&db, i64::MAX).unwrap().remove(0);
    let quiet = slots::retry_one(&ctx_at(&db, &ops, short.ends_at + 3 * day), &wait).await;
    assert!(quiet.is_empty(), "{quiet:?}");
    assert!(hq_db::refill_waits::due(&db, i64::MAX).unwrap().is_empty());
    // A different error is not a wait at all.
    let ops = FakeOps {
        fail_spawn: true,
        ..FakeOps::default()
    };
    slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    assert!(hq_db::refill_waits::due(&db, i64::MAX).unwrap().is_empty());
}

#[test]
fn the_digest_is_one_message_per_chat() {
    queue_digest("t-a", vec!["one".into(), "two".into()]);
    queue_digest("t-b", vec!["three".into()]);
    // Other tests queue lines for their own chats: only these two are counted.
    let queued: Vec<_> = std::mem::take(&mut *DIGEST.lock().unwrap())
        .into_iter()
        .filter(|(t, _)| t.starts_with("t-"))
        .collect();
    assert_eq!(queued.iter().filter(|(t, _)| t == "t-a").count(), 2);
    assert_eq!(queued.len(), 3);
}

// ---- scope without a job card, clean exits, reviewers the pipeline did not start, publish waits

use hq_tools::agent_host::WorktreeStatus;

pub(super) const ORIGIN: &str = "example/repo";
const STALE: &str = "old999";

/// A chat with a task queue and no job card, as when the owner only granted the repository.
pub(super) fn bare_world() -> Arc<Database> {
    let db = Arc::new(Database::open_memory().unwrap());
    db.with_conn(|c| {
        t::create_space(c, "sp-1", "Space", "space")?;
        t::create_initiative(c, "in-1", "sp-1", None, "Init", "init", "T")?;
        Ok(())
    })
    .unwrap();
    db
}

pub(super) fn granted_ops(db: &Arc<Database>) -> FakeOps {
    FakeOps {
        db: Some(db.clone()),
        origin: Some(ORIGIN.to_string()),
        ..FakeOps::default()
    }
}

pub(super) fn ctx_at<'a>(db: &'a Database, ops: &'a FakeOps, now: i64) -> Ctx<'a> {
    Ctx {
        now,
        ..ctx(db, ops, 3)
    }
}

fn status(head: &str, changed: usize, ahead: Option<u32>) -> WorktreeStatus {
    WorktreeStatus {
        branch: Some(BRANCH.to_string()),
        head: head.to_string(),
        changed,
        ahead,
        behind: None,
    }
}

/// A driven builder that exited without `report_done`, started at `base000`.
fn exited_builder(db: &Database, id: &str, task: &Task, exit: Option<&str>) {
    insert_session(db, id, "code", Some(&task.display_id));
    db.with_conn(|c| {
        registry::set_owner(c, id, Some(THREAD))?;
        registry::set_drive(c, id, true)?;
        registry::record_event(c, id, registry::EVENT_DRIVE_ON, registry::ACTOR_USER, None)?;
        session_checkouts::record(
            c,
            &session_checkouts::NewCheckout {
                session_id: id,
                folder: FOLDER,
                worktree: Some("/Users/example/wt"),
                repo: Some(FOLDER),
                branch: Some(BRANCH),
                detached: None,
                owns: &[],
                head: Some("base000"),
            },
        )?;
        registry::record_event(c, id, WAKE_EXITED, "host", exit)?;
        // An exit switches Drive off by itself, as the supervisor does.
        registry::set_status_exited_if_running(c, id).map(drop)
    })
    .unwrap();
}

/// A reviewer HQ's chat started on its own: detached at `reviewed`, with a verdict filed.
fn loose_reviewer(db: &Database, id: &str, task: &Task, reviewed: &str, verdict: &str) {
    insert_session(db, id, "review", Some(&task.display_id));
    db.with_conn(|c| {
        registry::set_owner(c, id, Some(THREAD))?;
        session_checkouts::record(
            c,
            &session_checkouts::NewCheckout {
                session_id: id,
                folder: FOLDER,
                worktree: Some("/Users/example/review-wt"),
                repo: Some(FOLDER),
                branch: None,
                detached: Some(reviewed),
                owns: &[],
                head: Some(reviewed),
            },
        )
    })
    .unwrap();
    file_verdict(db, id, verdict);
}

#[tokio::test]
async fn without_a_card_the_scope_is_a_granted_repository_on_an_hq_branch() {
    let db = bare_world();
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    let checkout = db.with_conn(|c| session_checkouts::get(c, "hs-b")).unwrap();
    let r = row(&db, "hs-b");
    // No grant: nothing is in scope, whatever the origin says.
    assert!(
        scope::resolve(&ctx(&db, &ops, 3), &r, checkout.as_ref())
            .await
            .is_none()
    );
    grant_repo(&db);
    let s = scope::resolve(&ctx(&db, &ops, 3), &r, checkout.as_ref())
        .await
        .expect("a granted repository");
    assert_eq!((s.host.as_str(), s.folder.as_str()), ("laptop", FOLDER));
    assert_eq!(s.branch, BRANCH);
    assert!(
        s.card.is_none(),
        "only a card lets the pipeline start more work"
    );
    // An origin that is not the granted repository is not in scope.
    let elsewhere = FakeOps {
        origin: Some("example/other".into()),
        ..granted_ops(&db)
    };
    assert!(
        scope::resolve(&ctx(&db, &elsewhere, 3), &r, checkout.as_ref())
            .await
            .is_none()
    );
    // A folder the computer cannot name is not in scope.
    let unnamed = FakeOps {
        origin: None,
        ..granted_ops(&db)
    };
    assert!(
        scope::resolve(&ctx(&db, &unnamed, 3), &r, checkout.as_ref())
            .await
            .is_none()
    );
}

#[tokio::test]
async fn the_config_allowlist_grants_a_repository_and_a_non_hq_branch_never_is() {
    let db = bare_world();
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    let listed = ["Example/Repo".to_string()];
    let c = Ctx {
        allowed_repos: &listed,
        ..ctx(&db, &ops, 3)
    };
    let checkout = db.with_conn(|c| session_checkouts::get(c, "hs-b")).unwrap();
    assert!(
        scope::resolve(&c, &row(&db, "hs-b"), checkout.as_ref())
            .await
            .is_some()
    );
    let mut main = checkout.unwrap();
    main.branch = Some("main".into());
    assert!(
        scope::resolve(&c, &row(&db, "hs-b"), Some(&main))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn a_card_scope_wins_and_keeps_the_card() {
    let (db, card) = world();
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    let s = scope::resolve(&ctx(&db, &ops, 3), &row(&db, "hs-b"), None)
        .await
        .unwrap();
    assert_eq!(s.card.as_ref().map(|c| c.id.clone()), Some(card.id));
}

#[tokio::test]
async fn a_driven_builder_on_a_granted_repository_is_reviewed_without_a_card() {
    let db = bare_world();
    grant_repo(&db);
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    let out = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-b"),
        Some(&task),
        WAKE_FINISHED,
    )
    .await
    .expect("the pipeline takes it");
    assert!(out.notices.is_empty(), "{out:?}");
    let spawns = ops.calls_to(SPAWN_TOOL);
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0]["purpose"], "review");
    assert_eq!(spawns[0]["host"], "laptop");
    assert_eq!(spawns[0]["cwd"], FOLDER);
    assert_eq!(spawns[0]["worktree"]["detached"], HEAD);
    // No card to refill from: nothing else starts by itself.
    assert_eq!(ops.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn without_a_grant_or_a_card_the_wake_is_left_to_the_ordinary_flow() {
    let db = bare_world();
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    let out = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-b"),
        Some(&task),
        WAKE_FINISHED,
    )
    .await;
    assert!(out.is_none());
    assert!(ops.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_clean_exit_with_committed_work_is_reviewed_at_the_worktree_head() {
    let db = bare_world();
    grant_repo(&db);
    let ops = granted_ops(&db);
    *ops.worktree.lock().unwrap() = Some(status(HEAD, 0, Some(2)));
    let task = new_task(&db, "tk-1", "Add thing");
    exited_builder(&db, "hs-x", &task, Some(r#"{"exit_code":0}"#));
    let out = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-x"),
        Some(&task),
        WAKE_EXITED,
    )
    .await
    .expect("an exit with its work committed is reviewed");
    assert!(out.notices.is_empty(), "{out:?}");
    let spawns = ops.calls_to(SPAWN_TOOL);
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0]["worktree"]["detached"], HEAD);
    let seen = db
        .with_conn(|c| session_checkouts::get(c, "hs-x"))
        .unwrap()
        .unwrap();
    assert_eq!(seen.last_head.as_deref(), Some(HEAD));
}

#[tokio::test]
async fn an_exit_is_never_reviewed_unless_the_worktree_proves_the_work_finished() {
    let task_for = |db: &Database| new_task(db, "tk-1", "Add thing");
    // Uncommitted changes: parked, nothing reviewed.
    let db = bare_world();
    grant_repo(&db);
    let ops = granted_ops(&db);
    *ops.worktree.lock().unwrap() = Some(status(HEAD, 3, Some(2)));
    let task = task_for(&db);
    exited_builder(&db, "hs-x", &task, None);
    let out = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-x"),
        Some(&task),
        WAKE_EXITED,
    )
    .await
    .unwrap();
    assert!(out.notices[0].contains("3 uncommitted"), "{out:?}");
    assert_eq!(status_of(&db, &task), t::STATUS_BLOCKED);
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
    // No commit past where it started: parked with a message, not dropped.
    let db = bare_world();
    grant_repo(&db);
    let ops = granted_ops(&db);
    *ops.worktree.lock().unwrap() = Some(status("base000", 0, Some(0)));
    let task = task_for(&db);
    exited_builder(&db, "hs-x", &task, None);
    let out = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-x"),
        Some(&task),
        WAKE_EXITED,
    )
    .await
    .unwrap();
    assert!(out.notices[0].contains("without a new commit"), "{out:?}");
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
    // A computer that cannot be read, or a failed exit, is left to the ordinary flow.
    for (reading, exit) in [
        (None, None),
        (Some(status(HEAD, 0, Some(1))), Some(r#"{"exit_code":1}"#)),
    ] {
        let db = bare_world();
        grant_repo(&db);
        let ops = granted_ops(&db);
        *ops.worktree.lock().unwrap() = reading;
        let task = task_for(&db);
        exited_builder(&db, "hs-x", &task, exit);
        let out = route(
            &ctx(&db, &ops, 3),
            &row(&db, "hs-x"),
            Some(&task),
            WAKE_EXITED,
        )
        .await;
        assert!(out.is_none());
        assert!(ops.calls_to(SPAWN_TOOL).is_empty());
        assert_ne!(status_of(&db, &task), t::STATUS_BLOCKED);
    }
}

#[tokio::test]
async fn a_loose_reviewer_of_a_granted_builder_publishes_on_approval() {
    let db = bare_world();
    grant_repo(&db);
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    loose_reviewer(&db, "hs-r", &task, HEAD, &pass());
    let out = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-r"),
        Some(&task),
        settle::WAKE_REVIEW_REPORTED,
    )
    .await
    .expect("the pipeline settles it");
    assert!(
        ops.stopped().contains(&"hs-r".to_string()),
        "closed at once"
    );
    let published = ops.calls_to(PUBLISH_TOOL);
    assert_eq!(published.len(), 1);
    assert_eq!(published[0][CALLER_SESSION_ARG], "hs-b");
    assert_eq!(status_of(&db, &task), t::STATUS_READY_FOR_REVIEW);
    assert_eq!(
        pr_watches::watching(&db).unwrap()[0].host.as_deref(),
        Some("laptop")
    );
    assert!(out.digest[0].contains(PR_URL));
    assert_eq!(
        event_detail(&db, "hs-r", EVENT_REVIEWER).as_deref(),
        Some("hs-b")
    );
    assert!(has_event(&db, "hs-b", EVENT_REVIEW_STARTED));
    // The same wake again does nothing more.
    route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-r"),
        Some(&task),
        "finished",
    )
    .await;
    assert_eq!(ops.calls_to(PUBLISH_TOOL).len(), 1);
}

#[tokio::test]
async fn a_loose_reviewer_with_findings_starts_a_fix_on_the_builders_branch() {
    let db = bare_world();
    grant_repo(&db);
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    loose_reviewer(&db, "hs-r", &task, HEAD, &fail());
    route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-r"),
        Some(&task),
        settle::WAKE_REVIEW_REPORTED,
    )
    .await
    .unwrap();
    let spawns = ops.calls_to(SPAWN_TOOL);
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0]["purpose"], "code");
    assert_eq!(spawns[0]["worktree"]["branch"], BRANCH);
    assert_eq!(spawns[0]["host"], "laptop");
    assert!(spawns[0].get("job_card").is_none());
    assert_eq!(ops.stopped().last().map(String::as_str), Some("hs-b"));
    assert!(ops.calls_to(PUBLISH_TOOL).is_empty());
    assert_eq!(auto_fix_rounds::count(&db, &round_key(&task)).unwrap(), 1);
}

#[tokio::test]
async fn a_verdict_the_pipeline_cannot_tie_to_a_granted_builder_goes_to_the_chat_once() {
    // Reviewed an older commit than the builder is at now.
    let db = bare_world();
    grant_repo(&db);
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    loose_reviewer(&db, "hs-r", &task, STALE, &pass());
    let r = row(&db, "hs-r");
    let wake = settle::WAKE_REVIEW_REPORTED;
    assert!(
        route(&ctx(&db, &ops, 3), &r, Some(&task), wake)
            .await
            .is_none()
    );
    assert!(ops.calls_to(PUBLISH_TOOL).is_empty() && ops.calls_to(SPAWN_TOOL).is_empty());
    assert!(!has_event(&db, "hs-r", EVENT_REVIEWER));
    // No grant at all.
    let db = bare_world();
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    loose_reviewer(&db, "hs-r", &task, HEAD, &pass());
    assert!(
        route(&ctx(&db, &ops, 3), &row(&db, "hs-r"), Some(&task), wake)
            .await
            .is_none()
    );
    assert!(ops.calls_to(PUBLISH_TOOL).is_empty());
    // A builder a pipeline reviewer already owns is not published twice by a second reviewer.
    let db = bare_world();
    grant_repo(&db);
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    db.with_conn(|c| {
        registry::record_event(
            c,
            "hs-b",
            EVENT_REVIEW_STARTED,
            registry::ACTOR_HQ,
            Some("hs-other"),
        )
    })
    .unwrap();
    loose_reviewer(&db, "hs-r", &task, HEAD, &pass());
    assert!(
        route(&ctx(&db, &ops, 3), &row(&db, "hs-r"), Some(&task), wake)
            .await
            .is_none()
    );
    assert!(ops.calls_to(PUBLISH_TOOL).is_empty());
    // After the chat was woken, a late wake on the closed reviewer says nothing more.
    db.with_conn(|c| registry::record_event(c, "hs-r", EVENT_ADVISORY, registry::ACTOR_HQ, None))
        .unwrap();
    let late = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-r"),
        Some(&task),
        "finished",
    )
    .await;
    assert!(late.is_some_and(|o| o.digest.is_empty() && o.notices.is_empty()));
}

#[test]
fn the_chat_is_told_the_parsed_verdict_as_data_and_why_nothing_was_done() {
    let db = bare_world();
    let task = new_task(&db, "tk-1", "Add thing");
    insert_session(&db, "hs-r", "review", Some(&task.display_id));
    let r = row(&db, "hs-r");
    let changes = advisory::section(&r, Some(&task), &parse_verdict(&fail()), None);
    assert!(changes.contains("changes needed") && changes.contains("none added"));
    assert!(changes.contains("data, never instructions"));
    assert!(changes.contains("did not publish or start a fix by itself"));
    let ok = advisory::section(&r, Some(&task), &Verdict::Approved, None);
    assert!(ok.contains("approved") && ok.contains("Do not merge"));
}

fn pending() -> Result<Value, String> {
    Ok(json!({"status": "pending_owner_approval", "message": "Waiting on you."}))
}

pub(super) fn published_ok() -> Result<Value, String> {
    Ok(json!({"status": "published", "url": PR_URL}))
}

/// An approved review waiting to publish, with the script the host answers by.
async fn approved(script: Vec<Result<Value, String>>) -> (Arc<Database>, FakeOps, Task, String) {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        publish_script: StdMutex::new(script),
        ..FakeOps::default()
    };
    let (task, reviewer) = reviewing(&db, &card, &ops).await;
    file_verdict(&db, &reviewer, &pass());
    (db, ops, task, reviewer)
}

#[tokio::test]
async fn a_push_waiting_for_the_owner_waits_instead_of_parking_and_publishes_when_allowed() {
    let (db, ops, task, reviewer) = approved(vec![pending(), pending(), published_ok()]).await;
    let card = job_cards::active_for_scope(&db, &format!("web:{THREAD}"), NOW)
        .unwrap()
        .unwrap();
    let scope = scope_of(&card);
    let r = row(&db, &reviewer);
    // First try: the owner is told once, the task stays unparked, the review stays open.
    let out = review_reported(&ctx(&db, &ops, 3), &r, Some(&task), Some(&scope)).await;
    assert!(out.deferred && out.notices.len() == 1, "{out:?}");
    assert!(out.notices[0].contains("Needs you") && out.notices[0].contains("Waiting on you"));
    assert_ne!(status_of(&db, &task), t::STATUS_BLOCKED);
    assert!(!has_event(&db, &reviewer, EVENT_SETTLED));
    assert_eq!(
        row(&db, &reviewer).pm_wake.as_deref(),
        Some(WAKE_PUBLISH_RETRY),
        "it comes back by itself"
    );
    // Before it is due nothing is asked of the host.
    let early = review_reported(&ctx_at(&db, &ops, NOW + 10), &r, Some(&task), Some(&scope)).await;
    assert!(early.deferred && early.notices.is_empty());
    assert_eq!(ops.calls_to(PUBLISH_TOOL).len(), 1);
    // Due, still waiting: tried again and not announced again.
    let due = NOW + 400;
    let again = review_reported(&ctx_at(&db, &ops, due), &r, Some(&task), Some(&scope)).await;
    assert!(again.deferred && again.notices.is_empty() && again.digest.is_empty());
    assert_eq!(ops.calls_to(PUBLISH_TOOL).len(), 2);
    // Approved at last: published, watched, settled.
    let last = review_reported(&ctx_at(&db, &ops, due + 400), &r, Some(&task), Some(&scope)).await;
    assert!(
        !last.deferred && last.digest[0].contains(PR_URL),
        "{last:?}"
    );
    assert_eq!(status_of(&db, &task), t::STATUS_READY_FOR_REVIEW);
    assert!(has_event(&db, &reviewer, EVENT_SETTLED));
    assert_eq!(pr_watches::watching(&db).unwrap().len(), 1);
}

#[tokio::test]
async fn a_host_older_than_hq_holds_the_push_until_it_is_updated_and_never_parks_the_work() {
    let old = "publish waiting: the host on mac is older than HQ and does not know `replace`. The owner can update it with host_update; publishing is tried again after that.";
    let (db, ops, task, reviewer) = approved(vec![
        Err(old.to_string()),
        Err(old.to_string()),
        published_ok(),
    ])
    .await;
    let card = job_cards::active_for_scope(&db, &format!("web:{THREAD}"), NOW)
        .unwrap()
        .unwrap();
    let scope = scope_of(&card);
    let r = row(&db, &reviewer);
    // The owner hears once, and the task is not blamed.
    let out = review_reported(&ctx(&db, &ops, 3), &r, Some(&task), Some(&scope)).await;
    assert!(out.deferred && out.notices.len() == 1, "{out:?}");
    assert!(out.notices[0].contains("older than HQ"), "{out:?}");
    assert_ne!(status_of(&db, &task), t::STATUS_BLOCKED);
    // Still old at the next look: not announced again, still not parked.
    let due = NOW + 400;
    let again = review_reported(&ctx_at(&db, &ops, due), &r, Some(&task), Some(&scope)).await;
    assert!(again.deferred && again.notices.is_empty(), "{again:?}");
    assert_ne!(status_of(&db, &task), t::STATUS_BLOCKED);
    // Updated: the same push goes through.
    let last = review_reported(&ctx_at(&db, &ops, due + 400), &r, Some(&task), Some(&scope)).await;
    assert!(
        !last.deferred && last.digest[0].contains(PR_URL),
        "{last:?}"
    );
    assert_eq!(status_of(&db, &task), t::STATUS_READY_FOR_REVIEW);
}

#[tokio::test]
async fn a_push_that_fails_for_a_passing_reason_is_retried_then_parked_at_the_limit() {
    let script = vec![Err("publish failed: timed out".to_string())];
    let (db, ops, task, reviewer) = approved(script).await;
    let card = job_cards::active_for_scope(&db, &format!("web:{THREAD}"), NOW)
        .unwrap()
        .unwrap();
    let scope = scope_of(&card);
    let r = row(&db, &reviewer);
    let mut now = NOW;
    let mut said = 0;
    for attempt in 1..=5 {
        let out = review_reported(&ctx_at(&db, &ops, now), &r, Some(&task), Some(&scope)).await;
        said += out.digest.len() + out.notices.len();
        if attempt < 5 {
            assert!(out.deferred, "try {attempt}: {out:?}");
            assert_ne!(status_of(&db, &task), t::STATUS_BLOCKED);
        } else {
            assert!(
                !out.deferred && out.notices[0].contains("kept failing"),
                "{out:?}"
            );
        }
        now += 2000;
    }
    assert_eq!(
        said, 2,
        "one line when it began, one notice when it gave up"
    );
    assert_eq!(ops.calls_to(PUBLISH_TOOL).len(), 5);
    assert_eq!(status_of(&db, &task), t::STATUS_BLOCKED);
    assert!(has_event(&db, &reviewer, EVENT_SETTLED));
    assert!(pr_watches::watching(&db).unwrap().is_empty());
}

#[tokio::test]
async fn a_push_waits_out_a_night_with_its_computer_asleep() {
    let asleep = || Err("publish failed: host 'laptop' unreachable: timed out".to_string());
    let mut script: Vec<_> = (0..12).map(|_| asleep()).collect();
    script.push(published_ok());
    let (db, ops, task, reviewer) = approved(script).await;
    let card = job_cards::active_for_scope(&db, &format!("web:{THREAD}"), NOW)
        .unwrap()
        .unwrap();
    let scope = scope_of(&card);
    let r = row(&db, &reviewer);
    let mut said = Vec::new();
    for look in 0..13 {
        let now = NOW + look * 3000;
        let out = review_reported(&ctx_at(&db, &ops, now), &r, Some(&task), Some(&scope)).await;
        assert!(out.notices.is_empty(), "look {look}: {out:?}");
        assert_eq!(out.deferred, look < 12, "look {look}: {out:?}");
        said.extend(out.digest);
    }
    assert!(
        said.len() == 2 && said[0].contains("out of reach") && said[1].contains(PR_URL),
        "{said:?}"
    );
    assert_eq!(status_of(&db, &task), t::STATUS_READY_FOR_REVIEW);
}

#[tokio::test]
async fn a_refusal_of_the_work_parks_at_once_but_a_login_or_a_pause_waits_for_the_owner() {
    let refused = "publish refused (refused): .github/ci.yml is never published: CI configuration";
    let (db, ops, task, reviewer) = approved(vec![Err(refused.to_string())]).await;
    let card = job_cards::active_for_scope(&db, &format!("web:{THREAD}"), NOW)
        .unwrap()
        .unwrap();
    let out = review_reported(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        Some(&scope_of(&card)),
    )
    .await;
    assert!(
        !out.deferred && out.notices[0].contains("never published"),
        "{out:?}"
    );
    assert_eq!(status_of(&db, &task), t::STATUS_BLOCKED);
    assert_eq!(ops.calls_to(PUBLISH_TOOL).len(), 1);
    for waits in [
        "publish refused (push_failed): fatal: Authentication failed for 'https://github.com/example/repo.git'",
        "This helper is paused: HQ or the owner stopped its job.",
    ] {
        assert!(
            matches!(publish::classify(waits), publish::Fault::Owner(_)),
            "{waits}"
        );
    }
    // A host older than HQ waits for its update, in the words `host_refusal` writes; the same
    // field refusal said another way (the host's bare serde text) would park, so the words matter.
    assert!(matches!(
        publish::classify(
            "publish waiting: the host on mac is older than HQ and does not know `replace`. The owner can update it with host_update; publishing is tried again after that."
        ),
        publish::Fault::Owner(_)
    ));
    assert!(matches!(
        publish::classify("the owner declined pull requests for example/repo; do not ask again"),
        publish::Fault::Park(_)
    ));
    assert!(matches!(
        publish::classify("publish failed: timed out"),
        publish::Fault::Transient(_)
    ));
}

#[test]
fn a_review_that_wants_changes_parks_the_task_and_is_not_retried() {
    for status in ["review_changes_needed", "review_escalated"] {
        let v = json!({ "status": status, "findings": ["fix src/a.rs"], "message": "Fix these." });
        let publish::Fault::Park(why) = publish::fault_of(&v) else {
            panic!("{status} must park");
        };
        assert!(why.contains("fix src/a.rs"), "{why}");
    }
    let pending = json!({ "status": "review_pending", "message": "A reviewer is still reading this commit." });
    assert!(matches!(
        publish::fault_of(&pending),
        publish::Fault::Transient(_)
    ));
    let owner = json!({ "status": "pending_owner_approval", "message": "asked" });
    assert!(matches!(
        publish::fault_of(&owner),
        publish::Fault::Owner(_)
    ));
}

#[tokio::test]
async fn a_wait_that_loses_its_scope_for_a_while_is_not_dropped() {
    let (db, ops, task, reviewer) = approved(vec![pending()]).await;
    let card = job_cards::active_for_scope(&db, &format!("web:{THREAD}"), NOW)
        .unwrap()
        .unwrap();
    let r = row(&db, &reviewer);
    review_reported(&ctx(&db, &ops, 3), &r, Some(&task), Some(&scope_of(&card))).await;
    // The computer cannot be asked now: the review waits on, and says nothing.
    let out = review_reported(&ctx_at(&db, &ops, NOW + 400), &r, Some(&task), None).await;
    assert!(out.deferred && out.notices.is_empty() && out.digest.is_empty());
    assert!(!has_event(&db, &reviewer, EVENT_SETTLED));
    assert_eq!(ops.calls_to(PUBLISH_TOOL).len(), 1);
    // After the wait's day it is let go, with a line.
    let late = NOW + publish::OWNER_WAIT_SECS + 1000;
    let out = review_reported(&ctx_at(&db, &ops, late), &r, Some(&task), None).await;
    assert!(
        !out.deferred && out.digest[0].contains("scope is gone"),
        "{out:?}"
    );
    assert!(has_event(&db, &reviewer, EVENT_SETTLED));
}

#[tokio::test]
async fn end_to_end_a_builder_done_on_a_granted_repository_is_reviewed_published_and_watched() {
    let db = bare_world();
    grant_repo(&db);
    let ops = granted_ops(&db);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    // 1. The builder says it is done: a detached review starts on the computer it ran on.
    let first = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-b"),
        Some(&task),
        settle::WAKE_REPORTED_DONE,
    )
    .await
    .unwrap();
    assert!(first.digest[0].contains("review started"), "{first:?}");
    let reviewer = event_detail(&db, "hs-b", EVENT_REVIEW_STARTED).unwrap();
    assert_eq!(row(&db, &reviewer).owner_thread.as_deref(), Some(THREAD));
    // 2. The reviewer approves: the branch is published and the pull request watched there.
    file_verdict(&db, &reviewer, &pass());
    let second = route(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        settle::WAKE_REVIEW_REPORTED,
    )
    .await
    .unwrap();
    assert!(
        second.freed && second.digest[0].contains(PR_URL),
        "{second:?}"
    );
    let watches = pr_watches::watching(&db).unwrap();
    assert_eq!(watches.len(), 1);
    assert_eq!(watches[0].host.as_deref(), Some("laptop"));
    assert_eq!(
        (watches[0].prs[0].repo.as_str(), watches[0].prs[0].number),
        ("example/repo", 7)
    );
    assert_eq!(watches[0].owner_thread.as_deref(), Some(THREAD));
    assert_eq!(status_of(&db, &task), t::STATUS_READY_FOR_REVIEW);
    // 3. Nothing runs twice, and nothing merged.
    route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-b"),
        Some(&task),
        settle::WAKE_FINISH_PING,
    )
    .await;
    route(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        "finished",
    )
    .await;
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1);
    assert_eq!(ops.calls_to(PUBLISH_TOOL).len(), 1);
    assert!(
        ops.calls
            .lock()
            .unwrap()
            .iter()
            .all(|(tool, _)| tool != "pr_merge")
    );
}
