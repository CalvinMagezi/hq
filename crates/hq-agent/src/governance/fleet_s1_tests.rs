//! Unit tests covering every acceptance criterion for HQ-FLEET-001 (S1):
//! 1. Internal vs external taint provenance.
//! 2. Sandboxed `harness_session_spawn` / `harness_session_resume` on allowlisted/granted repos
//!    with `hq/*` branches (or detached review worktrees) without per-launch owner approval cards
//!    when chat taint is clean or internal-only, while keeping approval mandatory for
//!    `sandbox: off/none`, non-allowlisted repos, non-`hq/*` branches, invalid policies, external
//!    taint, and merges.
//! 3. Bounded automated helper spawns (max 2 fix rounds per task/PR, escalating on round 3) and
//!    pushes to the existing `hq/*` branch on internal repo events (CI failure on `hq/*` PR or
//!    `report_review` verdict on a tracked task) when covered by an active `job_card` or repository
//!    grant, while keeping web-tainted automated turns blocked.

use super::*;
use crate::governance::{
    AutoFixRoundTracker, INTERNAL_CI_FAILURE_SOURCE, INTERNAL_REVIEW_VERDICT_SOURCE,
    InternalRepoEvent, MAX_AUTO_FIX_ROUNDS, OwnerApproval, TaintProvenance, ToolGuardian,
};
use crate::tools::AgentTool;
use async_trait::async_trait;
use hq_core::types::{PermissionMode, SecurityProfile, ToolResult};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const CHAT_SCOPE: &str = "web:s1-test";
const ALLOWLISTED_REPO: &str = "acme/app";
const OTHER_REPO: &str = "other/untrusted";
const HQ_BRANCH: &str = "hq/fix-ci";

struct StubTool {
    name: &'static str,
    read_only: bool,
}

#[async_trait]
impl AgentTool for StubTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "stub tool for S1 governance tests"
    }

    fn parameters(&self) -> Value {
        json!({})
    }

    fn is_read_only(&self) -> bool {
        self.read_only
    }

    async fn execute(&self, _id: &str, mut args: Value) -> anyhow::Result<ToolResult> {
        args["narrowed"] = hq_tools::harness_session::narrow::active().into();
        Ok(crate::coding::text_result(args.to_string()))
    }
}

async fn run_tool(
    guardian: &ToolGuardian,
    name: &'static str,
    read_only: bool,
    args: Value,
) -> (bool, String) {
    let tool = guardian.govern(Box::new(StubTool { name, read_only }));
    let res = tool.execute("call-1", args).await.unwrap();
    let text = res
        .content
        .first()
        .map(|c| c.text.clone())
        .unwrap_or_default();
    let ran = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("narrowed").cloned())
        .is_some();
    (ran, text)
}

fn chat_guardian(db: &Arc<Database>, allowed_repos: Vec<&str>) -> ToolGuardian {
    let mut g = ToolGuardian::new(
        vec![PathBuf::from("/tmp")],
        SecurityProfile::Standard,
        PermissionMode::Default,
    );
    g.set_owner_approval(Some(OwnerApproval::new(db.clone(), CHAT_SCOPE)));
    g.set_allowed_repos(Some(
        allowed_repos.into_iter().map(str::to_string).collect(),
    ));
    g
}

fn unattended_guardian(
    db: &Arc<Database>,
    allowed_repos: Vec<&str>,
    rounds: AutoFixRoundTracker,
    event: InternalRepoEvent,
) -> ToolGuardian {
    let mut g = ToolGuardian::new(
        vec![PathBuf::from("/tmp")],
        SecurityProfile::Standard,
        PermissionMode::Default,
    );
    g.set_note_provenance(Some(db.clone()));
    g.set_job_scope(Some(CHAT_SCOPE.to_string()));
    g.set_allowed_repos(Some(
        allowed_repos.into_iter().map(str::to_string).collect(),
    ));
    g.set_auto_fix_rounds(rounds);
    g.taint().set_unattended();
    g.taint().set_internal_repo_event(event);
    g
}

