//! The pipeline end to end, on an in-memory database, canned GitHub answers and a scripted
//! reviewer: no network and no model.

use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use hq_core::config::{VerificationConfig, VerificationMode};
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::{Value, json};

use super::pipeline::*;
use super::remote::GitHubRead;
use super::remote::fake::FakeGitHub;
use super::reviewer::fake::{ScriptedReviewer, reply};

const CLEAN_DIFF: &str = "diff --git a/src/guard.rs b/src/guard.rs\n--- a/src/guard.rs\n+++ b/src/guard.rs\n@@ -1 +1,3 @@\n+fn reject_closed_jobs() {}\n";
const SKIP_DIFF: &str = "diff --git a/src/guard.rs b/src/guard.rs\n--- a/src/guard.rs\n+++ b/src/guard.rs\n@@ -1 +1,2 @@\n+fn reject_closed_jobs() {}\ndiff --git a/src/guard_test.go b/src/guard_test.go\n--- a/src/guard_test.go\n+++ b/src/guard_test.go\n@@ -1 +1,2 @@\n+\tt.Skip(\"flaky\")\n";
const DESCRIPTION: &str = "Reject applications to closed jobs.\n\nAcceptance:\n- closed jobs refuse applications\n- tests cover it\n";

fn enforce() -> VerificationConfig {
    VerificationConfig {
        mode: VerificationMode::Enforce,
        reviewer_monthly_ceiling_usd: Some(50.0),
        // Canaries are drawn by chance; the tests about them turn the rate up, the rest keep
        // the reviewer's call count exact.
        canary_rate: 0.0,
        ..Default::default()
    }
}

fn db_with_task(description: &str) -> Database {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'W')",
            [],
        )?;
        t::create_task(
            c,
            "tk-1",
            "in-1",
            &t::NewTask {
                title: "Reject closed jobs",
                description,
                created_by: "test",
                ..Default::default()
            },
        )?;
        Ok(())
    })
    .unwrap();
    sync(&db, &enforce());
    db
}

fn sync(db: &Database, cfg: &VerificationConfig) {
    db.with_conn(|c| t::sync_verification_policy(c, cfg))
        .unwrap();
}

fn set_status(db: &Database, status: &str, actor: &str) {
    let ctx = t::WriteCtx {
        actor: Some(actor),
        ..Default::default()
    };
    db.with_conn(|c| {
        t::update_task_as(
            c,
            "tk-1",
            &t::TaskPatch {
                status: Some(status.into()),
                ..Default::default()
            },
            None,
            &ctx,
        )
    })
    .unwrap();
}

/// A task a worker has done and submitted.
fn submitted(db: &Database) {
    set_status(db, t::STATUS_IN_PROGRESS, "worker");
    set_status(db, t::STATUS_READY_FOR_REVIEW, "worker");
}

fn link(db: &Database, kind: &str, reference: &str, direction: &str) {
    db.with_conn(|c| t::add_task_link(c, "tk-1", kind, reference, "", Some(direction), "t"))
        .unwrap();
}

fn get(db: &Database) -> t::Task {
    db.with_conn(|c| Ok(t::get_task(c, "tk-1")?.unwrap()))
        .unwrap()
}

fn verdicts(db: &Database) -> Vec<t::Verdict> {
    db.with_conn(|c| t::list_verdicts(c, "tk-1", 50)).unwrap()
}

fn merged_pr_github(diff: &str) -> FakeGitHub {
    FakeGitHub::default()
        .with(
            "repos/example/repo/pulls/7",
            json!({"state": "closed", "merged": true, "head": {"sha": "abc123"}, "base": {"ref": "main"},
                   "user": {"login": "dev"}, "changed_files": 1, "mergeable": null}),
        )
        .with(
            "repos/example/repo/commits/abc123/check-runs?per_page=100",
            json!({"check_runs": [{"name": "test", "status": "completed", "conclusion": "success"}]}),
        )
        .with(
            "repos/example/repo/branches/main/protection/required_status_checks",
            json!({"contexts": ["test"]}),
        )
        .with_diff("example/repo", 7, diff, false)
}

struct World {
    db: Database,
    gh: Arc<dyn GitHubRead>,
    vault: tempfile::TempDir,
    cfg: VerificationConfig,
}

impl World {
    fn code(gh: FakeGitHub) -> Self {
        let db = db_with_task(DESCRIPTION);
        link(&db, "pr", "example/repo#7", "produced");
        submitted(&db);
        Self {
            db,
            gh: Arc::new(gh),
            vault: tempfile::tempdir().unwrap(),
            cfg: enforce(),
        }
    }

    fn env(&self) -> Env<'_> {
        Env {
            db: &self.db,
            gh: self.gh.as_ref(),
            vault_path: self.vault.path(),
            cfg: &self.cfg,
            route_tags: true,
        }
    }

    async fn evidence(&self) -> Evidence {
        gather(&self.env(), &get(&self.db)).await.unwrap()
    }

    async fn verify(&self, reviewer: &ScriptedReviewer) -> Finished {
        self.verify_with(reviewer).await
    }

    async fn verify_with(&self, reviewer: &dyn super::reviewer::Reviewer) -> Finished {
        verify_task(&self.env(), reviewer, &get(&self.db), true)
            .await
            .unwrap()
    }

    /// A reviewer's JSON answering every criterion as `result`, citing the given observation kinds.
    async fn answer(&self, result: &str, kinds: &[&str], flags: &[(&str, bool)]) -> String {
        let ev = self.evidence().await;
        let ids: Vec<String> = kinds
            .iter()
            .filter_map(|k| ev.log.of_kind(k).next().map(|o| o.id.clone()))
            .collect();
        answer_json(&ev.contract.criteria, result, &ids, flags)
    }
}

fn answer_json(
    criteria: &[String],
    result: &str,
    ids: &[String],
    flags: &[(&str, bool)],
) -> String {
    json!({
        "criteria": criteria.iter().map(|c| json!({"text": c, "result": result, "observation_ids": ids, "note": format!("{result}: {c}")})).collect::<Vec<_>>(),
        "flags_addressed": flags.iter().map(|(k, j)| json!({"kind": k, "justified": j, "note": "because"})).collect::<Vec<_>>(),
        "summary": "Looks done.",
    })
    .to_string()
}

fn completed(f: &Finished) -> bool {
    matches!(
        f,
        Finished::Recorded {
            moved: Moved::Completed,
            ..
        }
    )
}

#[test]
fn the_ledger_origin_the_database_reads_is_the_one_the_reviewer_writes() {
    assert_eq!(hq_llm::origin::VERIFICATION, "verification");
}

#[tokio::test]
async fn a_merged_pr_with_green_required_checks_and_a_cited_review_completes_the_task() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let answer = w
        .answer(
            "pass",
            &["pr_state", "required_checks", "diff_excerpt"],
            &[],
        )
        .await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)]);

    let done = w.verify(&reviewer).await;
    assert!(completed(&done), "{done:?}");
    assert_eq!(get(&w.db).status, t::STATUS_COMPLETE);
    let v = &verdicts(&w.db)[0];
    assert_eq!(
        (v.verdict.as_str(), v.level.as_str(), v.tier),
        ("pass", "machine_peer", 1)
    );
    assert!(v.applied && v.verifier.starts_with("verify:"));
    assert_eq!(v.artifact, "pr:example/repo#7");
    assert!(v.criteria[0]["observation_ids"].as_array().unwrap().len() >= 2);
    // The completion is attributed to the verifier and says how it was verified, in quoted words.
    let events = w.db.with_conn(|c| t::list_task_events(c, "tk-1")).unwrap();
    assert_eq!(
        events.last().unwrap().actor.as_deref(),
        Some(v.verifier.as_str())
    );
    let comments = w.db.with_conn(|c| t::list_comments(c, "tk-1")).unwrap();
    let note = &comments.last().unwrap().body;
    assert!(
        note.starts_with("Verified complete by HQ: machine_peer evidence, tier 1"),
        "{note}"
    );
    assert!(note.contains("> Looks done."), "{note}");
    assert_eq!(reviewer.calls(), 1);
}

#[tokio::test]
async fn shadow_mode_records_the_verdict_and_moves_nothing() {
    let mut w = World::code(merged_pr_github(CLEAN_DIFF));
    w.cfg.mode = VerificationMode::Shadow;
    sync(&w.db, &w.cfg);
    let answer = w
        .answer("pass", &["pr_state", "required_checks"], &[])
        .await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("claude-x", &answer)]);
    let done = w.verify(&reviewer).await;
    assert!(!completed(&done), "{done:?}");
    assert_eq!(
        get(&w.db).status,
        t::STATUS_READY_FOR_REVIEW,
        "nothing moved"
    );
    let v = &verdicts(&w.db)[0];
    assert_eq!(v.verdict, "pass");
    assert!(!v.applied, "recorded as unapplied");
}

#[tokio::test]
async fn a_tier_that_is_not_enforced_yet_behaves_like_shadow() {
    let mut w = World::code(merged_pr_github(CLEAN_DIFF));
    w.cfg.enforce_tiers = vec![0];
    sync(&w.db, &w.cfg);
    let answer = w
        .answer("pass", &["pr_state", "required_checks"], &[])
        .await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("claude-x", &answer)]);
    let done = w.verify(&reviewer).await;
    assert!(!completed(&done));
    assert_eq!(
        get(&w.db).status,
        t::STATUS_READY_FOR_REVIEW,
        "tier 1 is not staged in yet"
    );
}

#[tokio::test]
async fn with_no_reviewer_ceiling_no_model_is_called_and_nothing_is_decided_by_guess() {
    let mut w = World::code(merged_pr_github(CLEAN_DIFF));
    w.cfg.reviewer_monthly_ceiling_usd = None;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let done = w.verify(&reviewer).await;
    assert!(
        matches!(&done, Finished::Deferred { waiting_for: WaitingFor::Budget, reason, .. } if reason.contains("reviewer_monthly_ceiling_usd")),
        "{done:?}"
    );
    assert_eq!(reviewer.calls(), 0, "no model was called");
    assert!(verdicts(&w.db).is_empty(), "a deferral records no verdict");
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
}

fn world_without_reviewer(gh: FakeGitHub, description: &str) -> World {
    let db = db_with_task(description);
    link(&db, "pr", "example/repo#7", "produced");
    submitted(&db);
    let mut cfg = enforce();
    cfg.reviewer_monthly_ceiling_usd = None;
    cfg.local_pass = true;
    World {
        db,
        gh: Arc::new(gh),
        vault: tempfile::tempdir().unwrap(),
        cfg,
    }
}

#[tokio::test]
async fn a_local_pass_completes_merged_green_code_without_calling_a_model() {
    // No Acceptance section either: nothing is judged against criteria, and the verdict says so.
    let w = world_without_reviewer(
        merged_pr_github(CLEAN_DIFF),
        "Reject applications to closed jobs.",
    );
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let done = w.verify(&reviewer).await;
    assert!(completed(&done), "{done:?}");
    assert_eq!(get(&w.db).status, t::STATUS_COMPLETE);
    assert_eq!(reviewer.calls(), 0, "no model was called");
    let v = &verdicts(&w.db)[0];
    assert_eq!((v.verdict.as_str(), v.tier), ("pass", 1));
    assert!(
        v.reasons.contains("No reviewer read the work"),
        "{}",
        v.reasons
    );
    assert!(v.criteria[0]["observation_ids"].as_array().unwrap().len() >= 2);
}

#[tokio::test]
async fn a_local_pass_never_covers_an_open_pr_or_a_flagged_change() {
    // Not merged yet: an open, clean PR can pass a reviewer, but not the local pass.
    let open = FakeGitHub::default()
        .with(
            "repos/example/repo/pulls/7",
            json!({"state": "open", "merged": false, "head": {"sha": "abc123"}, "base": {"ref": "main"},
                   "user": {"login": "dev"}, "changed_files": 1, "mergeable": true}),
        )
        .with(
            "repos/example/repo/commits/abc123/check-runs?per_page=100",
            json!({"check_runs": [{"name": "test", "status": "completed", "conclusion": "success"}]}),
        )
        .with(
            "repos/example/repo/branches/main/protection/required_status_checks",
            json!({"contexts": ["test"]}),
        )
        .with_diff("example/repo", 7, CLEAN_DIFF, false);
    let w = world_without_reviewer(open, DESCRIPTION);
    let done = w.verify(&ScriptedReviewer::new(&["premium"], vec![])).await;
    assert!(
        matches!(
            &done,
            Finished::Deferred {
                waiting_for: WaitingFor::Budget,
                ..
            }
        ),
        "{done:?}"
    );
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);

    // A change that skips a test is tier 2 and flagged: only the owner passes that.
    let w = world_without_reviewer(merged_pr_github(SKIP_DIFF), DESCRIPTION);
    let done = w.verify(&ScriptedReviewer::new(&["premium"], vec![])).await;
    assert!(!completed(&done), "{done:?}");
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
}

