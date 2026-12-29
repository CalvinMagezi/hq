use super::*;
use crate::backend::{BackendCapabilities, BackendError, BackendRequest};
use async_trait::async_trait;

/// A no-op backend: `authorize_and_resolve` never calls `start()`, so this
/// only needs to exist and be named — exactly what registering a fleet
/// harness for capability-negotiation tests requires.
struct StubBackend {
    name: String,
}

#[async_trait]
impl SessionBackend for StubBackend {
    fn name(&self) -> &str {
        &self.name
    }
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities::buffered_cli()
    }
    async fn start(
        &self,
        _request: &BackendRequest,
    ) -> Result<crate::backend::BackendEventStream, BackendError> {
        Err(BackendError::Unavailable(
            "StubBackend::start should not be called in these tests".to_string(),
        ))
    }
}

struct DummyProvider;

#[async_trait]
impl LlmProvider for DummyProvider {
    fn name(&self) -> &str {
        "dummy"
    }
    async fn chat(
        &self,
        _request: &hq_llm::provider::ChatRequest,
    ) -> anyhow::Result<hq_llm::provider::ChatResponse> {
        anyhow::bail!("DummyProvider::chat should not be called in these tests")
    }
    async fn chat_stream(
        &self,
        _request: &hq_llm::provider::ChatRequest,
    ) -> anyhow::Result<
        std::pin::Pin<
            Box<
                dyn tokio_stream::Stream<Item = anyhow::Result<hq_llm::provider::StreamChunk>>
                    + Send,
            >,
        >,
    > {
        anyhow::bail!("DummyProvider::chat_stream should not be called in these tests")
    }
}

/// A service with a registry containing one known leaf/text-only harness
/// ("groq") and one known agentic harness ("claude-code").
/// A shell a child is given whether or not the machine running the tests has a sandbox.
fn unsandboxed_shell() -> crate::bash_sandbox::BashSettings {
    crate::bash_sandbox::BashSettings {
        sandbox: hq_core::config::BashSandboxMode::BestEffort,
        ..Default::default()
    }
}

fn service_with_fleet() -> AgentService {
    let entries: Vec<(String, Arc<dyn SessionBackend>)> = vec![
        (
            "groq".to_string(),
            Arc::new(StubBackend {
                name: "groq".to_string(),
            }) as Arc<dyn SessionBackend>,
        ),
        (
            "claude-code".to_string(),
            Arc::new(StubBackend {
                name: "claude-code".to_string(),
            }) as Arc<dyn SessionBackend>,
        ),
    ];
    let registry = Arc::new(BackendRegistry::from_backends(entries, "claude-code"));
    AgentService::new(
        Arc::new(DummyProvider),
        PathBuf::from("/tmp"),
        vec![PathBuf::from("/tmp")],
        SessionConfig::default(),
        SecurityProfile::Guarded,
        0,
        3,
        Duration::from_secs(60),
    )
    .with_backend_registry(Some(registry))
}

#[test]
fn file_editing_request_against_leaf_harness_is_rejected() {
    let service = service_with_fleet();
    let mut req = ChildRequest::new("t1", "fix the bug");
    req.backend = Some("groq".to_string());
    req.files_in_scope = vec!["src/main.rs".to_string()];

    let err = service
        .authorize_and_resolve(&req)
        .expect_err("a leaf harness should refuse file-editing work loudly");
    assert!(err.contains("groq"));
    assert!(err.contains("text-only"));
    assert!(err.contains("src/main.rs"));
}

#[test]
fn file_editing_request_against_agentic_harness_resolves() {
    let service = service_with_fleet();
    let mut req = ChildRequest::new("t1", "fix the bug");
    req.backend = Some("claude-code".to_string());
    req.files_in_scope = vec!["src/main.rs".to_string()];

    let resolution = service
        .authorize_and_resolve(&req)
        .expect("a tool-capable harness should be able to take file-editing work");
    assert_eq!(resolution.resolved_backend, "claude-code");
}

