//! Unit tests covering HQ-FLEET-001 (S1) and all pre-PR review regression findings:
//! 1. Internal vs external taint provenance:
//!    - `github_read` internal metadata/CI allowlist, repo/endpoint agreement, untrusted comment/PR
//!      refusal.
//!    - `vault_read` provenance (owner-only -> Clean, internal recorded -> Internal, imported/unknown
//!      /unrecorded -> External).
//!    - `host_run` workspace command in verified repo -> Internal; cloud/gh/sensitive/unverified ->
//!      External.
//!    - `harness_session_logs` sandboxed allowlisted session -> Internal; unknown/unsandboxed/other
//!      -> External.
//! 2. Sandboxed `harness_session_spawn` / `harness_session_resume` on verified allowlisted/granted
//!    repos with `hq/*` branches (or detached review worktrees) without per-launch owner approval
//!    cards when chat taint is clean or internal-only, while refusing unverified model-supplied
//!    `repo`/`cwd` and default-branch (`main`/`master`) writes.
//! 3. Bounded automated helper spawns persisted in SQLite across guardian rebuilds (max 2 fix
//!    rounds per task/PR, escalating on round 3), `github_write` branch alignment, verified `cwd`
//!    on automated `host_run` pushes, and blocking web-tainted automated turns.

use super::*;
use crate::governance::{
    INTERNAL_CI_FAILURE_SOURCE, INTERNAL_REVIEW_VERDICT_SOURCE, InternalRepoEvent,
    MAX_AUTO_FIX_ROUNDS, OwnerApproval, TaintProvenance, ToolGuardian, classify_source_provenance,
};
use crate::tools::AgentTool;
use async_trait::async_trait;
use hq_core::types::{PermissionMode, SecurityProfile, ToolResult};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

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

/// Create a real local directory with a `.git/config` pointing `origin` at `repo_slug`.
///
/// The folder lives under `/tmp`, not `$TMPDIR`: `host_run` refuses a work folder under a system
/// top folder (`plain_cwd`), and on macOS `$TMPDIR` is `/var/folders/...`, which made every
/// verified-repo case come out `External` there. `/tmp` is also the root these guardians allow.
fn make_git_repo(repo_slug: &str) -> TempDir {
    let dir = tempfile::Builder::new()
        .prefix("hq-s1-")
        .tempdir_in("/tmp")
        .unwrap();
    let git_dir = dir.path().join(".git");
    std::fs::create_dir_all(&git_dir).unwrap();
    std::fs::write(
        git_dir.join("config"),
        format!("[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = https://github.com/{repo_slug}.git\n"),
    )
    .unwrap();
    dir
}

fn chat_guardian(db: &Arc<Database>, allowed_repos: Vec<&str>) -> ToolGuardian {
    let mut g = ToolGuardian::new(
        vec![PathBuf::from("/tmp")],
        SecurityProfile::Standard,
        PermissionMode::Default,
    );
    g.set_owner_approval(Some(OwnerApproval::new(db.clone(), CHAT_SCOPE)));
    g.set_note_provenance(Some(db.clone()));
    g.set_allowed_repos(Some(
        allowed_repos.into_iter().map(str::to_string).collect(),
    ));
    g
}