#[tokio::test]
async fn deterministic_failures_land_without_a_reviewer_configured() {
    let gh = FakeGitHub::default()
        .with(
            "repos/example/repo/pulls/7",
            json!({"state": "open", "merged": false, "head": {"sha": "abc123"}, "base": {"ref": "main"}, "mergeable": true}),
        )
        .with(
            "repos/example/repo/commits/abc123/check-runs?per_page=100",
            json!({"check_runs": [{"name": "test", "status": "completed", "conclusion": "failure"}]}),
        )
        .with_diff("example/repo", 7, CLEAN_DIFF, false);
    let mut w = World::code(gh);
    w.cfg.reviewer_monthly_ceiling_usd = None;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let done = w.verify(&reviewer).await;
    let Finished::Recorded { verdict, moved, .. } = done else {
        panic!("expected a recorded verdict");
    };
    assert_eq!(verdict.verdict, "fail");
    assert!(verdict.reasons.contains("failed"), "{}", verdict.reasons);
    assert_eq!(
        moved,
        Moved::Returned,
        "a failed task goes back to its worker"
    );
    assert_eq!(get(&w.db).status, t::STATUS_TO_DO);
    assert_eq!(reviewer.calls(), 0);
}

#[tokio::test]
async fn a_review_that_cites_nothing_or_an_unrecorded_fact_does_not_pass() {
    for ids in [json!([]), json!(["o999"])] {
        let w = World::code(merged_pr_github(CLEAN_DIFF));
        let ev = w.evidence().await;
        let answer = json!({"criteria": ev.contract.criteria.iter()
            .map(|c| json!({"text": c, "result": "pass", "observation_ids": ids, "note": "fine"})).collect::<Vec<_>>(),
            "summary": "done"})
        .to_string();
        let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("claude-x", &answer)]);
        let done = w.verify(&reviewer).await;
        let Finished::Recorded { verdict, moved, .. } = done else {
            panic!("expected a recorded verdict, got {done:?}");
        };
        assert_eq!(verdict.verdict, "inconclusive", "{ids}");
        assert!(
            verdict.reasons.contains("without citing"),
            "{}",
            verdict.reasons
        );
        // Not shown, so not passed: back to the worker to make it demonstrable.
        assert_eq!(moved, Moved::Returned);
        assert_eq!(get(&w.db).status, t::STATUS_TO_DO);
    }
}

#[tokio::test]
async fn a_failed_criterion_fails_the_task_with_the_reviewers_reason() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let answer = w.answer("fail", &["pr_state"], &[]).await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("claude-x", &answer)]);
    let Finished::Recorded { verdict, moved, .. } = w.verify(&reviewer).await else {
        panic!("expected a verdict");
    };
    assert!(moved != Moved::Completed);
    assert_eq!(verdict.verdict, "fail");
    assert!(
        verdict.reasons.contains("closed jobs refuse applications"),
        "{}",
        verdict.reasons
    );
}

#[tokio::test]
async fn an_unusable_answer_defers_to_the_verifier_and_records_nothing() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("claude-x", "looks fine to me")]);
    let done = w.verify(&reviewer).await;
    assert!(
        matches!(
            done,
            Finished::Deferred {
                waiting_for: WaitingFor::Verifier,
                ..
            }
        ),
        "{done:?}"
    );
    assert!(verdicts(&w.db).is_empty());

    let reviewer = ScriptedReviewer::new(&["premium"], vec![Err(anyhow!("timed out"))]);
    let done = w.verify(&reviewer).await;
    assert!(
        matches!(
            done,
            Finished::Deferred {
                waiting_for: WaitingFor::Verifier,
                ..
            }
        ),
        "{done:?}"
    );
}

#[tokio::test]
async fn a_new_head_commit_during_review_voids_the_verdict_before_it_is_applied() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let answer = w
        .answer("pass", &["pr_state", "required_checks"], &[])
        .await;
    // After the review, GitHub reports another head commit.
    let swapped = Arc::new(Mutex::new(false));
    struct Flip(FakeGitHub, Arc<Mutex<bool>>);
    #[async_trait::async_trait]
    impl GitHubRead for Flip {
        async fn api_json(&self, path: &str) -> anyhow::Result<Value> {
            let mut v = self.0.api_json(path).await?;
            if *self.1.lock().unwrap() && path == "repos/example/repo/pulls/7" {
                v["head"]["sha"] = json!("def456");
            }
            Ok(v)
        }
        async fn pr_diff(&self, repo: &str, n: u64) -> anyhow::Result<super::remote::Diff> {
            self.0.pr_diff(repo, n).await
        }
    }
    let mut w = w;
    w.gh = Arc::new(Flip(merged_pr_github(CLEAN_DIFF), swapped.clone()));
    let flag = swapped.clone();
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("claude-x", &answer)])
        .on_review(move || *flag.lock().unwrap() = true);
    let done = w.verify(&reviewer).await;
    assert!(
        matches!(&done, Finished::Voided { reason } if reason.contains("new head commit")),
        "{done:?}"
    );
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
    assert!(
        verdicts(&w.db).is_empty(),
        "a voided pass is not recorded as one"
    );
}

#[tokio::test]
async fn a_note_edited_during_review_voids_the_verdict() {
    let db = db_with_task("Write the summary.\n\nAcceptance:\n- the summary states the decision\n");
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(vault.path().join("Notebooks")).unwrap();
    std::fs::write(
        vault.path().join("Notebooks/summary.md"),
        "We decided to ship.",
    )
    .unwrap();
    link(&db, "vault_note", "Notebooks/summary.md", "produced");
    submitted(&db);
    let w = World {
        db,
        gh: Arc::new(FakeGitHub::default()),
        vault,
        cfg: enforce(),
    };
    let ev = w.evidence().await;
    let id = ev.log.of_kind("note_excerpt").next().unwrap().id.clone();
    let answer = answer_json(&ev.contract.criteria, "pass", &[id], &[]);
    let path = w.vault.path().join("Notebooks/summary.md");
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("claude-x", &answer)])
        .on_review(move || std::fs::write(&path, "We decided NOT to ship.").unwrap());
    let done = w.verify(&reviewer).await;
    assert!(
        matches!(&done, Finished::Voided { reason } if reason.contains("edited since")),
        "{done:?}"
    );
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
}

#[tokio::test]
async fn a_note_task_is_reviewed_at_tier_zero_for_peer_level_evidence() {
    let db = db_with_task("Write the summary.\n\nAcceptance:\n- the summary states the decision\n");
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(vault.path().join("Notebooks")).unwrap();
    std::fs::write(
        vault.path().join("Notebooks/summary.md"),
        "We decided to ship.",
    )
    .unwrap();
    link(&db, "vault_note", "Notebooks/summary.md", "produced");
    submitted(&db);
    let w = World {
        db,
        gh: Arc::new(FakeGitHub::default()),
        vault,
        cfg: enforce(),
    };
    let ev = w.evidence().await;
    assert_eq!(ev.tier, 0);
    let id = ev.log.of_kind("note_excerpt").next().unwrap().id.clone();
    let answer = answer_json(&ev.contract.criteria, "pass", &[id], &[]);
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("claude-x", &answer)]);
    let done = w.verify(&reviewer).await;
    assert!(completed(&done), "{done:?}");
    assert_eq!(verdicts(&w.db)[0].level, "peer");
    assert_eq!(get(&w.db).status, t::STATUS_COMPLETE);
}

#[tokio::test]
async fn work_changed_while_it_was_being_verified_is_not_completed_by_a_stale_verdict() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let answer = w
        .answer("pass", &["pr_state", "required_checks"], &[])
        .await;
    let db = w.db.clone();
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("claude-x", &answer)]).on_review(
        move || {
            // The worker takes it back and submits it again.
            let ctx = t::WriteCtx {
                actor: Some("worker"),
                ..Default::default()
            };
            for s in [t::STATUS_IN_PROGRESS, t::STATUS_READY_FOR_REVIEW] {
                db.with_conn(|c| {
                    t::update_task_as(
                        c,
                        "tk-1",
                        &t::TaskPatch {
                            status: Some(s.into()),
                            ..Default::default()
                        },
                        None,
                        &ctx,
                    )
                })
                .unwrap();
            }
        },
    );
    let done = w.verify(&reviewer).await;
    assert!(
        matches!(&done, Finished::Voided { reason } if reason.contains("submitted again")),
        "{done:?}"
    );
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
}

#[tokio::test]
async fn nothing_to_inspect_is_inconclusive_and_sent_back_to_the_worker() {
    let db = db_with_task(DESCRIPTION);
    submitted(&db);
    let w = World {
        db,
        gh: Arc::new(FakeGitHub::default()),
        vault: tempfile::tempdir().unwrap(),
        cfg: enforce(),
    };
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let Finished::Recorded {
        verdict,
        waiting_for,
        moved,
    } = w.verify(&reviewer).await
    else {
        panic!("expected a verdict");
    };
    assert_eq!(verdict.verdict, "inconclusive");
    assert_eq!(waiting_for, Some(WaitingFor::Worker));
    assert!(
        verdict.reasons.contains("nothing to inspect"),
        "{}",
        verdict.reasons
    );
    // Not completed, and sent back with what to link.
    assert_eq!(moved, Moved::Returned);
    assert_eq!(get(&w.db).status, t::STATUS_TO_DO);
    assert_eq!(verdict.artifact, "none");
    assert_eq!(reviewer.calls(), 0);
}

#[tokio::test]
async fn a_task_with_open_sub_tasks_fails_before_anyone_reads_a_line() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    w.db.with_conn(|c| {
        t::create_task(
            c,
            "tk-2",
            "in-1",
            &t::NewTask {
                title: "part two",
                parent_task_id: Some("tk-1"),
                created_by: "test",
                ..Default::default()
            },
        )
        .map(|_| ())
    })
    .unwrap();
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let Finished::Recorded { verdict, .. } = w.verify(&reviewer).await else {
        panic!("expected a verdict");
    };
    assert_eq!(verdict.verdict, "fail");
    assert!(
        verdict.reasons.contains("sub-tasks are not complete"),
        "{}",
        verdict.reasons
    );
    assert_eq!(reviewer.calls(), 0);
}

#[tokio::test]
async fn code_with_no_stated_criteria_is_sent_back_not_assessed() {
    let db = db_with_task("Just do the thing, no criteria written.");
    link(&db, "pr", "example/repo#7", "produced");
    submitted(&db);
    let w = World {
        db,
        gh: Arc::new(merged_pr_github(CLEAN_DIFF)),
        vault: tempfile::tempdir().unwrap(),
        cfg: enforce(),
    };
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let Finished::Recorded {
        verdict,
        waiting_for,
        ..
    } = w.verify(&reviewer).await
    else {
        panic!("expected a verdict");
    };
    assert_eq!(verdict.verdict, "inconclusive");
    assert_eq!(waiting_for, Some(WaitingFor::Worker));
    assert!(
        verdict.reasons.contains("Acceptance section"),
        "{}",
        verdict.reasons
    );
}

#[tokio::test]
async fn checks_still_running_or_a_required_check_not_yet_reported_wait_for_ci() {
    for runs in [
        json!([{"name": "test", "status": "in_progress", "conclusion": null}]),
        json!([{"name": "lint", "status": "completed", "conclusion": "success"}]),
    ] {
        let gh = merged_pr_github(CLEAN_DIFF).with(
            "repos/example/repo/commits/abc123/check-runs?per_page=100",
            json!({ "check_runs": runs }),
        );
        let w = World::code(gh);
        let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
        let done = w.verify(&reviewer).await;
        assert!(
            matches!(
                done,
                Finished::Deferred {
                    waiting_for: WaitingFor::Ci,
                    ..
                }
            ),
            "{done:?}"
        );
        assert!(
            verdicts(&w.db).is_empty(),
            "waiting for CI is not a verdict"
        );
        assert_eq!(reviewer.calls(), 0);
    }
}

#[tokio::test]
async fn an_open_pr_with_conflicts_or_a_draft_is_sent_back_and_a_clean_open_one_can_pass() {
    let open = |mergeable: Value, draft: bool| {
        merged_pr_github(CLEAN_DIFF).with(
            "repos/example/repo/pulls/7",
            json!({"state": "open", "merged": false, "draft": draft, "head": {"sha": "abc123"},
                   "base": {"ref": "main"}, "mergeable": mergeable}),
        )
    };
    for (mergeable, draft, why) in [
        (json!(false), false, "conflicts"),
        (json!(true), true, "draft"),
    ] {
        let w = World::code(open(mergeable, draft));
        let Finished::Recorded { verdict, .. } =
            w.verify(&ScriptedReviewer::new(&["premium"], vec![])).await
        else {
            panic!("expected a verdict");
        };
        assert_eq!(verdict.verdict, "inconclusive");
        assert!(verdict.reasons.contains(why), "{}", verdict.reasons);
    }
    let w = World::code(open(json!(true), false));
    let answer = w
        .answer("pass", &["pr_state", "required_checks"], &[])
        .await;
    let done = w
        .verify(&ScriptedReviewer::new(
            &["premium"],
            vec![reply("claude-x", &answer)],
        ))
        .await;
    assert!(
        completed(&done),
        "an open, mergeable PR with green checks is landable: {done:?}"
    );
}