fn add_repo_grant(db: &Database, repo: &str) {
    let now = chrono::Utc::now().timestamp();
    hq_db::sandbox_grants::add_rule(
        db,
        &format!("{}{repo}", hq_db::sandbox_grants::REPO_SCOPE),
        "egress",
        "registry.npmjs.org:443",
        "standing repo grant",
        now,
        Some(now + 3600),
    )
    .unwrap();
}

fn add_active_job_card(db: &Database, repo: &str, branch: &str) {
    let now = chrono::Utc::now().timestamp();
    hq_db::job_cards::create(
        db,
        CHAT_SCOPE,
        ("/work/app", "local", repo, branch),
        (3600, 4),
        now,
    )
    .unwrap();
}

fn insert_session(
    db: &Database,
    id: &str,
    purpose: &str,
    repo: &str,
    branch: Option<&str>,
    detached: Option<&str>,
) {
    db.with_conn(|c| {
        hq_db::harness_sessions_registry::insert(
            c,
            &hq_db::harness_sessions_registry::NewSession {
                id,
                harness: "claude-code",
                label: "worker",
                cwd: "/work/app",
                mission_id: None,
                placement: hq_db::harness_sessions_registry::Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: Some(purpose),
            },
        )?;
        hq_db::session_checkouts::record(
            c,
            &hq_db::session_checkouts::NewCheckout {
                session_id: id,
                folder: "/work/app",
                worktree: Some("/work/wt"),
                repo: Some(repo),
                branch,
                detached,
                owns: &[],
                head: Some("abc1234"),
            },
        )?;
        Ok(())
    })
    .unwrap();
}

fn valid_spawn_args(repo: &str, branch: &str) -> Value {
    json!({
        "harness": "claude-code",
        "cwd": "/work/app",
        "repo": repo,
        "purpose": "code",
        "policy": "builder",
        "worktree": { "branch": branch },
        "prompt": "Fix the failing clippy check.",
    })
}

// ── Criterion 1: Internal vs External taint provenance ─────────────────────────────────────────

#[tokio::test]
async fn internal_reads_are_distinguished_from_external_web_reads() {
    let db = Arc::new(Database::open_memory().unwrap());

    // github_read on allowlisted repo -> Internal
    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    let (ran, _) = run_tool(
        &g,
        "github_read",
        true,
        json!({"action": "ci_failure_tail", "repo": ALLOWLISTED_REPO, "pr": 12}),
    )
    .await;
    assert!(ran);
    assert_eq!(g.taint().provenance(), TaintProvenance::Internal);
    assert!(g.taint().is_tainted());
    assert!(g.taint().is_internal_only());
    assert!(!g.taint().is_external_tainted());

    // github_read via api endpoint on allowlisted repo -> Internal
    let g_api = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    let (ran, _) = run_tool(
        &g_api,
        "github_read",
        true,
        json!({"action": "api", "endpoint": "repos/acme/app/pulls/12"}),
    )
    .await;
    assert!(ran);
    assert_eq!(g_api.taint().provenance(), TaintProvenance::Internal);

    // github_read on non-allowlisted repo -> External
    let g_other = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    let (ran, _) = run_tool(
        &g_other,
        "github_read",
        true,
        json!({"action": "pr_view", "repo": OTHER_REPO, "number": 1}),
    )
    .await;
    assert!(ran);
    assert_eq!(g_other.taint().provenance(), TaintProvenance::External);
    assert!(g_other.taint().is_external_tainted());
    assert!(!g_other.taint().is_internal_only());

    // harness_session_logs, host_run, vault_read -> Internal
    for tool in ["harness_session_logs", "host_run", "vault_read"] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        g.taint().mark(tool);
        assert_eq!(
            g.taint().provenance(),
            TaintProvenance::Internal,
            "{tool} must be Internal"
        );
        assert!(g.taint().is_internal_only(), "{tool}");
        assert!(!g.taint().is_external_tainted(), "{tool}");
    }

    // web_fetch, web_search -> External
    for tool in ["web_fetch", "web_search"] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        g.taint().mark(tool);
        assert_eq!(
            g.taint().provenance(),
            TaintProvenance::External,
            "{tool} must be External"
        );
        assert!(g.taint().is_external_tainted(), "{tool}");
        assert!(!g.taint().is_internal_only(), "{tool}");
    }
}