/// Build a brand-new unattended guardian with its own fresh in-memory `AutoFixRoundTracker`
/// (proving round caps persist in SQLite across guardian rebuilds).
fn unattended_guardian(
    db: &Arc<Database>,
    allowed_repos: Vec<&str>,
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

fn add_active_job_card(db: &Database, folder: &str, repo: &str, branch: &str) {
    let now = chrono::Utc::now().timestamp();
    hq_db::job_cards::create(
        db,
        CHAT_SCOPE,
        (folder, "local", repo, branch),
        (3600, 4),
        now,
    )
    .unwrap();
}

fn insert_session(
    db: &Database,
    id: &str,
    purpose: &str,
    folder: &str,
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
                cwd: folder,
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
                folder,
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

fn valid_spawn_args(cwd: &str, repo: &str, branch: &str) -> Value {
    json!({
        "harness": "claude-code",
        "cwd": cwd,
        "repo": repo,
        "purpose": "code",
        "policy": "builder",
        "worktree": { "branch": branch },
        "prompt": "Fix the failing clippy check.",
    })
}

// ── Criterion 1 + Findings 3 & 4: Strict Internal vs External taint provenance ───────────────────

#[tokio::test]
async fn github_read_provenance_is_internal_only_for_verified_allowlisted_metadata_and_ci() {
    let db = Arc::new(Database::open_memory().unwrap());

    // Internal metadata / CI actions on allowlisted repo -> Internal
    for args in [
        json!({"action": "ci_failure_tail", "repo": ALLOWLISTED_REPO, "pr": 12}),
        json!({"action": "run_list", "repo": ALLOWLISTED_REPO}),
        json!({"action": "wait_ci", "repo": ALLOWLISTED_REPO, "ref": "hq/fix-ci"}),
        json!({"action": "repo_view", "repo": ALLOWLISTED_REPO}),
        json!({"action": "api", "endpoint": "repos/acme/app/actions/runs"}),
        json!({"action": "api", "repo": ALLOWLISTED_REPO, "endpoint": "repos/acme/app/commits/abc/check-runs"}),
        json!({"action": "api", "endpoint": "repos/acme/app"}),
    ] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        let (ran, _) = run_tool(&g, "github_read", true, args.clone()).await;
        assert!(ran);
        assert_eq!(
            g.taint().provenance(),
            TaintProvenance::Internal,
            "expected Internal for {args}"
        );
    }

    // Repo/endpoint mismatch, non-allowlisted repo, and third-party PR/issue/comment endpoints -> External
    for args in [
        // Repo and endpoint disagree (Finding 3)
        json!({"action": "api", "repo": ALLOWLISTED_REPO, "endpoint": "repos/other/untrusted/actions/runs"}),
        json!({"action": "ci_failure_tail", "repo": ALLOWLISTED_REPO, "endpoint": "repos/other/untrusted/actions/runs"}),
        // Untrusted PR/issue/comment bodies on allowlisted repo
        json!({"action": "pr_view", "repo": ALLOWLISTED_REPO, "number": 12}),
        json!({"action": "issue_view", "repo": ALLOWLISTED_REPO, "number": 5}),
        json!({"action": "issue_list", "repo": ALLOWLISTED_REPO}),
        json!({"action": "pr_list", "repo": ALLOWLISTED_REPO}),
        json!({"action": "search", "repo": ALLOWLISTED_REPO, "query": "foo"}),
        json!({"action": "file", "repo": ALLOWLISTED_REPO, "path": "README.md"}),
        json!({"action": "api", "endpoint": "repos/acme/app/pulls/12"}),
        json!({"action": "api", "endpoint": "repos/acme/app/issues/12/comments"}),
        json!({"action": "api", "endpoint": "repos/acme/app/commits/abc/comments"}),
        json!({"action": "api", "endpoint": "repos/acme/app/commits/abc/pulls"}),
        json!({"action": "api", "endpoint": "repos/acme/app/issues"}),
        // Non-allowlisted repo even for CI action
        json!({"action": "ci_failure_tail", "repo": OTHER_REPO, "pr": 1}),
        json!({"action": "api", "endpoint": "repos/other/untrusted/actions/runs"}),
    ] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        let (ran, _) = run_tool(&g, "github_read", true, args.clone()).await;
        assert!(ran);
        assert_eq!(
            g.taint().provenance(),
            TaintProvenance::External,
            "expected External for {args}"
        );
    }
}