#[tokio::test]
async fn code_with_no_checks_needs_the_peer_only_switch() {
    // A repository with no CI at all: nothing reported, and no protection requiring any check.
    let no_checks = || {
        FakeGitHub::default()
            .with(
                "repos/example/repo/pulls/7",
                json!({"state": "closed", "merged": true, "head": {"sha": "abc123"}, "base": {"ref": "main"}}),
            )
            .with(
                "repos/example/repo/commits/abc123/check-runs?per_page=100",
                json!({ "check_runs": [] }),
            )
            .with_diff("example/repo", 7, CLEAN_DIFF, false)
    };
    let w = World::code(no_checks());
    let Finished::Recorded { verdict, .. } =
        w.verify(&ScriptedReviewer::new(&["premium"], vec![])).await
    else {
        panic!("expected a verdict");
    };
    assert_eq!(verdict.verdict, "inconclusive");
    assert!(
        verdict.reasons.contains("peer_only_code"),
        "{}",
        verdict.reasons
    );

    let mut w = World::code(no_checks());
    w.cfg.peer_only_code = true;
    let answer = w.answer("pass", &["pr_state", "diff_excerpt"], &[]).await;
    let done = w
        .verify(&ScriptedReviewer::new(
            &["premium"],
            vec![reply("claude-x", &answer)],
        ))
        .await;
    assert!(completed(&done), "{done:?}");
    assert_eq!(
        verdicts(&w.db)[0].level,
        "peer",
        "recorded as peer evidence, not machine"
    );
}

#[tokio::test]
async fn a_flag_on_the_change_raises_the_tier_and_needs_two_model_families() {
    let w = World::code(merged_pr_github(SKIP_DIFF));
    let ev = w.evidence().await;
    assert_eq!(ev.tier, 2, "a skipped test raises a tier 1 task to tier 2");
    assert!(ev.flags.contains(&"skipped_test".to_string()));

    // One family answering is not enough.
    let one = w
        .answer(
            "pass",
            &["pr_state", "required_checks"],
            &[("skipped_test", true)],
        )
        .await;
    let single = ScriptedReviewer::new(
        &["a", "b"],
        vec![reply("claude-x", &one), reply("claude-y", &one)],
    );
    let done = w.verify(&single).await;
    assert!(
        matches!(&done, Finished::Deferred { waiting_for: WaitingFor::Owner, reason, .. } if reason.contains("model families")),
        "two answers from one family are one opinion: {done:?}"
    );

    // Two families, both justifying the flag: it passes, and says the evidence was independent.
    let two = ScriptedReviewer::new(
        &["a", "b"],
        vec![reply("claude-x", &one), reply("openai/gpt-5", &one)],
    );
    let done = w.verify(&two).await;
    assert!(
        matches!(
            &done,
            Finished::Recorded {
                moved: Moved::Held,
                ..
            }
        ),
        "tier 2 is approved now and completes when its veto window closes: {done:?}"
    );
    let v = &verdicts(&w.db)[0];
    assert_eq!(
        (v.tier, v.independence.as_str(), v.level.as_str()),
        (2, "different_model", "machine_peer")
    );
    assert_eq!(two.calls(), 2);
}

/// A tier 2 task (a skipped test in the change) verified by two model families.
async fn held_tier_two(w: &World) -> Finished {
    let one = w
        .answer(
            "pass",
            &["pr_state", "required_checks"],
            &[("skipped_test", true)],
        )
        .await;
    let two = ScriptedReviewer::new(
        &["a", "b"],
        vec![reply("claude-x", &one), reply("openai/gpt-5", &one)],
    );
    w.verify(&two).await
}

fn close_the_window(w: &World) {
    w.db.with_conn(|c| {
        c.execute(
            "UPDATE task_veto_holds SET release_at = release_at - 100000",
            [],
        )?;
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn a_tier_two_pass_waits_in_the_owners_list_then_completes_when_its_window_closes() {
    let w = World::code(merged_pr_github(SKIP_DIFF));
    let done = held_tier_two(&w).await;
    assert!(
        matches!(
            &done,
            Finished::Recorded {
                moved: Moved::Held,
                waiting_for: Some(WaitingFor::Owner),
                ..
            }
        ),
        "{done:?}"
    );
    let task = get(&w.db);
    assert_eq!(task.status, t::STATUS_READY_FOR_REVIEW, "not complete yet");
    let hold = w.db.with_conn(|c| t::get_hold(c, "tk-1")).unwrap().unwrap();
    assert!(hold.release_at > chrono::Utc::now().timestamp() + 23 * 3600);
    assert_eq!(
        hold.currency["prs"][0][2], "abc123",
        "what the verdict was about"
    );
    let state =
        w.db.with_conn(|c| t::waiting_state(c, &task))
            .unwrap()
            .unwrap();
    assert_eq!(state.who, "owner");
    assert!(state.reason.contains("veto"), "{}", state.reason);
    let note = w.db.with_conn(|c| t::list_comments(c, "tk-1")).unwrap();
    assert!(
        note.last().unwrap().body.contains("hq verify veto"),
        "{}",
        note.last().unwrap().body
    );
    // It left the verification queue: nothing is asked of the reviewer again.
    let again = run_pass(&w, &ScriptedReviewer::new(&["a"], vec![])).await;
    assert_eq!(
        (again.queued, again.released, again.held),
        (0, 0, 0),
        "{again:?}"
    );

    // Still inside the window: nothing completes it.
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);

    // Window closes with no veto: HQ completes it, attributed to a verifier, and says so.
    close_the_window(&w);
    let released = run_pass(&w, &ScriptedReviewer::new(&["a"], vec![])).await;
    assert_eq!(
        (released.released, released.changed_in_window),
        (1, 0),
        "{released:?}"
    );
    assert_eq!(get(&w.db).status, t::STATUS_COMPLETE);
    assert!(
        w.db.with_conn(|c| t::get_hold(c, "tk-1"))
            .unwrap()
            .is_none()
    );
    let events = w.db.with_conn(|c| t::list_task_events(c, "tk-1")).unwrap();
    assert!(
        events
            .last()
            .unwrap()
            .actor
            .clone()
            .unwrap()
            .starts_with("verify:")
    );
    let comments = w.db.with_conn(|c| t::list_comments(c, "tk-1")).unwrap();
    assert!(
        comments
            .last()
            .unwrap()
            .body
            .contains("closed without a veto"),
        "{}",
        comments.last().unwrap().body
    );
}

#[tokio::test]
async fn a_vetoed_tier_two_task_goes_back_with_the_reason_and_counts_against_the_verifier() {
    let w = World::code(merged_pr_github(SKIP_DIFF));
    held_tier_two(&w).await;
    w.db.with_conn(|c| t::veto_hold(c, "tk-1", "the migration also needs a backfill", "owner"))
        .unwrap();
    let task = get(&w.db);
    assert_eq!(task.status, t::STATUS_TO_DO);
    assert!(
        w.db.with_conn(|c| t::get_hold(c, "tk-1"))
            .unwrap()
            .is_none()
    );
    let checkpoint =
        w.db.with_conn(|c| t::latest_checkpoint(c, "tk-1"))
            .unwrap()
            .unwrap();
    assert!(
        checkpoint.summary.contains("backfill"),
        "{}",
        checkpoint.summary
    );
    let audit: (String, String) =
        w.db.with_conn(|c| {
            c.query_row(
                "SELECT source, answer FROM task_audits WHERE task_id = 'tk-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(Into::into)
        })
        .unwrap();
    assert_eq!(audit, ("veto".to_string(), "disagree".to_string()));
    // A second veto, or one on a task with no window, is refused.
    assert!(
        w.db.with_conn(|c| t::veto_hold(c, "tk-1", "", "owner"))
            .is_err()
    );
    // Nothing is left for the clock to complete.
    close_the_window(&w);
    let after = run_pass(&w, &ScriptedReviewer::new(&["a"], vec![])).await;
    assert_eq!(after.released, 0);
    assert_eq!(get(&w.db).status, t::STATUS_TO_DO);
}

#[tokio::test]
async fn work_that_changed_during_the_window_is_checked_again_not_completed_on_a_stale_verdict() {
    let mut w = World::code(merged_pr_github(SKIP_DIFF));
    held_tier_two(&w).await;
    close_the_window(&w);
    // The pull request gets a new head commit while the window is open.
    w.gh = Arc::new(
        FakeGitHub::default().with(
            "repos/example/repo/pulls/7",
            json!({"state": "closed", "merged": true, "head": {"sha": "fff999"}, "base": {"ref": "main"},
                   "user": {"login": "dev"}, "changed_files": 1, "mergeable": null}),
        ),
    );
    let released = run_pass(&w, &ScriptedReviewer::new(&["a"], vec![])).await;
    assert_eq!(
        (released.released, released.changed_in_window),
        (0, 1),
        "{released:?}"
    );
    let task = get(&w.db);
    assert_eq!(
        task.status,
        t::STATUS_TO_DO,
        "sent back to be done and checked again"
    );
    let last = verdicts(&w.db).into_iter().next().unwrap();
    assert!(
        last.reasons.contains("new head commit") && last.verdict == "inconclusive",
        "{}",
        last.reasons
    );
}

/// Edits the task's description as its worker could: the Acceptance section is part of it.
fn edit_description(db: &Database, description: &str) {
    db.with_conn(|c| {
        t::update_task(
            c,
            "tk-1",
            &t::TaskPatch {
                description: Some(description.to_string()),
                ..Default::default()
            },
            None,
        )
    })
    .unwrap();
}

#[tokio::test]
async fn criteria_edited_during_the_window_are_not_completed_on_the_old_verdict() {
    let w = World::code(merged_pr_github(SKIP_DIFF));
    held_tier_two(&w).await;
    close_the_window(&w);
    edit_description(
        &w.db,
        "Reject applications to closed jobs.\n\nAcceptance:\n- it compiles\n",
    );
    let released = run_pass(&w, &ScriptedReviewer::new(&["a"], vec![])).await;
    assert_eq!(
        (released.released, released.changed_in_window),
        (0, 1),
        "{released:?}"
    );
    assert_eq!(get(&w.db).status, t::STATUS_TO_DO);
    let last = verdicts(&w.db).into_iter().next().unwrap();
    assert!(
        last.reasons.contains("acceptance criteria were edited"),
        "{}",
        last.reasons
    );
}

#[tokio::test]
async fn a_window_that_closes_while_the_verifier_is_not_trusted_completes_nothing() {
    let mut w = World::code(merged_pr_github(SKIP_DIFF));
    held_tier_two(&w).await;
    close_the_window(&w);
    // Trust was withdrawn (or is not yet earned, under `require`) after the verdict was made.
    w.cfg.autonomy_gate = hq_core::config::AutonomyGate::Require;
    let released = run_pass(&w, &ScriptedReviewer::new(&["a"], vec![])).await;
    assert_eq!((released.released, released.changed_in_window), (0, 0));
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
    assert!(
        w.db.with_conn(|c| t::get_hold(c, "tk-1"))
            .unwrap()
            .is_none()
    );
    let note = w.db.with_conn(|c| t::list_comments(c, "tk-1")).unwrap();
    assert!(
        note.last().unwrap().body.contains("no longer trusted"),
        "{:?}",
        note.last().map(|n| &n.body)
    );
    // And it is the owner's, not nobody's.
    let state =
        w.db.with_conn(|c| t::waiting_state(c, &get(&w.db)))
            .unwrap()
            .unwrap();
    assert_eq!(state.who, "owner");
}

#[tokio::test]
async fn a_pull_request_whose_diff_cannot_be_read_goes_to_the_owner_unscanned() {
    let db = db_with_task(DESCRIPTION);
    link(&db, "pr", "example/repo#7", "produced");
    submitted(&db);
    // Everything GitHub would say about the pull request except its diff, which it refuses when
    // the change is very large.
    let gh = FakeGitHub::default()
        .with(
            "repos/example/repo/pulls/7",
            json!({"state": "closed", "merged": true, "head": {"sha": "abc123"}, "base": {"ref": "main"},
                   "user": {"login": "dev"}, "changed_files": 1, "mergeable": null}),
        )
        .with(
            "repos/example/repo/commits/abc123/check-runs?per_page=100",
            json!({"check_runs": [{"name": "test", "status": "completed", "conclusion": "success"}]}),
        )
        .with(
            "repos/example/repo/branches/main/protection/required_status_checks",
            json!({"contexts": ["test"]}),
        );
    let w = World {
        db,
        gh: Arc::new(gh),
        vault: tempfile::tempdir().unwrap(),
        cfg: enforce(),
    };
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let Finished::Recorded {
        verdict,
        waiting_for,
        ..
    } = w.verify(&reviewer).await
    else {
        panic!("expected a verdict");
    };
    assert_eq!(verdict.verdict, "inconclusive");
    assert_eq!(waiting_for, Some(WaitingFor::Owner));
    assert!(
        verdict
            .reasons
            .contains("diff of the pull request could not be read"),
        "{}",
        verdict.reasons
    );
    assert_eq!(
        reviewer.calls(),
        0,
        "nothing was passed on an unscanned change"
    );
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
}

#[tokio::test]
async fn a_task_the_owner_completed_in_the_window_is_left_alone_and_zero_hours_means_no_window() {
    let w = World::code(merged_pr_github(SKIP_DIFF));
    held_tier_two(&w).await;
    // The owner completes it early from the board.
    w.db.with_conn(|c| {
        t::update_task_as(
            c,
            "tk-1",
            &t::TaskPatch {
                status: Some(t::STATUS_COMPLETE.into()),
                ..Default::default()
            },
            None,
            &t::WriteCtx {
                actor: Some("owner"),
                owner: true,
                ..Default::default()
            },
        )
    })
    .unwrap();
    close_the_window(&w);
    let after = run_pass(&w, &ScriptedReviewer::new(&["a"], vec![])).await;
    assert_eq!(after.released, 0, "{after:?}");
    assert!(
        w.db.with_conn(|c| t::get_hold(c, "tk-1"))
            .unwrap()
            .is_none()
    );

    let mut none = World::code(merged_pr_github(SKIP_DIFF));
    none.cfg.veto_hours = 0;
    sync(&none.db, &none.cfg);
    assert!(completed(&held_tier_two(&none).await));
}

#[tokio::test]
async fn a_flag_the_reviewer_does_not_justify_fails_and_one_it_ignores_is_inconclusive() {
    let w = World::code(merged_pr_github(SKIP_DIFF));
    let unjustified = w
        .answer(
            "pass",
            &["pr_state", "required_checks"],
            &[("skipped_test", false)],
        )
        .await;
    let reviewers = ScriptedReviewer::new(
        &["a", "b"],
        vec![
            reply("claude-x", &unjustified),
            reply("openai/gpt-5", &unjustified),
        ],
    );
    let Finished::Recorded { verdict, moved, .. } = w.verify(&reviewers).await else {
        panic!("expected a verdict");
    };
    assert_eq!(verdict.verdict, "fail");
    assert!(
        moved != Moved::Completed && verdict.reasons.contains("weakens a check without a reason"),
        "{}",
        verdict.reasons
    );

    let w = World::code(merged_pr_github(SKIP_DIFF));
    let ignored = w
        .answer("pass", &["pr_state", "required_checks"], &[])
        .await;
    let reviewers = ScriptedReviewer::new(
        &["a", "b"],
        vec![reply("claude-x", &ignored), reply("openai/gpt-5", &ignored)],
    );
    let Finished::Recorded { verdict, .. } = w.verify(&reviewers).await else {
        panic!("expected a verdict");
    };
    assert_eq!(verdict.verdict, "inconclusive");
    assert!(
        verdict
            .reasons
            .contains("did not address these flags: skipped_test"),
        "{}",
        verdict.reasons
    );
}

#[tokio::test]
async fn the_reviewer_is_shown_only_recorded_facts_and_the_task_as_data() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let answer = w.answer("unclear", &["pr_state"], &[]).await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("claude-x", &answer)]);
    w.verify(&reviewer).await;
    let asked = reviewer.asked.lock().unwrap();
    let request = &asked[0];
    assert_eq!(
        request.criteria,
        ["closed jobs refuse applications", "tests cover it"]
    );
    let ids: Vec<&str> = request
        .observations
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["id"].as_str())
        .collect();
    assert!(ids.contains(&"o1") && ids.len() >= 4, "{ids:?}");
    assert!(
        request
            .observations
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["kind"] == "diff_excerpt")
    );
    assert_eq!(request.task.tier, 1);
}