#[test]
fn taint_provenance_escalates_internal_to_external_and_never_downgrades() {
    let t = TaintTracker::new();
    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    let h = heard.clone();
    t.on_first_mark(Box::new(move |s| h.lock().unwrap().push(s.to_string())));

    t.mark("vault_read");
    assert_eq!(t.provenance(), TaintProvenance::Internal);
    assert_eq!(t.source().as_deref(), Some("vault_read"));

    // Another internal read does not replace or re-fire hook.
    t.mark("harness_session_logs");
    assert_eq!(t.provenance(), TaintProvenance::Internal);
    assert_eq!(t.source().as_deref(), Some("vault_read"));

    // External read escalates from Internal -> External and fires hook again.
    t.mark("web_fetch");
    assert_eq!(t.provenance(), TaintProvenance::External);
    assert_eq!(t.source().as_deref(), Some("web_fetch"));
    assert_eq!(*heard.lock().unwrap(), vec!["vault_read", "web_fetch"]);

    // Subsequent internal read never downgrades External.
    t.mark("host_run");
    assert_eq!(t.provenance(), TaintProvenance::External);
    assert_eq!(t.source().as_deref(), Some("web_fetch"));
}

// ── Criterion 2: Unasked sandboxed launches on internal-only taint ─────────────────────────────

#[tokio::test]
async fn internal_only_taint_permits_sandboxed_hq_branch_spawn_and_review_without_approval_card() {
    let db = Arc::new(Database::open_memory().unwrap());

    for internal_source in [
        "harness_session_logs",
        "host_run",
        "vault_read",
        INTERNAL_CI_FAILURE_SOURCE,
    ] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        g.taint().mark(internal_source);

        // Code helper on allowlisted repo + hq/* branch + normal sandbox + builder policy
        let (ran, text) = run_tool(
            &g,
            "harness_session_spawn",
            false,
            valid_spawn_args(ALLOWLISTED_REPO, HQ_BRANCH),
        )
        .await;
        assert!(ran, "{internal_source}: expected spawn to run: {text}");
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["narrowed"], false, "{internal_source}: not narrowed");

        // Review helper on allowlisted repo + detached review worktree + reviewer policy
        let (ran, text) = run_tool(
            &g,
            "harness_session_spawn",
            false,
            json!({
                "harness": "claude-code",
                "cwd": "/work/app",
                "repo": ALLOWLISTED_REPO,
                "purpose": "review",
                "policy": "reviewer",
                "worktree": { "detached": "HEAD" },
                "prompt": "Review the PR diff.",
            }),
        )
        .await;
        assert!(
            ran,
            "{internal_source}: expected detached review spawn to run: {text}"
        );
    }

    // Granted repo (via sandbox_grants, not in static allowlist) also runs without approval card
    let granted_repo = "acme/granted";
    add_repo_grant(&db, granted_repo);
    let g_grant = chat_guardian(&db, vec![]);
    g_grant.taint().mark("vault_read");
    let (ran, text) = run_tool(
        &g_grant,
        "harness_session_spawn",
        false,
        valid_spawn_args(granted_repo, HQ_BRANCH),
    )
    .await;
    assert!(ran, "granted repo spawn should run unasked: {text}");
}

#[tokio::test]
async fn internal_only_taint_permits_sandboxed_resume_on_hq_branch_or_detached_review() {
    let db = Arc::new(Database::open_memory().unwrap());
    insert_session(
        &db,
        "hs-code",
        "code",
        ALLOWLISTED_REPO,
        Some(HQ_BRANCH),
        None,
    );
    insert_session(
        &db,
        "hs-rev",
        "review",
        ALLOWLISTED_REPO,
        None,
        Some("abc1234"),
    );

    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    g.taint().mark("harness_session_logs");

    for sid in ["hs-code", "hs-rev"] {
        let (ran, text) = run_tool(
            &g,
            "harness_session_resume",
            false,
            json!({"session_id": sid, "prompt": "Continue."}),
        )
        .await;
        assert!(ran, "{sid} resume should run without approval card: {text}");
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["narrowed"], false, "{sid}: not narrowed");
    }
}