#[test]
fn pure_reasoning_request_against_leaf_harness_still_resolves() {
    // No files_in_scope named — nothing implies this child needs tool
    // access, so the leaf harness is a legitimate choice.
    let service = service_with_fleet();
    let mut req = ChildRequest::new("t1", "summarize this");
    req.backend = Some("groq".to_string());

    let resolution = service
        .authorize_and_resolve(&req)
        .expect("a pure-reasoning request should not trip the capability check");
    assert_eq!(resolution.resolved_backend, "groq");
}

#[test]
fn file_editing_request_against_unknown_harness_resolves_or_fails_on_registry_only() {
    // Unknown harness names default to "agentic" (is_agentic_harness's own
    // documented safe default), so the capability check must not be what
    // rejects this — only "not in the registry" should.
    let service = service_with_fleet();
    let mut req = ChildRequest::new("t1", "fix the bug");
    req.backend = Some("some-new-harness".to_string());
    req.files_in_scope = vec!["src/main.rs".to_string()];

    let err = service
        .authorize_and_resolve(&req)
        .expect_err("harness isn't registered, so resolution should fail");
    assert!(err.contains("not available in the registry"));
}

/// FR-056: a subagent inherits the parent's session config verbatim aside
/// from the deliberate model/budget routing in `build_child_session` — there
/// is no `ChildRequest` field, tool argument, or per-role override that can
/// impose a turn-count ceiling on a child (`SessionConfig` has no such field
/// to set).
#[test]
fn subagent_child_session_has_no_turn_limit_to_impose() {
    let service = service_with_fleet();
    let req = ChildRequest::new("t1", "unbounded task");
    let resolution = service.authorize_and_resolve(&req).unwrap();
    let run_ctx = RunCtx {
        parent_run_id: "parent-1".to_string(),
        sink: None,
        parent_messages: None,
        seq: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        ledger: crate::agents::ledger::Ledger::open(
            None,
            &crate::agents::ChildPlan::single(req.clone()),
            &crate::agents::ChildExecContext::default(),
            false,
        ),
    };
    let child = service.build_child_session(&req, &resolution, &run_ctx, "child-1");
    // The parent used `SessionConfig::default()`; the child keeps its
    // wall-clock cap unchanged since nothing in `ChildRequest` can touch it.
    assert_eq!(
        child.config().max_duration_secs,
        SessionConfig::default().max_duration_secs
    );
}

fn child_for_vault(vault: &std::path::Path) -> AgentSession {
    let service = AgentService::new(
        Arc::new(DummyProvider),
        vault.to_path_buf(),
        vec![vault.to_path_buf()],
        SessionConfig::default(),
        SecurityProfile::Guarded,
        0,
        3,
        Duration::from_secs(60),
    );
    let req = ChildRequest::new("t1", "deploy the thing");
    let resolution = service.authorize_and_resolve(&req).unwrap();
    let run_ctx = RunCtx {
        parent_run_id: "parent-1".to_string(),
        sink: None,
        parent_messages: None,
        seq: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        ledger: crate::agents::ledger::Ledger::open(
            None,
            &crate::agents::ChildPlan::single(req.clone()),
            &crate::agents::ChildExecContext::default(),
            false,
        ),
    };
    service.build_child_session(&req, &resolution, &run_ctx, "child-1")
}

#[test]
fn child_session_gets_the_skill_catalog_and_load_skill_when_the_vault_has_skills() {
    let empty = tempfile::tempdir().unwrap();
    let without = child_for_vault(empty.path());
    assert!(
        !without
            .system_prompt()
            .unwrap_or_default()
            .contains("Available HQ Skills")
    );

    let vault = tempfile::tempdir().unwrap();
    let skill = hq_core::skills_dir(vault.path()).join("deploy-pwa");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\ndescription: \"Deploy the PWA\"\nhints:\n  - caddy\n---\nbody",
    )
    .unwrap();
    let with = child_for_vault(vault.path());
    assert!(with.system_prompt().unwrap().contains("deploy-pwa"));
    assert_eq!(with.tool_count(), without.tool_count() + 1);
}