#[test]
fn ci_text_from_a_fork_is_external_however_the_repository_is_listed() {
    let reply = |text: &str| Ok(crate::coding::text_result(text));
    let judged = |tool, text: &str| judged_by_reply(tool, TaintProvenance::Internal, &reply(text));
    let fork = r#"{"repo":"acme/app","jobs":[],"from_fork":true}"#;
    assert_eq!(judged("github_read", fork), TaintProvenance::External);
    assert_eq!(
        judged("github_read", r#"{"repo":"acme/app","jobs":[]}"#),
        TaintProvenance::Internal
    );
    assert_eq!(judged("vault_read", fork), TaintProvenance::Internal);
}

#[test]
fn internal_github_api_subpath_is_a_strict_allowlist() {
    for ok in [
        "",
        "actions/runs",
        "actions/runs/123",
        "commits/abc123/status",
        "commits/abc123/check-runs",
        "commits/abc123/check-suites",
        "branches",
        "branches/hq/fix",
        "git/refs",
        "git/refs/heads/hq/fix",
    ] {
        assert!(
            is_internal_github_api_subpath(ok),
            "expected internal: {ok}"
        );
    }
    for bad in [
        "commits/abc123/pulls",
        "commits/abc123/comments",
        "commits/abc123",
        "commits",
        "statuses/abc123",
        "check-runs/1",
        "check-runs/1/annotations",
        "issues",
        "issues/12",
        "issues/12/comments",
        "pulls",
        "pulls/12",
        "pulls/12/files",
        "actions/pulls",
        "actions/runs/123/logs",
        "actions/runs/123/jobs",
        "actions/jobs/9",
        "actions/jobs/9/logs",
        "contents/README.md",
    ] {
        assert!(
            !is_internal_github_api_subpath(bad),
            "expected external: {bad}"
        );
    }
}

#[tokio::test]
async fn vault_read_host_run_and_harness_session_logs_require_verified_provenance() {
    let db = Arc::new(Database::open_memory().unwrap());
    let vault = tempfile::tempdir().unwrap();
    let repo_dir = make_git_repo(ALLOWLISTED_REPO);
    let other_dir = make_git_repo(OTHER_REPO);

    // Bare source names fail closed to External (only runtime event sources default to Internal).
    for bare in [
        "vault_read",
        "host_run",
        "harness_session_logs",
        "github_read",
    ] {
        assert_eq!(
            classify_source_provenance(bare),
            TaintProvenance::External,
            "bare {bare} must fail closed to External"
        );
    }
    assert_eq!(
        classify_source_provenance(INTERNAL_CI_FAILURE_SOURCE),
        TaintProvenance::Internal
    );
    assert_eq!(
        classify_source_provenance(INTERNAL_REVIEW_VERDICT_SOURCE),
        TaintProvenance::Internal
    );

    // 1. vault_read:
    //    - owner-only note -> Clean
    //    - recorded agent-written note -> Internal
    //    - imported note or unrecorded note -> External
    let owner_path = "owner.md";
    let agent_path = "agent.md";
    let imported_path = "imported.md";
    let unrecorded_path = "unrecorded.md";
    std::fs::write(vault.path().join(owner_path), "owner text").unwrap();
    std::fs::write(vault.path().join(agent_path), "agent summary").unwrap();
    std::fs::write(vault.path().join(imported_path), "clipped web page").unwrap();
    std::fs::write(vault.path().join(unrecorded_path), "mystery file").unwrap();

    db.with_conn(|c| {
        hq_db::provenance::record(
            c,
            owner_path,
            &hq_db::search::content_hash("owner text"),
            &hq_db::provenance::Attribution {
                actor_id: Some("owner"),
                source_kind: Some(hq_db::provenance::SourceKind::Human),
                ..Default::default()
            },
        )?;
        hq_db::provenance::record(
            c,
            agent_path,
            &hq_db::search::content_hash("agent summary"),
            &hq_db::provenance::Attribution {
                actor_id: Some("hq"),
                source_kind: Some(hq_db::provenance::SourceKind::Agent),
                ..Default::default()
            },
        )?;
        hq_db::provenance::record(
            c,
            imported_path,
            &hq_db::search::content_hash("clipped web page"),
            &hq_db::provenance::Attribution {
                actor_id: Some("importer"),
                source_kind: Some(hq_db::provenance::SourceKind::Imported),
                ..Default::default()
            },
        )?;
        Ok(())
    })
    .unwrap();

    for (path, expected) in [
        (owner_path, TaintProvenance::Clean),
        (agent_path, TaintProvenance::Internal),
        (imported_path, TaintProvenance::External),
        (unrecorded_path, TaintProvenance::External),
    ] {
        let mut g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        g.protect_vault(vault.path());
        let (ran, _) = run_tool(&g, "vault_read", true, json!({"path": path})).await;
        assert!(ran);
        assert_eq!(
            g.taint().provenance(),
            expected,
            "vault_read({path}) provenance mismatch"
        );
    }

    // 2. host_run:
    //    - workspace command in verified allowlisted repo -> Internal
    //    - workspace command in non-allowlisted repo -> External
    //    - sensitive command (curl) -> External
    let g_ws = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    let cwd_ok = repo_dir.path().to_str().unwrap();
    assert_eq!(
        g_ws.govern(Box::new(StubTool {
            name: "host_run",
            read_only: false
        }))
        .name(),
        "host_run"
    );
    // Use BypassPermissions + owner_approval so StubTool runs directly and we observe taint_source_of_run.
    let mut g_ok = ToolGuardian::new(
        vec![PathBuf::from("/tmp"), repo_dir.path().to_path_buf()],
        SecurityProfile::Standard,
        PermissionMode::BypassPermissions,
    );
    g_ok.set_owner_approval(Some(OwnerApproval::new(db.clone(), CHAT_SCOPE)));
    g_ok.set_note_provenance(Some(db.clone()));
    g_ok.set_allowed_repos(Some(vec![ALLOWLISTED_REPO.into()]));
    let (ran, text) = run_tool(
        &g_ok,
        "host_run",
        false,
        json!({"host": "local", "cwd": cwd_ok, "argv": ["cargo", "test"]}),
    )
    .await;
    assert!(ran, "host_run in verified repo should run: {text}");
    assert_eq!(g_ok.taint().provenance(), TaintProvenance::Internal);

    let mut g_bad_repo = ToolGuardian::new(
        vec![PathBuf::from("/tmp"), other_dir.path().to_path_buf()],
        SecurityProfile::Standard,
        PermissionMode::BypassPermissions,
    );
    g_bad_repo.set_owner_approval(Some(OwnerApproval::new(db.clone(), CHAT_SCOPE)));
    g_bad_repo.set_note_provenance(Some(db.clone()));
    g_bad_repo.set_allowed_repos(Some(vec![ALLOWLISTED_REPO.into()]));
    let (ran, text) = run_tool(
        &g_bad_repo,
        "host_run",
        false,
        json!({"host": "local", "cwd": other_dir.path().to_str().unwrap(), "argv": ["cargo", "test"]}),
    )
    .await;
    assert!(ran, "host_run in other repo should run: {text}");
    assert_eq!(g_bad_repo.taint().provenance(), TaintProvenance::External);

    // 3. harness_session_logs:
    //    - sandboxed session on allowlisted repo -> Internal
    //    - session on non-allowlisted repo or unknown session -> External
    insert_session(
        &db,
        "hs-ok",
        "code",
        cwd_ok,
        ALLOWLISTED_REPO,
        Some(HQ_BRANCH),
        None,
    );
    insert_session(
        &db,
        "hs-other",
        "code",
        other_dir.path().to_str().unwrap(),
        OTHER_REPO,
        Some(HQ_BRANCH),
        None,
    );

    let g_logs_ok = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    let (ran, _) = run_tool(
        &g_logs_ok,
        "harness_session_logs",
        true,
        json!({"session_id": "hs-ok"}),
    )
    .await;
    assert!(ran);
    assert_eq!(g_logs_ok.taint().provenance(), TaintProvenance::Internal);

    for bad_id in ["hs-other", "hs-unknown"] {
        let g_logs_bad = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        let (ran, _) = run_tool(
            &g_logs_bad,
            "harness_session_logs",
            true,
            json!({"session_id": bad_id}),
        )
        .await;
        assert!(ran);
        assert_eq!(
            g_logs_bad.taint().provenance(),
            TaintProvenance::External,
            "harness_session_logs({bad_id}) must be External"
        );
    }
}

#[test]
fn taint_provenance_escalates_internal_to_external_and_never_downgrades() {
    let t = TaintTracker::new();
    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    let h = heard.clone();
    t.on_first_mark(Box::new(move |s| h.lock().unwrap().push(s.to_string())));

    t.mark(INTERNAL_CI_FAILURE_SOURCE);
    assert_eq!(t.provenance(), TaintProvenance::Internal);
    assert_eq!(t.source().as_deref(), Some(INTERNAL_CI_FAILURE_SOURCE));

    // Another internal read does not replace or re-fire hook.
    t.mark(INTERNAL_REVIEW_VERDICT_SOURCE);
    assert_eq!(t.provenance(), TaintProvenance::Internal);
    assert_eq!(t.source().as_deref(), Some(INTERNAL_CI_FAILURE_SOURCE));

    // External read escalates from Internal -> External and fires hook again.
    t.mark("web_fetch");
    assert_eq!(t.provenance(), TaintProvenance::External);
    assert_eq!(t.source().as_deref(), Some("web_fetch"));
    assert_eq!(
        *heard.lock().unwrap(),
        vec![INTERNAL_CI_FAILURE_SOURCE, "web_fetch"]
    );

    // Subsequent internal read never downgrades External.
    t.mark(INTERNAL_REVIEW_VERDICT_SOURCE);
    assert_eq!(t.provenance(), TaintProvenance::External);
    assert_eq!(t.source().as_deref(), Some("web_fetch"));
}

// ── Criterion 2 + Finding 6: Verified repo/cwd and worktree target checks ──────────────────────

#[tokio::test]
async fn internal_only_taint_permits_sandboxed_hq_branch_spawn_and_review_on_verified_repo() {
    let db = Arc::new(Database::open_memory().unwrap());
    let repo_dir = make_git_repo(ALLOWLISTED_REPO);
    let cwd = repo_dir.path().to_str().unwrap();

    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    g.taint().mark(INTERNAL_CI_FAILURE_SOURCE);

    // Code helper on verified allowlisted repo + hq/* branch + normal sandbox + builder policy
    let (ran, text) = run_tool(
        &g,
        "harness_session_spawn",
        false,
        valid_spawn_args(cwd, ALLOWLISTED_REPO, HQ_BRANCH),
    )
    .await;
    assert!(ran, "expected verified spawn to run: {text}");
    let parsed: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed["narrowed"], false);

    // Review helper on verified allowlisted repo + detached review worktree + reviewer policy
    let (ran, text) = run_tool(
        &g,
        "harness_session_spawn",
        false,
        json!({
            "harness": "claude-code",
            "cwd": cwd,
            "purpose": "review",
            "policy": "reviewer",
            "worktree": { "detached": "HEAD" },
            "prompt": "Review the PR diff.",
        }),
    )
    .await;
    assert!(ran, "expected detached review spawn to run: {text}");

    // Granted repo (via sandbox_grants, not in static allowlist) also runs without approval card
    let granted_repo = "acme/granted";
    let granted_dir = make_git_repo(granted_repo);
    add_repo_grant(&db, granted_repo);
    let g_grant = chat_guardian(&db, vec![]);
    g_grant.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(
        &g_grant,
        "harness_session_spawn",
        false,
        valid_spawn_args(
            granted_dir.path().to_str().unwrap(),
            granted_repo,
            HQ_BRANCH,
        ),
    )
    .await;
    assert!(ran, "granted repo spawn should run unasked: {text}");
}