#[tokio::test]
async fn approval_stays_mandatory_for_unsandboxed_non_allowlisted_non_hq_invalid_policy_web_taint_and_merges()
 {
    let db = Arc::new(Database::open_memory().unwrap());

    // 1. sandbox: off and sandbox: none ALWAYS ask (even clean + allowlisted + hq/*)
    for sandbox in ["off", "none"] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        let mut args = valid_spawn_args(ALLOWLISTED_REPO, HQ_BRANCH);
        args["sandbox"] = json!(sandbox);
        args["sandbox_reason"] = json!("needs host login");
        let (ran, text) = run_tool(&g, "harness_session_spawn", false, args).await;
        assert!(
            !ran && text.contains("Waiting for the owner"),
            "sandbox={sandbox} must require approval: {text}"
        );
    }

    // 2. Non-allowlisted repo asks when internally tainted
    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    g.taint().mark("vault_read");
    let (ran, text) = run_tool(
        &g,
        "harness_session_spawn",
        false,
        valid_spawn_args(OTHER_REPO, HQ_BRANCH),
    )
    .await;
    assert!(
        !ran && text.contains("Waiting for the owner"),
        "non-allowlisted repo must ask: {text}"
    );

    // 3. Non-hq/* branch asks when internally tainted
    for bad_branch in ["main", "master", "feature/foo", "hq/"] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        g.taint().mark("host_run");
        let (ran, text) = run_tool(
            &g,
            "harness_session_spawn",
            false,
            valid_spawn_args(ALLOWLISTED_REPO, bad_branch),
        )
        .await;
        assert!(
            !ran && text.contains("Waiting for the owner"),
            "branch={bad_branch} must ask: {text}"
        );
    }

    // 4. Detached worktree for code (non-review) asks
    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    g.taint().mark("vault_read");
    let (ran, text) = run_tool(
        &g,
        "harness_session_spawn",
        false,
        json!({
            "harness": "claude-code",
            "cwd": "/work/app",
            "repo": ALLOWLISTED_REPO,
            "purpose": "code",
            "policy": "builder",
            "worktree": { "detached": "HEAD" },
            "prompt": "Edit code.",
        }),
    )
    .await;
    assert!(
        !ran && text.contains("Waiting for the owner"),
        "detached worktree for non-review must ask: {text}"
    );

    // 5. policy: none asks
    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    g.taint().mark("vault_read");
    let mut args = valid_spawn_args(ALLOWLISTED_REPO, HQ_BRANCH);
    args["policy"] = json!("none");
    let (ran, text) = run_tool(&g, "harness_session_spawn", false, args).await;
    assert!(
        !ran && text.contains("Waiting for the owner"),
        "policy=none must ask: {text}"
    );

    // 6. External/web taint asks even on allowlisted repo + hq/* branch + normal sandbox
    for ext in ["web_fetch", "web_search"] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        g.taint().mark(ext);
        let (ran, text) = run_tool(
            &g,
            "harness_session_spawn",
            false,
            valid_spawn_args(ALLOWLISTED_REPO, HQ_BRANCH),
        )
        .await;
        assert!(
            !ran && text.contains("Waiting for the owner"),
            "{ext} taint must require approval: {text}"
        );
    }

    // 7. Merges ALWAYS ask (clean or internal-only tainted)
    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    let (ran, text) = run_tool(
        &g,
        "pr_merge",
        false,
        json!({"action": "merge", "prs": [{"pr": "acme/app#7", "sha": "abc123"}]}),
    )
    .await;
    assert!(!ran, "pr_merge merge must never run unasked: {text}");
}

// ── Criterion 3: Bounded automated repo-event turns ────────────────────────────────────────────