/// Built-ins reach a child through the catalog, not the vault: an active built-in is listed from
/// the text embedded in the binary even when the vault holds no mirror of it. A confined `coder`
/// child is told to `load_skill` the no-shell variant, so both engineering skills must show.
#[test]
fn a_coder_child_in_a_vault_without_a_mirror_sees_the_active_built_ins() {
    use hq_tools::skill_model::shipped::active_for;
    use hq_tools::skill_model::shipped::set_active_for_this_thread;

    let active = active_for(&hq_core::config::HqConfig::default());
    let _now = set_active_for_this_thread(Some(&active));
    let vault = tempfile::tempdir().unwrap();
    assert!(!hq_core::skills_dir(vault.path()).exists(), "no mirror");

    let service = AgentService::new(
        Arc::new(DummyProvider),
        vault.path().to_path_buf(),
        vec![vault.path().to_path_buf()],
        SessionConfig::default(),
        SecurityProfile::Guarded,
        0,
        3,
        Duration::from_secs(60),
    );
    let mut req = ChildRequest::new("t1", "edit the checkout");
    req.agent_type = hq_core::types::SubagentType::Coder;
    let resolution = service.authorize_and_resolve(&req).unwrap();
    let run_ctx = RunCtx {
        parent_run_id: "parent-1".to_string(),
        sink: None,
        parent_messages: None,
        seq: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        ledger: crate::agents::ledger::Ledger::open(
            None,
            &crate::agents::ChildPlan::single(req.clone()),
            &crate::agents::ChildExecContext::default(),
            false,
        ),
    };
    let child = service.build_child_session(&req, &resolution, &run_ctx, "child-1");
    let prompt = child.system_prompt().unwrap();
    for name in ["hq-engineering-edge", "hq-engineering-core"] {
        assert!(
            prompt.contains(name),
            "{name} is in the coder child's catalog"
        );
    }
}

/// HQ's reading tools go to an explorer only, and not to a confined one or one sent to a model
/// the call named.
#[test]
fn only_an_explorer_on_the_parents_side_gets_the_lookup_tools() {
    let vault = tempfile::tempdir().unwrap();
    let told = |lookups: bool, adjust: &dyn Fn(&mut ChildRequest)| {
        let mut service = AgentService::new(
            Arc::new(DummyProvider),
            vault.path().to_path_buf(),
            vec![vault.path().to_path_buf()],
            SessionConfig::default(),
            SecurityProfile::Guarded,
            0,
            3,
            Duration::from_secs(60),
        );
        if lookups {
            service = service.with_lookup_tools(Arc::new(|| {
                vec![Box::new(crate::coding::LsTool) as Box<dyn crate::tools::AgentTool>]
            }));
        }
        let mut req = ChildRequest::new("t1", "look around");
        req.agent_type = hq_core::types::SubagentType::Explorer;
        adjust(&mut req);
        let resolution = service.authorize_and_resolve(&req).unwrap();
        let run_ctx = RunCtx {
            parent_run_id: "parent-1".to_string(),
            sink: None,
            parent_messages: None,
            seq: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            ledger: crate::agents::ledger::Ledger::open(
                None,
                &crate::agents::ChildPlan::single(req.clone()),
                &crate::agents::ChildExecContext::default(),
                false,
            ),
        };
        let child = service.build_child_session(&req, &resolution, &run_ctx, "child-1");
        let prompt = child.system_prompt().unwrap();
        prompt.contains("vault, tasks and GitHub:")
    };
    assert!(told(true, &|_| {}));
    assert!(!told(false, &|_| {}));
    let general = |r: &mut ChildRequest| r.agent_type = hq_core::types::SubagentType::General;
    assert!(!told(true, &general));
    let named = |r: &mut ChildRequest| r.model = Some("another-model".to_string());
    assert!(!told(true, &named));
    let root = vault.path().to_path_buf();
    let confined = |r: &mut ChildRequest| r.allowed_paths = Some(vec![root.clone()]);
    assert!(!told(true, &confined));
}