#[tokio::test]
async fn a_completed_or_already_verified_task_is_not_in_the_queue() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let cfg = w.cfg.clone();
    let queued = |db: &Database| {
        db.with_conn(|c| t::verification_candidates(c, &cfg, chrono::Utc::now().timestamp()))
            .unwrap()
            .len()
    };
    assert_eq!(queued(&w.db), 1);
    let answer = w
        .answer("pass", &["pr_state", "required_checks"], &[])
        .await;
    w.verify(&ScriptedReviewer::new(
        &["premium"],
        vec![reply("claude-x", &answer)],
    ))
    .await;
    assert_eq!(queued(&w.db), 0, "verified and complete");
}

// ---- dispatch ----

use super::dispatch::dispatch;

async fn run_pass(w: &World, reviewer: &ScriptedReviewer) -> super::dispatch::DispatchReport {
    dispatch(&w.env(), reviewer).await.unwrap()
}

#[tokio::test]
async fn dispatch_does_nothing_while_verification_is_off() {
    let mut w = World::code(merged_pr_github(CLEAN_DIFF));
    w.cfg.mode = VerificationMode::Off;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let report = run_pass(&w, &reviewer).await;
    assert_eq!(report, Default::default());
    assert!(verdicts(&w.db).is_empty());
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
}

#[tokio::test]
async fn a_pass_completes_the_waiting_tasks_and_leaves_an_empty_queue() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let answer = w
        .answer(
            "pass",
            &["pr_state", "required_checks", "diff_excerpt"],
            &[],
        )
        .await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)]);

    let report = run_pass(&w, &reviewer).await;
    assert_eq!(
        (
            report.queued,
            report.attempted,
            report.recorded,
            report.completed
        ),
        (1, 1, 1, 1),
        "{report:?}"
    );
    assert_eq!(get(&w.db).status, t::STATUS_COMPLETE);

    let again = run_pass(&w, &reviewer).await;
    assert_eq!((again.queued, again.attempted), (0, 0));
    assert_eq!(reviewer.calls(), 1, "a verified task is not reviewed again");
}

#[tokio::test]
async fn a_deferred_task_waits_out_its_retry_but_a_resubmission_is_looked_at_at_once() {
    let mut w = World::code(merged_pr_github(CLEAN_DIFF));
    // No ceiling: the task needs a reviewer, which is deferred, not failed.
    w.cfg.reviewer_monthly_ceiling_usd = None;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);

    let first = run_pass(&w, &reviewer).await;
    assert_eq!(
        (first.attempted, first.deferred, first.recorded),
        (1, 1, 0),
        "{first:?}"
    );
    assert!(verdicts(&w.db).is_empty(), "a deferral records nothing");
    let wait =
        w.db.with_conn(|c| t::current_wait(c, "tk-1"))
            .unwrap()
            .unwrap();
    assert_eq!((wait.waiting_for.as_str(), wait.tries), ("budget", 1));
    assert!(wait.reason.contains("ceiling"), "{}", wait.reason);

    let second = run_pass(&w, &reviewer).await;
    assert_eq!((second.queued, second.attempted), (0, 0), "{second:?}");

    // The worker sends it back and submits again: a new submission is not in any wait.
    set_status(&w.db, t::STATUS_IN_PROGRESS, "worker");
    set_status(&w.db, t::STATUS_READY_FOR_REVIEW, "worker");
    let third = run_pass(&w, &reviewer).await;
    assert_eq!((third.queued, third.attempted), (1, 1), "{third:?}");
    assert_eq!(reviewer.calls(), 0);
    let wait =
        w.db.with_conn(|c| t::current_wait(c, "tk-1"))
            .unwrap()
            .unwrap();
    assert_eq!(wait.tries, 1, "a new submission counts from one");
}

#[tokio::test]
async fn shadow_mode_records_what_it_would_decide_and_moves_nothing() {
    let mut w = World::code(merged_pr_github(CLEAN_DIFF));
    w.cfg.mode = VerificationMode::Shadow;
    w.cfg.shadow_e2_sample = 1;
    sync(&w.db, &w.cfg);
    let answer = w
        .answer(
            "pass",
            &["pr_state", "required_checks", "diff_excerpt"],
            &[],
        )
        .await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)]);

    let report = run_pass(&w, &reviewer).await;
    assert_eq!((report.recorded, report.completed), (1, 0), "{report:?}");
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
    let v = &verdicts(&w.db)[0];
    assert_eq!((v.verdict.as_str(), v.applied), ("pass", false));
    assert_eq!(
        w.db.with_conn(t::reviewer_runs_recorded).unwrap(),
        1,
        "the sample counts reviewer runs"
    );
}

#[tokio::test]
async fn shadow_mode_stops_calling_the_reviewer_once_its_sample_is_used() {
    let mut w = World::code(merged_pr_github(CLEAN_DIFF));
    w.cfg.mode = VerificationMode::Shadow;
    w.cfg.shadow_e2_sample = 0;
    sync(&w.db, &w.cfg);
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);

    let report = run_pass(&w, &reviewer).await;
    assert_eq!(report.recorded, 1, "{report:?}");
    assert_eq!(reviewer.calls(), 0);
    let v = &verdicts(&w.db)[0];
    assert_eq!(v.verdict, "inconclusive");
    assert!(v.reasons.contains("sample is used up"), "{}", v.reasons);
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
}

#[tokio::test]
async fn a_verdict_about_work_that_was_submitted_again_during_the_check_is_dropped() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let ev = w.evidence().await;
    // The worker resubmits after the facts were gathered and before the verdict is recorded.
    set_status(&w.db, t::STATUS_IN_PROGRESS, "worker");
    set_status(&w.db, t::STATUS_READY_FOR_REVIEW, "worker");
    let recorded = finish(
        &w.env(),
        &ev,
        Resolution::Fail {
            reasons: "tests do not pass".into(),
            criteria: json!([]),
        },
    )
    .await
    .unwrap();
    assert!(matches!(recorded, Finished::Voided { .. }), "{recorded:?}");
    assert!(verdicts(&w.db).is_empty());
}

fn failing_checks_github() -> FakeGitHub {
    FakeGitHub::default()
        .with(
            "repos/example/repo/pulls/7",
            json!({"state": "closed", "merged": true, "head": {"sha": "abc123"}, "base": {"ref": "main"},
                   "user": {"login": "dev"}, "changed_files": 1, "mergeable": null}),
        )
        .with(
            "repos/example/repo/commits/abc123/check-runs?per_page=100",
            json!({"check_runs": [{"name": "test", "status": "completed", "conclusion": "failure"}]}),
        )
        .with_diff("example/repo", 7, CLEAN_DIFF, false)
}

#[tokio::test]
async fn a_failing_task_is_sent_back_with_findings_and_the_third_failure_goes_to_the_owner() {
    let w = World::code(failing_checks_github());
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let mut seen = Vec::new();
    for round in 0..3 {
        if round > 0 {
            set_status(&w.db, t::STATUS_IN_PROGRESS, "worker");
            set_status(&w.db, t::STATUS_READY_FOR_REVIEW, "worker");
        }
        let report = run_pass(&w, &reviewer).await;
        seen.push((report.returned, report.escalated, get(&w.db).status));
    }
    assert_eq!(
        seen,
        [
            (1, 0, t::STATUS_TO_DO.to_string()),
            (1, 0, t::STATUS_TO_DO.to_string()),
            (0, 1, t::STATUS_BLOCKED.to_string()),
        ]
    );
    let task = get(&w.db);
    assert_eq!(task.waiting_on.as_deref(), Some("owner"));
    let checkpoint =
        w.db.with_conn(|c| t::latest_checkpoint(c, "tk-1"))
            .unwrap()
            .unwrap();
    assert!(
        checkpoint.summary.contains("failed"),
        "{}",
        checkpoint.summary
    );
    assert_eq!(verdicts(&w.db).len(), 3);
    assert!(
        verdicts(&w.db)
            .iter()
            .all(|v| v.waiting_for.as_deref() == Some("worker"))
    );
}

#[tokio::test]
async fn nothing_is_sent_back_while_verification_only_watches() {
    let mut w = World::code(failing_checks_github());
    w.cfg.mode = VerificationMode::Shadow;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let report = run_pass(&w, &reviewer).await;
    assert_eq!((report.recorded, report.returned), (1, 0), "{report:?}");
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
}

#[test]
fn tools_built_by_a_process_that_read_no_config_leave_the_owners_policy_alone() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let mode = |db: &Database| db.with_conn(t::verification_policy).unwrap().mode;
    assert_eq!(mode(&w.db), VerificationMode::Enforce);
    // A process under another user, or with a half-saved file, holds only defaults, and the
    // defaults say verification is off.
    let build = |record: bool| {
        crate::tasks::build_task_tools(
            w.vault.path().to_path_buf(),
            Arc::new(hq_vault::VaultClient::new(w.vault.path().to_path_buf()).unwrap()),
            Arc::new(w.db.clone()),
            hq_core::config::TasksConfig::default(),
            None,
            Arc::new(super::remote::fake::FakeGitHub::default()),
            record,
        )
    };
    drop(build(false));
    assert_eq!(
        mode(&w.db),
        VerificationMode::Enforce,
        "it did not write its defaults over the policy"
    );
    // One that did read a configuration records it, turning verification off included.
    drop(build(true));
    assert_eq!(mode(&w.db), VerificationMode::Off);
}

// ---- the whole loop, through the tools an agent uses ----

fn tools_for(w: &World) -> Vec<Box<dyn hq_tool_api::registry::HqTool>> {
    let settings = hq_core::config::TasksConfig {
        verification: w.cfg.clone(),
        ..Default::default()
    };
    crate::tasks::build_task_tools(
        w.vault.path().to_path_buf(),
        Arc::new(hq_vault::VaultClient::new(w.vault.path().to_path_buf()).unwrap()),
        Arc::new(w.db.clone()),
        settings,
        None,
        Arc::new(super::remote::fake::FakeGitHub::default()),
        true,
    )
}

async fn tool(
    tools: &[Box<dyn hq_tool_api::registry::HqTool>],
    name: &str,
    args: Value,
) -> anyhow::Result<Value> {
    tools
        .iter()
        .find(|t| t.name() == name)
        .unwrap()
        .execute(args)
        .await
}