#[tokio::test]
async fn ci_failure_automated_turn_caps_helper_spawns_at_two_rounds_and_escalates_round_three() {
    let db = Arc::new(Database::open_memory().unwrap());
    let rounds = AutoFixRoundTracker::new();
    let event = InternalRepoEvent::CiFailure {
        repo: ALLOWLISTED_REPO.into(),
        pr: "42".into(),
        branch: HQ_BRANCH.into(),
    };

    // Round 1
    let g1 = unattended_guardian(&db, vec![ALLOWLISTED_REPO], rounds.clone(), event.clone());
    g1.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(
        &g1,
        "harness_session_spawn",
        false,
        valid_spawn_args(ALLOWLISTED_REPO, HQ_BRANCH),
    )
    .await;
    assert!(ran, "round 1 should run: {text}");
    assert_eq!(rounds.count(&event.round_key()), 1);

    // Round 2
    let g2 = unattended_guardian(&db, vec![ALLOWLISTED_REPO], rounds.clone(), event.clone());
    g2.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(
        &g2,
        "harness_session_spawn",
        false,
        valid_spawn_args(ALLOWLISTED_REPO, HQ_BRANCH),
    )
    .await;
    assert!(ran, "round 2 should run: {text}");
    assert_eq!(rounds.count(&event.round_key()), MAX_AUTO_FIX_ROUNDS);

    // Round 3 -> refused with clear escalation
    let g3 = unattended_guardian(&db, vec![ALLOWLISTED_REPO], rounds.clone(), event.clone());
    g3.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(
        &g3,
        "harness_session_spawn",
        false,
        valid_spawn_args(ALLOWLISTED_REPO, HQ_BRANCH),
    )
    .await;
    assert!(!ran, "round 3 must be refused: {text}");
    assert!(
        text.contains("Escalating to owner")
            && text.contains("round 3")
            && text.contains("acme/app#42"),
        "expected clear escalation naming PR and round 3: {text}"
    );
}

#[tokio::test]
async fn report_review_automated_turn_caps_helper_spawns_at_two_rounds_and_escalates_round_three() {
    let db = Arc::new(Database::open_memory().unwrap());
    let rounds = AutoFixRoundTracker::new();
    let event = InternalRepoEvent::ReviewVerdict {
        task_id: "HQ-FLEET-001".into(),
        repo: Some(ALLOWLISTED_REPO.into()),
        branch: Some(HQ_BRANCH.into()),
    };

    for expected_round in 1..=MAX_AUTO_FIX_ROUNDS {
        let g = unattended_guardian(&db, vec![ALLOWLISTED_REPO], rounds.clone(), event.clone());
        g.taint().mark(INTERNAL_REVIEW_VERDICT_SOURCE);
        let (ran, text) = run_tool(
            &g,
            "harness_session_spawn",
            false,
            valid_spawn_args(ALLOWLISTED_REPO, HQ_BRANCH),
        )
        .await;
        assert!(ran, "round {expected_round} should run: {text}");
    }

    let g3 = unattended_guardian(&db, vec![ALLOWLISTED_REPO], rounds.clone(), event.clone());
    g3.taint().mark(INTERNAL_REVIEW_VERDICT_SOURCE);
    let (ran, text) = run_tool(
        &g3,
        "harness_session_spawn",
        false,
        valid_spawn_args(ALLOWLISTED_REPO, HQ_BRANCH),
    )
    .await;
    assert!(!ran, "round 3 must be refused: {text}");
    assert!(
        text.contains("Escalating to owner") && text.contains("HQ-FLEET-001"),
        "expected clear escalation naming task: {text}"
    );
}