/// A read-only parent must not be able to hand its work to a child that may write.
#[test]
fn children_run_under_the_parents_permission_mode_and_nested_ones_too() {
    use hq_core::types::PermissionMode;

    let service = service_with_fleet();
    let paths = vec![PathBuf::from("/tmp")];
    assert!(matches!(
        service
            .child_guardian(paths.clone(), false)
            .permission_mode(),
        PermissionMode::Default
    ));

    let read_only = service.with_permission_mode(PermissionMode::DontAsk);
    assert!(matches!(
        read_only
            .child_guardian(paths.clone(), false)
            .permission_mode(),
        PermissionMode::DontAsk
    ));
    assert!(matches!(
        read_only
            .child_service()
            .child_guardian(paths, false)
            .permission_mode(),
        PermissionMode::DontAsk
    ));
}

#[test]
fn a_confined_child_has_file_tools_and_no_shell() {
    let provider: Arc<dyn LlmProvider> = Arc::new(DummyProvider);
    let config = SessionConfig::default();
    let root = [std::path::PathBuf::from("/tmp/hq-confined")];
    let names = |confined: bool| -> Vec<String> {
        service_with_fleet()
            .with_bash_settings(unsandboxed_shell())
            .build_inprocess_tools(&config, &provider, &root, confined, false, false)
            .iter()
            .map(|t| t.name().to_string())
            .collect()
    };
    assert!(names(false).iter().any(|n| n == "bash"));
    let confined = names(true);
    assert!(confined.iter().any(|n| n == "edit_file"), "{confined:?}");
    assert!(
        confined
            .iter()
            .all(|n| hq_tool_api::traits::has(n, hq_tool_api::traits::Trait::ConfinedChild)),
        "{confined:?}"
    );
    assert!(!confined.iter().any(|n| n == "bash"));
}

/// The explorer role is told it cannot write or edit. It has no tool that could, in a confined
/// folder or out of one, and keeps what it needs to look.
#[test]
fn an_explorer_has_only_tools_that_look() {
    use hq_core::types::SubagentType;

    let provider: Arc<dyn LlmProvider> = Arc::new(DummyProvider);
    let config = SessionConfig::default();
    let root = [std::path::PathBuf::from("/tmp/hq-confined")];
    let names = |confined: bool, read_only: bool| -> Vec<String> {
        service_with_fleet()
            .build_inprocess_tools(&config, &provider, &root, confined, false, read_only)
            .iter()
            .map(|t| t.name().to_string())
            .collect()
    };
    let mut explorer = ChildRequest::new("e", "look");
    explorer.agent_type = SubagentType::Explorer;
    assert!(child_is_read_only(&explorer));
    assert!(!child_is_read_only(&ChildRequest::new("g", "look")));
    for confined in [true, false] {
        let looking = names(confined, true);
        for denied in hq_tool_api::traits::names(hq_tool_api::traits::Trait::ReadOnlyDenied) {
            assert!(
                !looking.iter().any(|n| n == denied),
                "{denied} in {looking:?}"
            );
        }
        for kept in [
            "read_file",
            "document_outline",
            "read_symbol",
            "find_files",
            "grep",
            "list_dir",
        ] {
            assert!(
                looking.iter().any(|n| n == kept),
                "{kept} missing: {looking:?}"
            );
        }
    }
    // A coder still edits and a general child still decomposes.
    let working = names(true, false);
    assert!(
        working
            .iter()
            .any(|n| n == "edit_file" || n == "write_file")
    );
    assert!(working.iter().any(|n| n == "spawn_subagents"));
}