#[tokio::test]
async fn work_is_sent_back_once_then_passes_and_the_owner_is_never_asked() {
    // The first submission, made by the worker, fails on a red check.
    let w = World::code(failing_checks_github());
    w.db.with_conn(|c| {
        t::update_task(
            c,
            "tk-1",
            &t::TaskPatch {
                assignees: Some(vec!["worker".into()]),
                ..Default::default()
            },
            None,
        )
    })
    .unwrap();
    let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
    let first = run_pass(&w, &reviewer).await;
    assert_eq!((first.returned, first.completed), (1, 0), "{first:?}");

    // Anyone looking at the task is told who acts next.
    let tools = tools_for(&w);
    let sent_back = tool(&tools, "task_get", json!({"id": "tk-1"}))
        .await
        .unwrap();
    assert_eq!(sent_back["waiting_for"]["who"], "worker", "{sent_back}");
    assert!(
        sent_back["waiting_for"]["reason"]
            .as_str()
            .unwrap()
            .contains("failed")
    );

    // The worker's next task_next hands it back with what to fix.
    let next = tool(&tools, "task_next", json!({"actor": "worker"}))
        .await
        .unwrap();
    assert_eq!(next["task"]["id"], "tk-1", "{next}");
    let resume = next["resume"].to_string();
    assert!(
        resume.contains("did not pass") && resume.contains("failed"),
        "{resume}"
    );

    // It fixes the problem and hands the work over again, saying complete, as agents do.
    let released = tool(
        &tools,
        "task_release",
        json!({"lease": next["lease"], "status": "complete", "summary": "fixed the failing test"}),
    )
    .await
    .unwrap();
    assert_eq!(released["task"]["status"], "ready_for_review");
    assert_eq!(released["verification_queued"], true);
    let queued = tool(&tools, "task_get", json!({"id": "tk-1"}))
        .await
        .unwrap();
    assert_eq!(queued["waiting_for"]["who"], "verifier", "{queued}");

    // Now the checks are green and a reviewer passes it: HQ completes it, not the worker.
    let green = merged_pr_github(CLEAN_DIFF);
    let env = Env {
        db: &w.db,
        gh: &green,
        vault_path: w.vault.path(),
        cfg: &w.cfg,
        route_tags: true,
    };
    let ev = gather(&env, &get(&w.db)).await.unwrap();
    let ids: Vec<String> = ["pr_state", "required_checks", "diff_excerpt"]
        .iter()
        .filter_map(|k| ev.log.of_kind(k).next().map(|o| o.id.clone()))
        .collect();
    let answer = answer_json(&ev.contract.criteria, "pass", &ids, &[]);
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)]);
    let second = dispatch(&env, &reviewer).await.unwrap();
    assert_eq!((second.completed, second.returned), (1, 0), "{second:?}");

    let done = get(&w.db);
    assert_eq!(done.status, t::STATUS_COMPLETE);
    let finished = tool(&tools, "task_get", json!({"id": "tk-1"}))
        .await
        .unwrap();
    assert!(finished["waiting_for"].is_null(), "{finished}");
    let all = verdicts(&w.db);
    assert_eq!(all.len(), 2, "one return, one pass");
    assert_eq!(all[0].verdict, "pass");
    assert_eq!(all[1].waiting_for.as_deref(), Some("worker"));
    // Every completion says who made it: a verifier, never the worker.
    let events = w.db.with_conn(|c| t::list_task_events(c, "tk-1")).unwrap();
    let completer = events.last().unwrap().actor.clone().unwrap();
    assert!(completer.starts_with("verify:"), "{completer}");
    assert_eq!(
        w.db.with_conn(|c| t::rejections(c, "tk-1")).unwrap(),
        1,
        "the reopen count survives completion"
    );
}

// ---- measured trust gates auto-completion ----

#[tokio::test]
async fn a_reviewer_that_missed_planted_defects_cannot_complete_tasks_but_its_pass_is_kept() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let key = t::current_config_key(&w.cfg);
    // Canaries: the reviewer passed every planted defect it was given.
    w.db.with_conn(|c| {
        for _ in 0..25 {
            t::record_canary(c, "unmet_criterion", "fail", "pass", &key, "")?;
        }
        Ok(())
    })
    .unwrap();
    let answer = w
        .answer(
            "pass",
            &["pr_state", "required_checks", "diff_excerpt"],
            &[],
        )
        .await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)]);

    let Finished::Recorded {
        verdict,
        moved,
        waiting_for,
    } = w.verify(&reviewer).await
    else {
        panic!("expected a recorded verdict");
    };
    assert_eq!(verdict.verdict, "pass", "the evidence is kept");
    assert!(!verdict.applied);
    assert_eq!(moved, Moved::Nothing);
    assert_eq!(waiting_for, Some(WaitingFor::Owner));
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
    assert!(
        verdict.reasons.contains("Held for the owner") && verdict.reasons.contains("planted"),
        "{}",
        verdict.reasons
    );
    // The owner can see why in the task.
    let state =
        w.db.with_conn(|c| t::waiting_state(c, &get(&w.db)))
            .unwrap()
            .unwrap();
    assert_eq!(state.who, "owner");

    // With the gate off the same verdict completes.
    let mut off = World::code(merged_pr_github(CLEAN_DIFF));
    off.cfg.autonomy_gate = hq_core::config::AutonomyGate::Off;
    sync(&off.db, &off.cfg);
    let key = t::current_config_key(&off.cfg);
    off.db
        .with_conn(|c| {
            for _ in 0..25 {
                t::record_canary(c, "unmet_criterion", "fail", "pass", &key, "")?;
            }
            Ok(())
        })
        .unwrap();
    let answer = off
        .answer(
            "pass",
            &["pr_state", "required_checks", "diff_excerpt"],
            &[],
        )
        .await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)]);
    assert!(completed(&off.verify(&reviewer).await));
}

#[tokio::test]
async fn a_verdict_records_which_verifier_configuration_made_it() {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    let answer = w
        .answer(
            "pass",
            &["pr_state", "required_checks", "diff_excerpt"],
            &[],
        )
        .await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)]);
    w.verify(&reviewer).await;
    assert_eq!(
        verdicts(&w.db)[0].verifier_config,
        t::verifier_config_key(&w.cfg.reviewers(), true)
    );

    // Machine checks alone are their own configuration.
    let failing = World::code(failing_checks_github());
    failing
        .verify(&ScriptedReviewer::new(&["premium"], vec![]))
        .await;
    assert_eq!(verdicts(&failing.db)[0].verifier_config, "e1");
}

// ---- the reviewer is tested too ----

/// A reviewer that approves every criterion, citing the first observation.
struct ApprovesEverything;

#[async_trait::async_trait]
impl super::reviewer::Reviewer for ApprovesEverything {
    fn models(&self) -> Vec<String> {
        vec!["premium".into()]
    }
    async fn review(
        &self,
        request: &super::reviewer::ReviewRequest,
    ) -> anyhow::Result<super::reviewer::ReviewReply> {
        let text = json!({
            "criteria": request.criteria.iter().map(|c| json!({"text": c, "result": "pass", "observation_ids": ["o1"], "note": "fine"})).collect::<Vec<_>>(),
            "flags_addressed": [],
            "summary": "done",
        })
        .to_string();
        Ok(super::reviewer::ReviewReply {
            text,
            model: "anthropic/claude-x".into(),
        })
    }
}

#[tokio::test]
async fn a_reviewer_that_approves_everything_is_demoted_by_its_own_canaries_before_it_completes_more()
 {
    let w = World::code(merged_pr_github(CLEAN_DIFF));
    // Two thirds of the canaries are planted defects, so forty-five give well over the twenty the
    // catch rate needs before it means anything.
    let ran = super::canary::run_canaries(&w.db, &w.cfg, &ApprovesEverything, 45, 5)
        .await
        .unwrap();
    assert_eq!(ran.len(), 45);
    let cal = w.db.with_conn(|c| t::calibration(c, &w.cfg)).unwrap();
    assert!(cal.canaries.defects >= 20, "{:?}", cal.canaries);
    assert_eq!(cal.canaries.catch_rate, Some(0.0));
    assert!(
        cal.tiers.iter().all(|t| t.state == t::Autonomy::Withdrawn),
        "{:?}",
        cal.tiers
    );

    // The same reviewer now passes a real task, and the pass is kept but not applied.
    let Finished::Recorded {
        verdict,
        moved,
        waiting_for,
    } = w.verify_with(&ApprovesEverything).await
    else {
        panic!("expected a recorded verdict");
    };
    assert_eq!((verdict.verdict.as_str(), verdict.applied), ("pass", false));
    assert_eq!(moved, Moved::Nothing);
    assert_eq!(waiting_for, Some(WaitingFor::Owner));
    assert_eq!(get(&w.db).status, t::STATUS_READY_FOR_REVIEW);
}

#[tokio::test]
async fn a_pass_that_used_the_reviewer_is_followed_by_a_canary_at_the_configured_rate() {
    let mut w = World::code(merged_pr_github(CLEAN_DIFF));
    w.cfg.canary_rate = 1.0;
    let answer = w
        .answer(
            "pass",
            &["pr_state", "required_checks", "diff_excerpt"],
            &[],
        )
        .await;
    // One reply for the task; the canary asks again and the script has nothing left, which is
    // recorded as an error, not a judgement.
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)]);
    let report = run_pass(&w, &reviewer).await;
    assert_eq!((report.completed, report.canaries), (1, 1), "{report:?}");
    assert_eq!(reviewer.calls(), 2, "one review and one canary");

    // At rate zero the reviewer is never tested.
    let mut quiet = World::code(merged_pr_github(CLEAN_DIFF));
    quiet.cfg.canary_rate = 0.0;
    let answer = quiet
        .answer(
            "pass",
            &["pr_state", "required_checks", "diff_excerpt"],
            &[],
        )
        .await;
    let reviewer = ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)]);
    let report = run_pass(&quiet, &reviewer).await;
    assert_eq!(report.canaries, 0);
    assert_eq!(reviewer.calls(), 1);
}

// ---- sweeps ----

mod sweeps {
    use super::super::sweep::{advance_sweeps, plan_summary, undo_sweep};
    use super::*;

    fn move_task(db: &Database, id: &str, status: &str, actor: &str) {
        db.with_conn(|c| {
            t::update_task_as(
                c,
                id,
                &t::TaskPatch {
                    status: Some(status.into()),
                    ..Default::default()
                },
                None,
                &t::WriteCtx {
                    actor: Some(actor),
                    ..Default::default()
                },
            )
        })
        .unwrap();
    }

    /// A task a worker has submitted, with an optional pull request.
    fn submit(db: &Database, id: &str, pr: Option<&str>) {
        db.with_conn(|c| {
            t::create_task(
                c,
                id,
                "in-1",
                &t::NewTask {
                    title: id,
                    description: DESCRIPTION,
                    created_by: "test",
                    tags: &["code".to_string()],
                    ..Default::default()
                },
            )?;
            if let Some(pr) = pr {
                t::add_task_link(c, id, "pr", pr, "", Some("produced"), "t")?;
            }
            Ok(())
        })
        .unwrap();
        move_task(db, id, t::STATUS_IN_PROGRESS, "worker");
        move_task(db, id, t::STATUS_READY_FOR_REVIEW, "worker");
    }

    fn github() -> FakeGitHub {
        merged_pr_github(CLEAN_DIFF)
            .with(
                "repos/example/repo/pulls/8",
                json!({"state": "closed", "merged": true, "head": {"sha": "bad111"}, "base": {"ref": "main"},
                       "user": {"login": "dev"}, "changed_files": 1, "mergeable": null}),
            )
            .with(
                "repos/example/repo/commits/bad111/check-runs?per_page=100",
                json!({"check_runs": [{"name": "test", "status": "completed", "conclusion": "failure"}]}),
            )
            .with_diff("example/repo", 8, CLEAN_DIFF, false)
    }

    /// tk-1 passes after a review, tk-2 has nothing to inspect, tk-3's checks failed.
    fn queue() -> World {
        let w = World::code(github());
        submit(&w.db, "tk-2", None);
        submit(&w.db, "tk-3", Some("example/repo#8"));
        w
    }

    fn status_of(db: &Database, id: &str) -> String {
        db.with_conn(|c| Ok(t::get_task(c, id)?.unwrap().status))
            .unwrap()
    }

    fn sweep_of(db: &Database, id: &str) -> t::Sweep {
        db.with_conn(|c| Ok(t::get_sweep(c, id)?.unwrap())).unwrap()
    }

    fn items(db: &Database, id: &str) -> Vec<t::SweepItem> {
        db.with_conn(|c| t::sweep_items(c, id)).unwrap()
    }

    fn bucket(db: &Database, sweep: &str, task: &str) -> String {
        items(db, sweep)
            .into_iter()
            .find(|i| i.task_id == task)
            .unwrap()
            .bucket
    }

    async fn plan(w: &World) -> t::Sweep {
        let sweep =
            w.db.with_conn(|c| t::plan_sweep_items(c, &t::SweepScope::All, &w.cfg))
                .unwrap();
        let reviewer = ScriptedReviewer::new(&["premium"], vec![]);
        advance_sweeps(&w.env(), &reviewer, 50).await.unwrap();
        assert_eq!(reviewer.calls(), 0, "planning asks no model");
        sweep_of(&w.db, &sweep.id)
    }

    fn start(w: &World, id: &str) {
        w.db.with_conn(|c| {
            t::set_sweep_status(
                c,
                id,
                &[t::SWEEP_PLANNED, t::SWEEP_PAUSED],
                t::SWEEP_RUNNING,
            )
        })
        .unwrap();
    }