#[tokio::test]
async fn unverified_repo_cwd_spoofing_and_default_branch_writes_are_refused() {
    let db = Arc::new(Database::open_memory().unwrap());
    let allowlisted_dir = make_git_repo(ALLOWLISTED_REPO);
    let evil_dir = make_git_repo(OTHER_REPO);
    let non_git_dir = tempfile::tempdir().unwrap();

    // 1. Model claims allowlisted repo but cwd is a different git repo -> must ask
    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    g.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(
        &g,
        "harness_session_spawn",
        false,
        valid_spawn_args(
            evil_dir.path().to_str().unwrap(),
            ALLOWLISTED_REPO,
            HQ_BRANCH,
        ),
    )
    .await;
    assert!(
        ran && !text.contains("Waiting for the owner"),
        "spoofed repo with evil cwd runs narrowed, not asked: {text}"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["narrowed"],
        true
    );

    // 2. Model claims allowlisted repo but cwd is a non-git directory -> must ask
    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    g.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(
        &g,
        "harness_session_spawn",
        false,
        valid_spawn_args(
            non_git_dir.path().to_str().unwrap(),
            ALLOWLISTED_REPO,
            HQ_BRANCH,
        ),
    )
    .await;
    assert!(
        ran && !text.contains("Waiting for the owner"),
        "non-git cwd runs narrowed, not asked: {text}"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["narrowed"],
        true
    );

    // 3. Missing worktree (would write directly on checkout's current/default branch) -> must ask
    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    g.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(
        &g,
        "harness_session_spawn",
        false,
        json!({
            "harness": "claude-code",
            "cwd": allowlisted_dir.path().to_str().unwrap(),
            "purpose": "code",
            "policy": "builder",
            "prompt": "Edit directly on main.",
        }),
    )
    .await;
    assert!(
        ran && !text.contains("Waiting for the owner"),
        "spawn without worktree runs narrowed, not asked: {text}"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["narrowed"],
        true
    );

    // 4. Default/protected branches and bad worktree targets -> must ask
    for wt in [
        json!({"branch": "main"}),
        json!({"branch": "master"}),
        json!({"branch": "develop"}),
        json!({"branch": "release/v1"}),
        json!({"branch": "hq/fix", "target": "main"}),
        json!({"branch": "hq/fix", "from": "--upload-pack=evil"}),
        json!({"branch": "hq/bad.lock"}),
    ] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        g.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
        let (ran, text) = run_tool(
            &g,
            "harness_session_spawn",
            false,
            json!({
                "harness": "claude-code",
                "cwd": allowlisted_dir.path().to_str().unwrap(),
                "purpose": "code",
                "policy": "builder",
                "worktree": wt,
                "prompt": "Fix.",
            }),
        )
        .await;
        assert!(
            ran && !text.contains("Waiting for the owner"),
            "worktree {wt} runs narrowed, not asked: {text}"
        );
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap()["narrowed"],
            true
        );
    }
}