#[test]
fn only_a_confined_child_of_a_service_that_asks_for_it_can_check_pages() {
    let provider: Arc<dyn LlmProvider> = Arc::new(DummyProvider);
    let config = SessionConfig::default();
    let root = [std::path::PathBuf::from("/tmp/hq-confined")];
    let has = |service: AgentService, confined: bool| {
        service
            .build_inprocess_tools(&config, &provider, &root, confined, false, false)
            .iter()
            .any(|t| t.name() == "web_check")
    };
    assert_eq!(
        has(service_with_fleet().with_page_checks(), true),
        cfg!(unix)
    );
    assert!(!has(service_with_fleet().with_page_checks(), false));
    assert!(!has(service_with_fleet(), true));
}

#[test]
fn confining_a_service_limits_every_child_it_starts() {
    let root = std::path::PathBuf::from("/tmp/hq-confined");
    let service = service_with_fleet().confined_to(Some(root.clone()));
    assert_eq!(service.allowed_paths, [root]);
    assert!(service.confined);
    let open = service_with_fleet().confined_to(None);
    assert!(!open.confined);
}

/// A child of a chat that asks the owner asks too, so delegation cannot skip the owner.
#[test]
fn children_ask_the_owner_when_the_parent_does_and_nested_ones_too() {
    let paths = vec![PathBuf::from("/tmp")];
    let service = service_with_fleet();
    assert!(!service.child_guardian(paths.clone(), false).asks_owner());
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let asking =
        service.with_owner_approval(Some(crate::governance::OwnerApproval::new(db, "web:t1")));
    assert!(asking.child_guardian(paths.clone(), false).asks_owner());
    assert!(
        asking
            .child_service()
            .child_guardian(paths, false)
            .asks_owner()
    );
}

/// A verifier, or any child whose goal names a URL, can fetch the page; others cannot.
#[test]
fn a_verifier_or_a_url_goal_gets_web_fetch() {
    use hq_core::types::SubagentType;

    let provider: Arc<dyn LlmProvider> = Arc::new(DummyProvider);
    let config = SessionConfig::default();
    let root = [std::path::PathBuf::from("/tmp")];
    let has_web = |req: &ChildRequest| -> bool {
        service_with_fleet()
            .build_inprocess_tools(
                &config,
                &provider,
                &root,
                false,
                child_wants_web(req),
                false,
            )
            .iter()
            .any(|t| t.name() == "web_fetch")
    };
    let mut verifier = ChildRequest::new("v", "check the four prices");
    verifier.agent_type = SubagentType::Verifier;
    assert!(has_web(&verifier));
    assert!(has_web(&ChildRequest::new(
        "g",
        "read https://example.com/price and summarize"
    )));
    assert!(!has_web(&ChildRequest::new("g", "refactor the parser")));
}

/// With the parent's search settings, a child looks things up as its parent does; a child kept
/// to one folder still cannot leave it.
#[test]
fn a_child_can_search_the_web_unless_it_is_confined() {
    use hq_core::types::SubagentType;

    let provider: Arc<dyn LlmProvider> = Arc::new(DummyProvider);
    let config = SessionConfig::default();
    let root = [std::path::PathBuf::from("/tmp")];
    let service = service_with_fleet().with_web_search(crate::agents::WebSearchSettings {
        searxng_url: None,
        brave_api_key: None,
        native: true,
    });
    let web_tools = |req: &ChildRequest, confined: bool| -> Vec<String> {
        service
            .build_inprocess_tools(
                &config,
                &provider,
                &root,
                confined,
                child_wants_web(req),
                child_is_read_only(req),
            )
            .iter()
            .map(|t| t.name().to_string())
            .filter(|n| n.starts_with("web_"))
            .collect()
    };
    let mut explorer = ChildRequest::new("e", "which lenders are licensed here");
    explorer.agent_type = SubagentType::Explorer;
    assert_eq!(web_tools(&explorer, false), ["web_search", "web_fetch"]);
    let general = ChildRequest::new("g", "compare the two options");
    assert_eq!(web_tools(&general, false), ["web_search", "web_fetch"]);
    assert!(web_tools(&explorer, true).is_empty());
}