    async fn passing_reviewer(w: &World) -> ScriptedReviewer {
        let answer = w
            .answer(
                "pass",
                &["pr_state", "required_checks", "diff_excerpt"],
                &[],
            )
            .await;
        ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)])
    }

    #[tokio::test]
    async fn a_plan_changes_no_status_makes_no_model_call_and_puts_every_task_in_a_bucket() {
        let w = queue();
        let sweep = plan(&w).await;
        assert_eq!(sweep.status, t::SWEEP_PLANNED);
        assert_eq!(bucket(&w.db, &sweep.id, "tk-1"), t::BUCKET_NEEDS_REVIEW);
        assert_eq!(bucket(&w.db, &sweep.id, "tk-2"), t::BUCKET_NO_ARTIFACT);
        assert_eq!(bucket(&w.db, &sweep.id, "tk-3"), t::BUCKET_FAILED);
        for id in ["tk-1", "tk-2", "tk-3"] {
            assert_eq!(
                status_of(&w.db, id),
                t::STATUS_READY_FOR_REVIEW,
                "{id} did not move"
            );
        }
        assert!(verdicts(&w.db).is_empty(), "a plan records no verdict");

        // The plan says what the reviewer runs would cost, and says it is an estimate.
        assert_eq!(sweep.plan["total"], 3);
        assert_eq!(sweep.plan["buckets"]["needs_review"], 1);
        assert_eq!(sweep.plan["estimate"]["reviewer_runs"], 1);
        assert!(sweep.plan["estimate"]["usd"].as_f64().unwrap() > 0.0);
        assert!(
            sweep.plan["estimate"]["basis"]
                .as_str()
                .unwrap()
                .contains("assumed")
        );
    }

    #[tokio::test]
    async fn a_sweep_runs_to_verdicts_and_moves_nothing_until_it_is_applied() {
        let w = queue();
        let sweep = plan(&w).await;
        start(&w, &sweep.id);
        let reviewer = passing_reviewer(&w).await;
        advance_sweeps(&w.env(), &reviewer, 50).await.unwrap();

        let ready = sweep_of(&w.db, &sweep.id);
        assert_eq!(ready.status, t::SWEEP_READY);
        assert_eq!(bucket(&w.db, &sweep.id, "tk-1"), t::BUCKET_PASSED);
        assert_eq!(bucket(&w.db, &sweep.id, "tk-2"), t::BUCKET_NO_ARTIFACT);
        assert_eq!(bucket(&w.db, &sweep.id, "tk-3"), t::BUCKET_FAILED);
        for id in ["tk-1", "tk-2", "tk-3"] {
            assert_eq!(status_of(&w.db, id), t::STATUS_READY_FOR_REVIEW);
        }
        assert_eq!(
            reviewer.calls(),
            1,
            "only the task that needed judgement was reviewed"
        );
        assert_eq!(ready.plan["buckets"]["passed"], 1);
    }

    #[tokio::test]
    async fn applying_completes_the_passed_returns_the_rest_and_carries_the_sweep_id() {
        let w = queue();
        let sweep = plan(&w).await;
        start(&w, &sweep.id);
        advance_sweeps(&w.env(), &passing_reviewer(&w).await, 50)
            .await
            .unwrap();

        w.db.with_conn(|c| t::request_apply(c, &w.cfg, &sweep.id, false))
            .unwrap();
        let idle = ScriptedReviewer::new(&["premium"], vec![]);
        advance_sweeps(&w.env(), &idle, 50).await.unwrap();

        assert_eq!(sweep_of(&w.db, &sweep.id).status, t::SWEEP_APPLIED);
        assert_eq!(status_of(&w.db, "tk-1"), t::STATUS_COMPLETE);
        assert_eq!(
            status_of(&w.db, "tk-2"),
            t::STATUS_TO_DO,
            "a task with no artifact is not completed"
        );
        assert_eq!(status_of(&w.db, "tk-3"), t::STATUS_TO_DO);
        let events = w.db.with_conn(|c| t::list_task_events(c, "tk-1")).unwrap();
        assert_eq!(
            events.last().unwrap().actor.as_deref(),
            Some(format!("verify:sweep-{}", sweep.id).as_str()),
            "every change carries the sweep id"
        );
        let note =
            w.db.with_conn(|c| t::latest_checkpoint(c, "tk-2"))
                .unwrap()
                .unwrap();
        assert!(
            note.summary.contains("nothing to inspect"),
            "{}",
            note.summary
        );
        assert_eq!(idle.calls(), 0);
    }

    #[tokio::test]
    async fn a_large_apply_needs_confirmation_whatever_the_mode_and_a_shadow_sweep_cannot_apply() {
        let mut w = queue();
        w.cfg.sweep_confirm_over = 1;
        sync(&w.db, &w.cfg);
        let sweep = plan(&w).await;
        start(&w, &sweep.id);
        advance_sweeps(&w.env(), &passing_reviewer(&w).await, 50)
            .await
            .unwrap();

        let preview =
            w.db.with_conn(|c| t::apply_preview(c, &w.cfg, &sweep.id))
                .unwrap();
        assert_eq!((preview.will_move, preview.needs_confirmation), (3, true));
        let refused =
            w.db.with_conn(|c| t::request_apply(c, &w.cfg, &sweep.id, false))
                .unwrap_err();
        assert!(
            refused.to_string().contains("confirm it explicitly"),
            "{refused}"
        );
        assert_eq!(sweep_of(&w.db, &sweep.id).status, t::SWEEP_READY);
        w.db.with_conn(|c| t::request_apply(c, &w.cfg, &sweep.id, true))
            .unwrap();
        assert_eq!(sweep_of(&w.db, &sweep.id).status, t::SWEEP_APPLYING);

        let mut shadow = w.cfg.clone();
        shadow.mode = VerificationMode::Shadow;
        let other = queue();
        let s = plan(&other).await;
        let err = other
            .db
            .with_conn(|c| t::request_apply(c, &shadow, &s.id, true))
            .unwrap_err();
        assert!(err.to_string().contains("not enforcing"), "{err}");
    }

    #[tokio::test]
    async fn pausing_stops_the_run_between_tasks_and_resuming_finishes_it() {
        let w = queue();
        let sweep = plan(&w).await;
        start(&w, &sweep.id);
        let reviewer = passing_reviewer(&w).await;
        // One item at a time, as the daemon does, and pause after the first.
        advance_sweeps(&w.env(), &reviewer, 1).await.unwrap();
        w.db.with_conn(|c| t::set_sweep_status(c, &sweep.id, &[t::SWEEP_RUNNING], t::SWEEP_PAUSED))
            .unwrap();
        let before = items(&w.db, &sweep.id)
            .iter()
            .filter(|i| i.state == t::ITEM_VERDICT)
            .count();
        advance_sweeps(&w.env(), &reviewer, 50).await.unwrap();
        let after = items(&w.db, &sweep.id)
            .iter()
            .filter(|i| i.state == t::ITEM_VERDICT)
            .count();
        assert_eq!((before, after), (1, 1), "paused means no more work");
        assert_eq!(sweep_of(&w.db, &sweep.id).status, t::SWEEP_PAUSED);

        start(&w, &sweep.id);
        advance_sweeps(&w.env(), &reviewer, 50).await.unwrap();
        assert_eq!(sweep_of(&w.db, &sweep.id).status, t::SWEEP_READY);

        // A cancelled sweep stops for good and moved nothing.
        let other = queue();
        let s = plan(&other).await;
        other
            .db
            .with_conn(|c| t::set_sweep_status(c, &s.id, &[t::SWEEP_PLANNED], t::SWEEP_CANCELLED))
            .unwrap();
        advance_sweeps(&other.env(), &ScriptedReviewer::new(&["p"], vec![]), 50)
            .await
            .unwrap();
        assert_eq!(status_of(&other.db, "tk-1"), t::STATUS_READY_FOR_REVIEW);
    }

    #[tokio::test]
    async fn a_sweep_picks_up_where_it_stopped_on_a_new_environment_after_a_restart() {
        let w = queue();
        let sweep =
            w.db.with_conn(|c| t::plan_sweep_items(c, &t::SweepScope::All, &w.cfg))
                .unwrap();
        let idle = ScriptedReviewer::new(&["premium"], vec![]);
        // Two ticks of one item each: the state is all in the database.
        advance_sweeps(&w.env(), &idle, 1).await.unwrap();
        assert_eq!(sweep_of(&w.db, &sweep.id).status, t::SWEEP_PLANNING);
        advance_sweeps(&w.env(), &idle, 1).await.unwrap();
        advance_sweeps(&w.env(), &idle, 1).await.unwrap();
        assert_eq!(sweep_of(&w.db, &sweep.id).status, t::SWEEP_PLANNED);
        assert_eq!(sweep_of(&w.db, &sweep.id).plan["total"], 3);
    }

    #[tokio::test]
    async fn criteria_edited_after_the_run_and_a_verifier_no_longer_trusted_are_not_applied() {
        let w = queue();
        let sweep = plan(&w).await;
        start(&w, &sweep.id);
        advance_sweeps(&w.env(), &passing_reviewer(&w).await, 50)
            .await
            .unwrap();
        w.db.with_conn(|c| t::request_apply(c, &w.cfg, &sweep.id, false))
            .unwrap();
        // The worker rewrites what "done" means for tk-1 after it was judged against the old text.
        super::edit_description(
            &w.db,
            "Reject applications to closed jobs.\n\nAcceptance:\n- it compiles\n",
        );
        advance_sweeps(&w.env(), &ScriptedReviewer::new(&["p"], vec![]), 50)
            .await
            .unwrap();
        let tk1 = items(&w.db, &sweep.id)
            .into_iter()
            .find(|i| i.task_id == "tk-1")
            .unwrap();
        assert_eq!(tk1.state, t::ITEM_STALE, "{tk1:?}");
        assert!(
            tk1.detail.contains("acceptance criteria were edited"),
            "{}",
            tk1.detail
        );
        assert_eq!(status_of(&w.db, "tk-1"), t::STATUS_READY_FOR_REVIEW);

        // A second sweep, applied while trust is withdrawn: the pass is kept for the owner.
        let mut other = queue();
        let s = plan(&other).await;
        start(&other, &s.id);
        advance_sweeps(&other.env(), &passing_reviewer(&other).await, 50)
            .await
            .unwrap();
        other.cfg.autonomy_gate = hq_core::config::AutonomyGate::Require;
        other
            .db
            .with_conn(|c| t::request_apply(c, &other.cfg, &s.id, false))
            .unwrap();
        advance_sweeps(&other.env(), &ScriptedReviewer::new(&["p"], vec![]), 50)
            .await
            .unwrap();
        assert_eq!(
            status_of(&other.db, "tk-1"),
            t::STATUS_READY_FOR_REVIEW,
            "an unearned verifier completes nothing"
        );
        let tk1 = items(&other.db, &s.id)
            .into_iter()
            .find(|i| i.task_id == "tk-1")
            .unwrap();
        assert!(tk1.detail.contains("held for you"), "{}", tk1.detail);
    }

    #[tokio::test]
    async fn applying_a_tier_two_pass_opens_a_veto_window_and_undo_closes_it() {
        let w = World::code(merged_pr_github(SKIP_DIFF));
        let sweep = plan(&w).await;
        // The plan cannot see the skipped test: the diff is read when the task is reviewed.
        assert_eq!(items(&w.db, &sweep.id)[0].tier, 1);
        start(&w, &sweep.id);
        let answer = w
            .answer(
                "pass",
                &["pr_state", "required_checks"],
                &[("skipped_test", true)],
            )
            .await;
        let two = ScriptedReviewer::new(
            &["a", "b"],
            vec![reply("claude-x", &answer), reply("openai/gpt-5", &answer)],
        );
        advance_sweeps(&w.env(), &two, 50).await.unwrap();
        assert_eq!(
            bucket(&w.db, &sweep.id, "tk-1"),
            t::BUCKET_NEEDS_YOU,
            "a tier 2 pass waits for the owner's window, whatever tier the plan guessed"
        );
        assert_eq!(two.calls(), 2, "two model families judged the tier 2 task");

        w.db.with_conn(|c| t::request_apply(c, &w.cfg, &sweep.id, false))
            .unwrap();
        let idle = ScriptedReviewer::new(&["a", "b"], vec![]);
        advance_sweeps(&w.env(), &idle, 50).await.unwrap();

        // The sweep did not complete it: it opened the same window a single verification does.
        assert_eq!(sweep_of(&w.db, &sweep.id).status, t::SWEEP_APPLIED);
        assert_eq!(status_of(&w.db, "tk-1"), t::STATUS_READY_FOR_REVIEW);
        let hold = w.db.with_conn(|c| t::get_hold(c, "tk-1")).unwrap().unwrap();
        assert!(hold.release_at > chrono::Utc::now().timestamp() + 23 * 3600);
        let note = w.db.with_conn(|c| t::list_comments(c, "tk-1")).unwrap();
        assert!(
            note.last().unwrap().body.contains("hq verify veto"),
            "{:?}",
            note.last().map(|n| &n.body)
        );

        // Undo closes the window and keeps the task out of automatic verification.
        let report = w.db.with_conn(|c| undo_sweep(c, &sweep.id)).unwrap();
        assert!(report.left_alone.is_empty(), "{:?}", report.left_alone);
        assert!(
            w.db.with_conn(|c| t::get_hold(c, "tk-1"))
                .unwrap()
                .is_none()
        );
        assert_eq!(status_of(&w.db, "tk-1"), t::STATUS_READY_FOR_REVIEW);
        assert!(w.db.with_conn(|c| t::is_skipped(c, "tk-1")).unwrap());
        release_due_holds(&w.env()).await.unwrap();
        assert_eq!(
            status_of(&w.db, "tk-1"),
            t::STATUS_READY_FOR_REVIEW,
            "an undone window completes nothing later"
        );
    }

    #[tokio::test]
    async fn work_that_changed_between_the_run_and_the_apply_is_not_applied() {
        let mut w = queue();
        let sweep = plan(&w).await;
        start(&w, &sweep.id);
        advance_sweeps(&w.env(), &passing_reviewer(&w).await, 50)
            .await
            .unwrap();
        w.db.with_conn(|c| t::request_apply(c, &w.cfg, &sweep.id, false))
            .unwrap();

        // tk-1's pull request gets a new head commit before the apply.
        w.gh = Arc::new(
            github().with(
                "repos/example/repo/pulls/7",
                json!({"state": "closed", "merged": true, "head": {"sha": "fff999"}, "base": {"ref": "main"},
                       "user": {"login": "dev"}, "changed_files": 1, "mergeable": null}),
            ),
        );
        // tk-3 is submitted again by its worker, so the sweep's finding is about an old submission.
        move_task(&w.db, "tk-3", t::STATUS_IN_PROGRESS, "worker");
        move_task(&w.db, "tk-3", t::STATUS_READY_FOR_REVIEW, "worker");

        advance_sweeps(&w.env(), &ScriptedReviewer::new(&["p"], vec![]), 50)
            .await
            .unwrap();
        let by_task: std::collections::HashMap<_, _> = items(&w.db, &sweep.id)
            .into_iter()
            .map(|i| (i.task_id.clone(), i))
            .collect();
        assert_eq!(
            by_task["tk-1"].state,
            t::ITEM_STALE,
            "{:?}",
            by_task["tk-1"]
        );
        assert!(by_task["tk-1"].detail.contains("new head commit"));
        assert_eq!(by_task["tk-3"].state, t::ITEM_STALE);
        assert_eq!(
            status_of(&w.db, "tk-1"),
            t::STATUS_READY_FOR_REVIEW,
            "not completed on a stale verdict"
        );
        assert_eq!(
            status_of(&w.db, "tk-2"),
            t::STATUS_TO_DO,
            "the unchanged one was applied"
        );
    }

    #[tokio::test]
    async fn undo_restores_what_the_sweep_moved_reports_what_changed_since_and_is_not_redone() {
        let w = queue();
        let sweep = plan(&w).await;
        start(&w, &sweep.id);
        advance_sweeps(&w.env(), &passing_reviewer(&w).await, 50)
            .await
            .unwrap();
        w.db.with_conn(|c| t::request_apply(c, &w.cfg, &sweep.id, false))
            .unwrap();
        advance_sweeps(&w.env(), &ScriptedReviewer::new(&["p"], vec![]), 50)
            .await
            .unwrap();
        assert_eq!(status_of(&w.db, "tk-1"), t::STATUS_COMPLETE);

        // A worker picks up tk-3 after the sweep returned it.
        move_task(&w.db, "tk-3", t::STATUS_IN_PROGRESS, "worker");

        let report = w.db.with_conn(|c| undo_sweep(c, &sweep.id)).unwrap();
        assert_eq!(report.restored, 2);
        assert_eq!(report.left_alone.len(), 1);
        assert!(report.left_alone[0].1.contains("in_progress"), "{report:?}");
        assert_eq!(status_of(&w.db, "tk-1"), t::STATUS_READY_FOR_REVIEW);
        assert_eq!(status_of(&w.db, "tk-2"), t::STATUS_READY_FOR_REVIEW);
        assert_eq!(
            status_of(&w.db, "tk-3"),
            t::STATUS_IN_PROGRESS,
            "left as it is"
        );
        assert_eq!(sweep_of(&w.db, &sweep.id).status, t::SWEEP_UNDONE);

        // The live queue does not immediately redo what the owner undid.
        let again = run_pass(&w, &ScriptedReviewer::new(&["p"], vec![])).await;
        assert_eq!((again.queued, again.attempted), (0, 0), "{again:?}");
        // Undone twice is refused.
        assert!(w.db.with_conn(|c| undo_sweep(c, &sweep.id)).is_err());
        // A new submission is looked at again.
        move_task(&w.db, "tk-2", t::STATUS_IN_PROGRESS, "worker");
        move_task(&w.db, "tk-2", t::STATUS_READY_FOR_REVIEW, "worker");
        let later = run_pass(&w, &ScriptedReviewer::new(&["p"], vec![])).await;
        assert_eq!(later.queued, 1, "{later:?}");
    }

    #[tokio::test]
    async fn work_from_before_enforcement_waits_for_a_sweep_instead_of_being_bulk_processed() {
        let w = queue();
        // Enforcement began after these three entered review.
        w.db.with_conn(|c| {
            c.execute(
                "UPDATE task_verification_policy SET enforcing_since = datetime('now', '+1 hour')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let idle = ScriptedReviewer::new(&["premium"], vec![]);
        let live = run_pass(&w, &idle).await;
        assert_eq!((live.queued, live.attempted), (0, 0), "{live:?}");
        for id in ["tk-1", "tk-2", "tk-3"] {
            assert_eq!(status_of(&w.db, id), t::STATUS_READY_FOR_REVIEW, "{id}");
        }
        // They say whose move it is.
        let state =
            w.db.with_conn(|c| t::waiting_state(c, &t::get_task(c, "tk-2")?.unwrap()))
                .unwrap()
                .unwrap();
        assert_eq!(state.who, "owner");
        assert!(state.reason.contains("sweep"), "{}", state.reason);

        // A sweep does handle them.
        let sweep = plan(&w).await;
        assert_eq!(sweep.plan["total"], 3);
    }

    #[tokio::test]
    async fn the_controls_only_move_a_sweep_along_its_own_path() {
        use super::super::sweep::{start_sweep, sweep_action};
        let w = queue();
        let off = VerificationConfig::default();
        let refused =
            w.db.with_conn(|c| start_sweep(c, &off, &t::SweepScope::All))
                .unwrap_err();
        assert!(
            refused.to_string().contains("verification is off"),
            "{refused}"
        );

        let sweep =
            w.db.with_conn(|c| start_sweep(c, &w.cfg, &t::SweepScope::All))
                .unwrap();
        // Still planning: it cannot be run, applied or paused yet.
        for action in ["run", "pause", "apply"] {
            assert!(
                w.db.with_conn(|c| sweep_action(c, &w.cfg, &sweep.id, action, true))
                    .is_err(),
                "{action} while planning"
            );
        }
        advance_sweeps(&w.env(), &ScriptedReviewer::new(&["p"], vec![]), 50)
            .await
            .unwrap();
        let running =
            w.db.with_conn(|c| sweep_action(c, &w.cfg, &sweep.id, "run", false))
                .unwrap();
        assert_eq!(running.status, t::SWEEP_RUNNING);
        assert_eq!(
            w.db.with_conn(|c| sweep_action(c, &w.cfg, &sweep.id, "pause", false))
                .unwrap()
                .status,
            t::SWEEP_PAUSED
        );
        assert_eq!(
            w.db.with_conn(|c| sweep_action(c, &w.cfg, &sweep.id, "cancel", false))
                .unwrap()
                .status,
            t::SWEEP_CANCELLED
        );
        assert!(
            w.db.with_conn(|c| sweep_action(c, &w.cfg, &sweep.id, "run", false))
                .is_err()
        );
        assert!(
            w.db.with_conn(|c| sweep_action(c, &w.cfg, &sweep.id, "explode", false))
                .is_err()
        );
    }

    #[tokio::test]
    async fn the_plan_can_be_scoped_to_one_initiative_or_a_hand_picked_set() {
        let w = queue();
        let picked =
            w.db.with_conn(|c| {
                t::plan_sweep_items(
                    c,
                    &t::SweepScope::Tasks {
                        ids: vec!["tk-2".into()],
                    },
                    &w.cfg,
                )
            })
            .unwrap();
        assert_eq!(items(&w.db, &picked.id).len(), 1);
        let none = w.db.with_conn(|c| {
            t::plan_sweep_items(
                c,
                &t::SweepScope::Initiative {
                    id: "in-elsewhere".into(),
                },
                &w.cfg,
            )
        });
        assert!(none.unwrap_err().to_string().contains("nothing is waiting"));
        let plan_text =
            w.db.with_conn(|c| plan_summary(c, &w.cfg, &picked.id))
                .unwrap();
        assert_eq!(plan_text["total"], 1);
    }
}

// ---- second opinions ----

mod second_opinions {
    use super::super::second_opinion::answer_second_opinions;
    use super::*;

    async fn completed_world() -> World {
        let w = World::code(merged_pr_github(CLEAN_DIFF));
        let reviewer = {
            let answer = w
                .answer(
                    "pass",
                    &["pr_state", "required_checks", "diff_excerpt"],
                    &[],
                )
                .await;
            ScriptedReviewer::new(&["premium"], vec![reply("anthropic/claude-x", &answer)])
        };
        assert!(completed(&w.verify(&reviewer).await));
        w
    }

    #[tokio::test]
    async fn a_second_opinion_that_disagrees_is_an_audit_datum_and_changes_nothing_by_itself() {
        let w = completed_world().await;
        w.db.with_conn(|c| t::request_reverify(c, "tk-1")).unwrap();
        let answer = w
            .answer("fail", &["pr_state", "required_checks"], &[])
            .await;
        let second = ScriptedReviewer::new(&["other"], vec![reply("openai/gpt-5", &answer)]);
        let n = answer_second_opinions(&w.env(), &second, 5).await.unwrap();
        assert_eq!(n, 1);
        assert_eq!(second.calls(), 1);

        let request =
            w.db.with_conn(|c| t::get_reverify(c, "tk-1"))
                .unwrap()
                .unwrap();
        assert_eq!(request.state, t::REVERIFY_DISAGREED);
        assert_eq!(get(&w.db).status, t::STATUS_COMPLETE, "it only informs");
        let (source, answer): (String, String) =
            w.db.with_conn(|c| {
                c.query_row(
                    "SELECT source, answer FROM task_audits WHERE task_id = 'tk-1'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(Into::into)
            })
            .unwrap();
        assert_eq!(
            (source.as_str(), answer.as_str()),
            ("second_opinion", "disagree")
        );
        let comments = w.db.with_conn(|c| t::list_comments(c, "tk-1")).unwrap();
        assert!(
            comments.last().unwrap().body.contains("disagreed"),
            "{}",
            comments.last().unwrap().body
        );
        // Answered requests are not answered again.
        let again = answer_second_opinions(&w.env(), &second, 5).await.unwrap();
        assert_eq!(again, 0);
    }

    #[tokio::test]
    async fn an_agreeing_second_opinion_is_noted_and_adds_no_audit_row() {
        let w = completed_world().await;
        w.db.with_conn(|c| t::request_reverify(c, "tk-1")).unwrap();
        let answer = w
            .answer(
                "pass",
                &["pr_state", "required_checks", "diff_excerpt"],
                &[],
            )
            .await;
        let second = ScriptedReviewer::new(&["other"], vec![reply("openai/gpt-5", &answer)]);
        answer_second_opinions(&w.env(), &second, 5).await.unwrap();
        let request =
            w.db.with_conn(|c| t::get_reverify(c, "tk-1"))
                .unwrap()
                .unwrap();
        assert_eq!(request.state, t::REVERIFY_AGREED);
        let rows: i64 =
            w.db.with_conn(|c| {
                c.query_row("SELECT COUNT(*) FROM task_audits", [], |r| r.get(0))
                    .map_err(Into::into)
            })
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[tokio::test]
    async fn there_must_be_a_verdict_to_give_a_second_opinion_on() {
        let w = World::code(merged_pr_github(CLEAN_DIFF));
        let err =
            w.db.with_conn(|c| t::request_reverify(c, "tk-1"))
                .unwrap_err();
        assert!(err.to_string().contains("no verdict yet"), "{err}");
        let err =
            w.db.with_conn(|c| t::request_reverify(c, "tk-nope"))
                .unwrap_err();
        assert!(err.to_string().contains("no task"), "{err}");
    }
}

// Reviews by a helper session on a lane with quota (`reviewer_helpers`): no ceiling is set.
mod helper_reviews {
    use super::*;
    use crate::tasks::verify::helper_reviewer::HelperReviewer;
    use crate::tasks::verify::helper_reviewer::fake::{ScriptedRunner, open, shut};
    use hq_db::harness_sessions_registry::{self as registry, NewSession, Placement};
    use std::time::Duration;

    fn helper_world(gh: FakeGitHub) -> World {
        let mut w = World::code(gh);
        w.cfg.reviewer_monthly_ceiling_usd = None;
        w.cfg.reviewer_helpers = true;
        sync(&w.db, &w.cfg);
        w
    }

    fn reviewer(
        lanes: Vec<crate::harness_session::choose::Lane>,
        runner: &Arc<ScriptedRunner>,
    ) -> HelperReviewer {
        HelperReviewer::new(Ok(lanes), runner.clone(), Duration::from_secs(1))
    }

    #[tokio::test]
    async fn with_no_ceiling_a_task_in_review_gets_a_verdict_from_a_helper() {
        let w = helper_world(merged_pr_github(CLEAN_DIFF));
        assert!(w.cfg.reviewer_monthly_ceiling_usd.is_none());
        let pass = w
            .answer("pass", &["pr_state", "required_checks"], &[])
            .await;
        let runner = ScriptedRunner::new(vec![("claude-code", Ok(pass))]);
        let done = w
            .verify_with(&reviewer(vec![open("claude-code")], &runner))
            .await;
        assert!(completed(&done), "{done:?}");
        assert_eq!(runner.lanes_run(), ["claude-code"]);
        let prompt = runner.ran.lock().unwrap()[0].1.clone();
        // The evidence goes in fenced as data, and the helper is told to report and change nothing.
        assert!(prompt.contains("<observations>") && prompt.contains("report_review"));
        assert!(prompt.contains("do not edit, create or delete anything"));
        assert_eq!(verdicts(&w.db)[0].verdict, "pass");
    }

    #[tokio::test]
    async fn a_lane_over_its_limit_is_skipped() {
        let w = helper_world(merged_pr_github(CLEAN_DIFF));
        let pass = w
            .answer("pass", &["pr_state", "required_checks"], &[])
            .await;
        let runner = ScriptedRunner::new(vec![("codex", Ok(pass))]);
        let lanes = vec![
            shut("claude-code", "at its quota block line"),
            open("codex"),
        ];
        let done = w.verify_with(&reviewer(lanes, &runner)).await;
        assert!(completed(&done), "{done:?}");
        assert_eq!(
            runner.lanes_run(),
            ["codex"],
            "the lane at its line never ran"
        );
    }

    #[tokio::test]
    async fn with_no_usable_lane_the_task_waits_and_says_why_without_telling_the_owner() {
        let w = helper_world(merged_pr_github(CLEAN_DIFF));
        let runner = ScriptedRunner::new(vec![]);
        let lanes = vec![
            shut("claude-code", "at its quota block line"),
            shut("opencode", "not installed on this host"),
        ];
        let done = w.verify_with(&reviewer(lanes, &runner)).await;
        assert!(
            matches!(&done, Finished::Deferred { waiting_for: WaitingFor::Verifier, reason, .. }
                if reason.contains("claude-code (at its quota block line)") && reason.contains("opencode")),
            "{done:?}"
        );
        assert!(runner.lanes_run().is_empty());
        assert!(verdicts(&w.db).is_empty(), "waiting is not a verdict");
        assert_eq!(
            get(&w.db).status,
            t::STATUS_READY_FOR_REVIEW,
            "never passed"
        );

        // A host that cannot be reached waits the same way.
        let down = HelperReviewer::new(
            Err(anyhow!("host unreachable: no route")),
            runner.clone(),
            Duration::from_secs(1),
        );
        let done = w.verify_with(&down).await;
        assert!(
            matches!(&done, Finished::Deferred { waiting_for: WaitingFor::Verifier, reason, .. } if reason.contains("host unreachable")),
            "{done:?}"
        );
    }

    #[tokio::test]
    async fn a_helper_that_fails_to_review_leaves_the_task_waiting_for_a_lane() {
        let w = helper_world(merged_pr_github(CLEAN_DIFF));
        let runner = ScriptedRunner::new(vec![("claude-code", Err(anyhow!("gave no verdict")))]);
        let done = w
            .verify_with(&reviewer(vec![open("claude-code")], &runner))
            .await;
        assert!(
            matches!(&done, Finished::Deferred { waiting_for: WaitingFor::Verifier, reason, .. } if reason.contains("gave no verdict")),
            "{done:?}"
        );
    }

    #[tokio::test]
    async fn a_lane_that_did_not_do_the_work_is_asked_first() {
        let w = helper_world(merged_pr_github(CLEAN_DIFF));
        // The worker ran on claude-code, which the owner's order lists first.
        w.db.with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id: "hs-worker",
                    harness: "claude-code",
                    label: "work",
                    cwd: "/t",
                    mission_id: Some("tk-1"),
                    placement: Placement {
                        host: "native",
                        agent_name: "hs-worker",
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
        let pass = w
            .answer("pass", &["pr_state", "required_checks"], &[])
            .await;
        let runner =
            ScriptedRunner::new(vec![("codex", Ok(pass.clone())), ("claude-code", Ok(pass))]);
        let lanes = vec![open("claude-code"), open("codex")];
        let done = w.verify_with(&reviewer(lanes, &runner)).await;
        assert!(completed(&done), "{done:?}");
        assert_eq!(runner.lanes_run(), ["codex"]);
    }

    #[tokio::test]
    async fn a_tier_2_task_needs_two_families_and_waits_for_a_lane_when_it_has_one() {
        let w = helper_world(merged_pr_github(SKIP_DIFF));
        assert_eq!(w.evidence().await.tier, 2);
        let ok = w
            .answer(
                "pass",
                &["pr_state", "required_checks"],
                &[("skipped_test", true)],
            )
            .await;
        // Two lanes of one family are one opinion, and that is a wait for a lane, not for the owner.
        let runner = ScriptedRunner::new(vec![("claude-code", Ok(ok.clone()))]);
        let lanes = vec![
            open("claude-code"),
            shut("codex", "at its quota block line"),
        ];
        let done = w.verify_with(&reviewer(lanes, &runner)).await;
        assert!(
            matches!(&done, Finished::Deferred { waiting_for: WaitingFor::Verifier, reason, .. } if reason.contains("another lane")),
            "{done:?}"
        );
        // With a lane of another family it goes ahead.
        let runner = ScriptedRunner::new(vec![("claude-code", Ok(ok.clone())), ("codex", Ok(ok))]);
        let lanes = vec![open("claude-code"), open("codex")];
        let done = w.verify_with(&reviewer(lanes, &runner)).await;
        assert!(
            matches!(
                &done,
                Finished::Recorded {
                    moved: Moved::Held,
                    ..
                }
            ),
            "{done:?}"
        );
        assert_eq!(runner.lanes_run(), ["claude-code", "codex"]);
        assert_eq!(
            verdicts(&w.db).last().unwrap().independence,
            "different_model"
        );
    }

    #[tokio::test]
    async fn the_usd_ceiling_is_not_consulted_for_a_helper_review() {
        // A ceiling already used up would stop a model review; it does not stop a helper.
        let mut w = helper_world(merged_pr_github(CLEAN_DIFF));
        w.cfg.reviewer_monthly_ceiling_usd = Some(0.01);
        let pass = w
            .answer("pass", &["pr_state", "required_checks"], &[])
            .await;
        let runner = ScriptedRunner::new(vec![("claude-code", Ok(pass))]);
        let done = w
            .verify_with(&reviewer(vec![open("claude-code")], &runner))
            .await;
        assert!(completed(&done), "{done:?}");
    }

    #[tokio::test]
    async fn two_lanes_of_unknown_models_are_one_family_unless_the_owner_names_them() {
        let w = helper_world(merged_pr_github(SKIP_DIFF));
        let ok = w
            .answer(
                "pass",
                &["pr_state", "required_checks"],
                &[("skipped_test", true)],
            )
            .await;
        let lanes = || vec![open("cursor"), open("opencode")];
        let runner = ScriptedRunner::new(vec![
            ("cursor", Ok(ok.clone())),
            ("opencode", Ok(ok.clone())),
        ]);
        let done = w.verify_with(&reviewer(lanes(), &runner)).await;
        assert!(
            matches!(&done, Finished::Deferred { waiting_for: WaitingFor::Owner, reason, .. } if reason.contains("reviewer_lane_families")),
            "two multi-model lanes are not two opinions: {done:?}"
        );
        let declared = std::collections::BTreeMap::from([
            ("cursor".to_string(), "anthropic".to_string()),
            ("opencode".to_string(), "openai".to_string()),
        ]);
        let runner = ScriptedRunner::new(vec![("cursor", Ok(ok.clone())), ("opencode", Ok(ok))]);
        let done = w
            .verify_with(&reviewer(lanes(), &runner).with_families(declared))
            .await;
        assert!(
            matches!(
                &done,
                Finished::Recorded {
                    moved: Moved::Held,
                    ..
                }
            ),
            "{done:?}"
        );
    }

    #[tokio::test]
    async fn the_wait_is_stored_before_a_helper_starts_and_a_task_spends_a_bounded_time() {
        let w = helper_world(merged_pr_github(CLEAN_DIFF));
        let seen = Arc::new(Mutex::new(None));
        // A runner that looks at the task's wait while it is "running".
        struct Peek(Arc<Mutex<Option<String>>>, Arc<Database>);
        #[async_trait::async_trait]
        impl crate::tasks::verify::helper_reviewer::Runner for Peek {
            async fn run(
                &self,
                _lane: &str,
                _prompt: &str,
                _t: Duration,
            ) -> anyhow::Result<crate::harness_session::review_run::Ran> {
                let wait = self.1.with_conn(|c| t::current_wait(c, "tk-1"))?;
                *self.0.lock().unwrap() = wait.map(|w| w.reason);
                anyhow::bail!("gave no verdict")
            }
        }
        let db = Arc::new(w.db.clone());
        let helper = HelperReviewer::new(
            Ok(vec![open("claude-code")]),
            Arc::new(Peek(seen.clone(), db)),
            Duration::from_secs(300),
        );
        assert_eq!(
            crate::tasks::verify::reviewer::Reviewer::time_budget(&helper),
            Some(Duration::from_secs(600)),
            "two reviews at most, then the task waits"
        );
        let _ = w.verify_with(&helper).await;
        assert_eq!(
            seen.lock().unwrap().as_deref(),
            Some("a helper review is running")
        );
    }

    #[tokio::test]
    async fn a_review_that_is_not_the_dispatch_keeps_the_owners_wait() {
        let w = helper_world(merged_pr_github(CLEAN_DIFF));
        let pass = w
            .answer("pass", &["pr_state", "required_checks"], &[])
            .await;
        let owner_wait = || {
            w.db.with_conn(|c| {
                t::record_wait(
                    c,
                    "tk-1",
                    t::WAIT_OWNER,
                    "escalated: the owner decides",
                    3600,
                    chrono::Utc::now().timestamp(),
                )
                .map(|_| ())
            })
            .unwrap();
        };
        let wait_now = || {
            let wait = w.db.with_conn(|c| t::current_wait(c, "tk-1")).unwrap();
            let wait = wait.expect("a wait is stored");
            (wait.waiting_for, wait.reason)
        };
        let kept = (
            t::WAIT_OWNER.to_string(),
            "escalated: the owner decides".to_string(),
        );
        // A second opinion calls `review` directly.
        owner_wait();
        let runner = ScriptedRunner::new(vec![("claude-code", Ok(pass.clone()))]);
        let mut ev = w.evidence().await;
        let _ = review(
            &w.env(),
            &mut ev,
            "e2",
            &reviewer(vec![open("claude-code")], &runner),
        )
        .await;
        assert_eq!(runner.lanes_run(), ["claude-code"], "a review did run");
        assert_eq!(wait_now(), kept, "a second opinion");
        // A sweep records and moves nothing.
        let runner = ScriptedRunner::new(vec![("claude-code", Ok(pass))]);
        let _ = verify_task_as(
            &w.env(),
            &reviewer(vec![open("claude-code")], &runner),
            &get(&w.db),
            true,
            Disposition::Record,
        )
        .await
        .unwrap();
        assert_eq!(runner.lanes_run(), ["claude-code"]);
        let after = w.db.with_conn(|c| t::current_wait(c, "tk-1")).unwrap();
        assert!(
            after.is_none_or(|a| (a.waiting_for, a.reason) == kept),
            "a sweep"
        );
    }

    #[tokio::test]
    async fn a_lane_of_a_family_already_counted_is_skipped() {
        let w = helper_world(merged_pr_github(SKIP_DIFF));
        let ok = w
            .answer(
                "pass",
                &["pr_state", "required_checks"],
                &[("skipped_test", true)],
            )
            .await;
        // `cursor` is declared anthropic, the family of `claude-code`, which has just answered:
        // it would repeat that opinion, so the lane after it is asked instead.
        let runner = ScriptedRunner::new(vec![
            ("claude-code", Ok(ok.clone())),
            ("cursor", Ok(ok.clone())),
            ("codex", Ok(ok)),
        ]);
        let lanes = vec![open("claude-code"), open("cursor"), open("codex")];
        let helper = reviewer(lanes, &runner).with_families(
            [("cursor".to_string(), "anthropic".to_string())]
                .into_iter()
                .collect(),
        );
        let _ = w.verify_with(&helper).await;
        assert_eq!(runner.lanes_run(), ["claude-code", "codex"]);
    }

    #[tokio::test]
    async fn lanes_that_cannot_give_two_families_defer_to_the_owner_slowly() {
        let w = helper_world(merged_pr_github(SKIP_DIFF));
        let ok = w
            .answer(
                "pass",
                &["pr_state", "required_checks"],
                &[("skipped_test", true)],
            )
            .await;
        // Two set-up lanes of one family (`cursor` and `opencode` are both unknown), one of them
        // out of quota for now: waiting would never bring a second family.
        let runner = ScriptedRunner::new(vec![("cursor", Ok(ok))]);
        let lanes = vec![open("cursor"), shut("opencode", "at its quota block line")];
        let done = w.verify_with(&reviewer(lanes, &runner)).await;
        assert!(
            matches!(
                &done,
                Finished::Deferred { waiting_for: WaitingFor::Owner, reason, .. }
                    if reason.contains("reviewer_lane_families")
            ),
            "{done:?}"
        );
        assert!(runner.lanes_run().is_empty(), "no lane quota was spent");
        let wait =
            w.db.with_conn(|c| t::current_wait(c, "tk-1"))
                .unwrap()
                .expect("a wait is stored");
        assert_eq!(wait.waiting_for, t::WAIT_OWNER);
        let slow = wait.retry_at - chrono::Utc::now().timestamp();
        assert!(slow > 1_800 * 5, "the slow retry, not {slow}s");
    }
}