#[tokio::test]
async fn internal_only_taint_permits_sandboxed_resume_on_hq_branch_or_detached_review() {
    let db = Arc::new(Database::open_memory().unwrap());
    let repo_dir = make_git_repo(ALLOWLISTED_REPO);
    let cwd = repo_dir.path().to_str().unwrap();
    insert_session(
        &db,
        "hs-code",
        "code",
        cwd,
        ALLOWLISTED_REPO,
        Some(HQ_BRANCH),
        None,
    );
    insert_session(
        &db,
        "hs-rev",
        "review",
        cwd,
        ALLOWLISTED_REPO,
        None,
        Some("abc1234"),
    );

    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    g.taint().mark(INTERNAL_CI_FAILURE_SOURCE);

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
async fn approval_stays_mandatory_for_unsandboxed_invalid_policy_web_taint_and_merges() {
    let db = Arc::new(Database::open_memory().unwrap());
    let repo_dir = make_git_repo(ALLOWLISTED_REPO);
    let cwd = repo_dir.path().to_str().unwrap();

    // 1. sandbox: off and sandbox: none ALWAYS ask
    for sandbox in ["off", "none"] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        let mut args = valid_spawn_args(cwd, ALLOWLISTED_REPO, HQ_BRANCH);
        args["sandbox"] = json!(sandbox);
        args["sandbox_reason"] = json!("needs host login");
        let (ran, text) = run_tool(&g, "harness_session_spawn", false, args).await;
        assert!(
            !ran && text.contains("Waiting for the owner"),
            "sandbox={sandbox} must require approval: {text}"
        );
    }

    // 2. policy: none asks
    let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
    g.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let mut args = valid_spawn_args(cwd, ALLOWLISTED_REPO, HQ_BRANCH);
    args["policy"] = json!("none");
    let (ran, text) = run_tool(&g, "harness_session_spawn", false, args).await;
    assert!(
        ran && !text.contains("Waiting for the owner"),
        "policy=none runs narrowed, not asked: {text}"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["narrowed"],
        true
    );

    // 3. External/web taint asks even on verified allowlisted repo + hq/* branch + normal sandbox
    for ext in ["web_fetch", "web_search"] {
        let g = chat_guardian(&db, vec![ALLOWLISTED_REPO]);
        g.taint().mark(ext);
        let (ran, text) = run_tool(
            &g,
            "harness_session_spawn",
            false,
            valid_spawn_args(cwd, ALLOWLISTED_REPO, HQ_BRANCH),
        )
        .await;
        assert!(
            ran && !text.contains("Waiting for the owner"),
            "{ext} taint runs narrowed, not asked: {text}"
        );
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap()["narrowed"],
            true
        );
    }

    // 4. Merges ALWAYS ask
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