#[tokio::test]
async fn automated_internal_turn_permits_hq_push_only_when_covered_by_job_card_or_repo_grant() {
    let db = Arc::new(Database::open_memory().unwrap());
    let rounds = AutoFixRoundTracker::new();
    let event = InternalRepoEvent::CiFailure {
        repo: ALLOWLISTED_REPO.into(),
        pr: "42".into(),
        branch: HQ_BRANCH.into(),
    };
    let host_push = json!({
        "host": "local",
        "cwd": "/work/app",
        "argv": ["git", "push", "origin", HQ_BRANCH],
    });
    let gh_push = json!({
        "repo": ALLOWLISTED_REPO,
        "branch": HQ_BRANCH,
        "message": "fix clippy",
    });

    // Without job card or repo grant -> refused (even though repo is allowlisted)
    let g_none = unattended_guardian(&db, vec![ALLOWLISTED_REPO], rounds.clone(), event.clone());
    g_none.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(&g_none, "host_run", false, host_push.clone()).await;
    assert!(
        !ran,
        "push without job card or grant must be refused: {text}"
    );
    let (ran, text) = run_tool(&g_none, "github_write", false, gh_push.clone()).await;
    assert!(
        !ran,
        "github_write without job card or grant must be refused: {text}"
    );

    // Covered by active job card -> permitted
    add_active_job_card(&db, ALLOWLISTED_REPO, HQ_BRANCH);
    let g_card = unattended_guardian(&db, vec![ALLOWLISTED_REPO], rounds.clone(), event.clone());
    g_card.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(&g_card, "host_run", false, host_push.clone()).await;
    assert!(ran, "push covered by active job card should run: {text}");
    let parsed: Value = serde_json::from_str(&text).unwrap();
    assert!(
        parsed.get(hq_tools::host_run::MARKER_ARG).is_some(),
        "host_run marker must be set"
    );
    let (ran, text) = run_tool(&g_card, "github_write", false, gh_push.clone()).await;
    assert!(
        ran,
        "github_write covered by active job card should run: {text}"
    );

    // Push to a DIFFERENT branch than the event's existing hq/* branch -> refused
    let wrong_branch_push = json!({
        "host": "local",
        "cwd": "/work/app",
        "argv": ["git", "push", "origin", "hq/other-branch"],
    });
    let (ran, text) = run_tool(&g_card, "host_run", false, wrong_branch_push).await;
    assert!(
        !ran,
        "push to different hq/* branch must be refused: {text}"
    );

    // Push to main -> refused
    let main_push = json!({
        "host": "local",
        "cwd": "/work/app",
        "argv": ["git", "push", "origin", "main"],
    });
    let (ran, text) = run_tool(&g_card, "host_run", false, main_push).await;
    assert!(!ran, "push to main must be refused: {text}");

    // Covered by repository grant (no job card) -> permitted
    let db_grant = Arc::new(Database::open_memory().unwrap());
    add_repo_grant(&db_grant, ALLOWLISTED_REPO);
    let g_grant = unattended_guardian(
        &db_grant,
        vec![ALLOWLISTED_REPO],
        rounds.clone(),
        event.clone(),
    );
    g_grant.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(&g_grant, "host_run", false, host_push).await;
    assert!(ran, "push covered by repo grant should run: {text}");
}

#[tokio::test]
async fn web_tainted_automated_turns_stay_blocked_for_both_spawns_and_pushes() {
    let db = Arc::new(Database::open_memory().unwrap());
    add_active_job_card(&db, ALLOWLISTED_REPO, HQ_BRANCH);
    add_repo_grant(&db, ALLOWLISTED_REPO);
    let rounds = AutoFixRoundTracker::new();
    let event = InternalRepoEvent::CiFailure {
        repo: ALLOWLISTED_REPO.into(),
        pr: "42".into(),
        branch: HQ_BRANCH.into(),
    };

    for web_tool in ["web_fetch", "web_search"] {
        let g = unattended_guardian(&db, vec![ALLOWLISTED_REPO], rounds.clone(), event.clone());
        g.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
        // Reading untrusted web content escalates taint to External.
        g.taint().mark(web_tool);
        assert!(g.taint().is_external_tainted());

        let (ran, text) = run_tool(
            &g,
            "harness_session_spawn",
            false,
            valid_spawn_args(ALLOWLISTED_REPO, HQ_BRANCH),
        )
        .await;
        assert!(
            !ran,
            "web-tainted ({web_tool}) automated turn must block spawn: {text}"
        );

        let (ran, text) = run_tool(
            &g,
            "host_run",
            false,
            json!({
                "host": "local",
                "cwd": "/work/app",
                "argv": ["git", "push", "origin", HQ_BRANCH],
            }),
        )
        .await;
        assert!(
            !ran,
            "web-tainted ({web_tool}) automated turn must block host_run push: {text}"
        );

        let (ran, text) = run_tool(
            &g,
            "github_write",
            false,
            json!({
                "repo": ALLOWLISTED_REPO,
                "branch": HQ_BRANCH,
                "message": "fix",
            }),
        )
        .await;
        assert!(
            !ran,
            "web-tainted ({web_tool}) automated turn must block github_write push: {text}"
        );
    }
    assert_eq!(
        rounds.count(&event.round_key()),
        0,
        "blocked web-tainted attempts must not consume fix rounds"
    );
}