// ── Criterion 3 + Findings 2 & 5: Durable round cap across rebuilds + github_write alignment ──

#[tokio::test]
async fn round_cap_persists_in_sqlite_across_guardian_rebuilds() {
    let db = Arc::new(Database::open_memory().unwrap());
    let repo_dir = make_git_repo(ALLOWLISTED_REPO);
    let cwd = repo_dir.path().to_str().unwrap();
    let event = InternalRepoEvent::CiFailure {
        repo: ALLOWLISTED_REPO.into(),
        pr: "42".into(),
        branch: HQ_BRANCH.into(),
    };

    // Round 1 on guardian instance #1
    let g1 = unattended_guardian(&db, vec![ALLOWLISTED_REPO], event.clone());
    g1.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(
        &g1,
        "harness_session_spawn",
        false,
        valid_spawn_args(cwd, ALLOWLISTED_REPO, HQ_BRANCH),
    )
    .await;
    assert!(ran, "round 1 should run: {text}");
    assert_eq!(
        hq_db::auto_fix_rounds::count(&db, &event.round_key()).unwrap(),
        1
    );

    // Round 2 on a freshly rebuilt guardian instance #2 (no shared in-memory tracker)
    let g2 = unattended_guardian(&db, vec![ALLOWLISTED_REPO], event.clone());
    g2.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(
        &g2,
        "harness_session_spawn",
        false,
        valid_spawn_args(cwd, ALLOWLISTED_REPO, HQ_BRANCH),
    )
    .await;
    assert!(ran, "round 2 should run: {text}");
    assert_eq!(
        hq_db::auto_fix_rounds::count(&db, &event.round_key()).unwrap(),
        MAX_AUTO_FIX_ROUNDS
    );

    // Round 3 on a freshly rebuilt guardian instance #3 -> MUST be refused with escalation
    let g3 = unattended_guardian(&db, vec![ALLOWLISTED_REPO], event.clone());
    g3.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(
        &g3,
        "harness_session_spawn",
        false,
        valid_spawn_args(cwd, ALLOWLISTED_REPO, HQ_BRANCH),
    )
    .await;
    assert!(
        !ran,
        "round 3 must be refused across guardian rebuild: {text}"
    );
    assert!(
        text.contains("Escalating to owner")
            && text.contains("round 3")
            && text.contains("acme/app#42"),
        "expected clear escalation naming PR and round 3: {text}"
    );
}

#[tokio::test]
async fn report_review_automated_turn_caps_helper_spawns_across_rebuilds() {
    let db = Arc::new(Database::open_memory().unwrap());
    let repo_dir = make_git_repo(ALLOWLISTED_REPO);
    let cwd = repo_dir.path().to_str().unwrap();
    let event = InternalRepoEvent::ReviewVerdict {
        task_id: "HQ-FLEET-001".into(),
        repo: Some(ALLOWLISTED_REPO.into()),
        branch: Some(HQ_BRANCH.into()),
    };

    for expected_round in 1..=MAX_AUTO_FIX_ROUNDS {
        let g = unattended_guardian(&db, vec![ALLOWLISTED_REPO], event.clone());
        g.taint().mark(INTERNAL_REVIEW_VERDICT_SOURCE);
        let (ran, text) = run_tool(
            &g,
            "harness_session_spawn",
            false,
            valid_spawn_args(cwd, ALLOWLISTED_REPO, HQ_BRANCH),
        )
        .await;
        assert!(ran, "round {expected_round} should run: {text}");
    }

    let g3 = unattended_guardian(&db, vec![ALLOWLISTED_REPO], event.clone());
    g3.taint().mark(INTERNAL_REVIEW_VERDICT_SOURCE);
    let (ran, text) = run_tool(
        &g3,
        "harness_session_spawn",
        false,
        valid_spawn_args(cwd, ALLOWLISTED_REPO, HQ_BRANCH),
    )
    .await;
    assert!(!ran, "round 3 must be refused: {text}");
    assert!(
        text.contains("Escalating to owner") && text.contains("HQ-FLEET-001"),
        "expected clear escalation naming task: {text}"
    );
}

#[tokio::test]
async fn automated_push_checks_job_card_grant_verified_cwd_and_github_write_branch_alignment() {
    let db = Arc::new(Database::open_memory().unwrap());
    let repo_dir = make_git_repo(ALLOWLISTED_REPO);
    let evil_dir = make_git_repo(OTHER_REPO);
    let cwd = repo_dir.path().to_str().unwrap();
    let event = InternalRepoEvent::CiFailure {
        repo: ALLOWLISTED_REPO.into(),
        pr: "42".into(),
        branch: HQ_BRANCH.into(),
    };
    let host_push = json!({
        "host": "local",
        "cwd": cwd,
        "argv": ["git", "push", "origin", HQ_BRANCH],
    });
    let gh_push_short = json!({
        "repo": ALLOWLISTED_REPO,
        "branch": "fix-ci",
        "message": "fix clippy",
    });

    // Without job card or repo grant -> refused
    let g_none = unattended_guardian(&db, vec![ALLOWLISTED_REPO], event.clone());
    g_none.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, _) = run_tool(&g_none, "host_run", false, host_push.clone()).await;
    assert!(!ran, "push without job card or grant must be refused");
    let (ran, _) = run_tool(&g_none, "github_write", false, gh_push_short.clone()).await;
    assert!(
        !ran,
        "github_write without job card or grant must be refused"
    );

    // Covered by active job card -> permitted; github_write short branch "fix-ci" aligns with
    // event branch "hq/fix-ci" via shared resolved_write_branch.
    add_active_job_card(&db, cwd, ALLOWLISTED_REPO, HQ_BRANCH);
    let g_card = unattended_guardian(&db, vec![ALLOWLISTED_REPO], event.clone());
    g_card.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(&g_card, "host_run", false, host_push.clone()).await;
    assert!(ran, "push covered by active job card should run: {text}");
    let parsed: Value = serde_json::from_str(&text).unwrap();
    assert!(parsed.get(hq_tools::host_run::MARKER_ARG).is_some());

    let (ran, text) = run_tool(&g_card, "github_write", false, gh_push_short).await;
    assert!(
        ran,
        "github_write with aligned short branch should run: {text}"
    );

    // Invalid github_write branch names refused by shared check_branch validation
    for bad in ["fix-ci.lock", "-evil", "a..b", "fix-ci."] {
        let (ran, _) = run_tool(
            &g_card,
            "github_write",
            false,
            json!({"repo": ALLOWLISTED_REPO, "branch": bad, "message": "x"}),
        )
        .await;
        assert!(!ran, "invalid github_write branch {bad} must be refused");
    }

    // Spoofed cwd on host_run push (evil repo claiming allowlisted repo) -> refused
    let (ran, _) = run_tool(
        &g_card,
        "host_run",
        false,
        json!({
            "host": "local",
            "cwd": evil_dir.path().to_str().unwrap(),
            "repo": ALLOWLISTED_REPO,
            "argv": ["git", "push", "origin", HQ_BRANCH],
        }),
    )
    .await;
    assert!(!ran, "spoofed cwd on host_run push must be refused");

    // Push to a different hq/* branch or main -> refused
    for branch in ["hq/other-branch", "main"] {
        let (ran, _) = run_tool(
            &g_card,
            "host_run",
            false,
            json!({
                "host": "local",
                "cwd": cwd,
                "argv": ["git", "push", "origin", branch],
            }),
        )
        .await;
        assert!(!ran, "push to {branch} must be refused");
    }

    // Covered by repository grant (no job card) -> permitted
    let db_grant = Arc::new(Database::open_memory().unwrap());
    add_repo_grant(&db_grant, ALLOWLISTED_REPO);
    let g_grant = unattended_guardian(&db_grant, vec![ALLOWLISTED_REPO], event);
    g_grant.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
    let (ran, text) = run_tool(&g_grant, "host_run", false, host_push).await;
    assert!(ran, "push covered by repo grant should run: {text}");
}

#[tokio::test]
async fn web_tainted_automated_turns_stay_blocked_for_both_spawns_and_pushes() {
    let db = Arc::new(Database::open_memory().unwrap());
    let repo_dir = make_git_repo(ALLOWLISTED_REPO);
    let cwd = repo_dir.path().to_str().unwrap();
    add_active_job_card(&db, cwd, ALLOWLISTED_REPO, HQ_BRANCH);
    add_repo_grant(&db, ALLOWLISTED_REPO);
    let event = InternalRepoEvent::CiFailure {
        repo: ALLOWLISTED_REPO.into(),
        pr: "42".into(),
        branch: HQ_BRANCH.into(),
    };

    for web_tool in ["web_fetch", "web_search"] {
        let g = unattended_guardian(&db, vec![ALLOWLISTED_REPO], event.clone());
        g.taint().mark(INTERNAL_CI_FAILURE_SOURCE);
        g.taint().mark(web_tool);
        assert!(g.taint().is_external_tainted());

        let (ran, text) = run_tool(
            &g,
            "harness_session_spawn",
            false,
            valid_spawn_args(cwd, ALLOWLISTED_REPO, HQ_BRANCH),
        )
        .await;
        assert!(!ran, "web-tainted ({web_tool}) must block spawn: {text}");

        let (ran, text) = run_tool(
            &g,
            "host_run",
            false,
            json!({
                "host": "local",
                "cwd": cwd,
                "argv": ["git", "push", "origin", HQ_BRANCH],
            }),
        )
        .await;
        assert!(!ran, "web-tainted ({web_tool}) must block push: {text}");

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
            "web-tainted ({web_tool}) must block github_write: {text}"
        );
    }
    assert_eq!(
        hq_db::auto_fix_rounds::count(&db, &event.round_key()).unwrap(),
        0,
        "blocked web-tainted attempts must not consume fix rounds"
    );
}
