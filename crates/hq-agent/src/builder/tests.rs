use super::*;

/// An `HqTool` that overrides `is_destructive()` against what its
/// `is_read_only()` would otherwise default to — proves `HqToolAdapter`
/// forwards the tool's real answer instead of re-deriving one.
struct ExplicitDestructiveHqTool;
#[async_trait::async_trait]
impl hq_tools::HqTool for ExplicitDestructiveHqTool {
    fn name(&self) -> &str {
        "explicit_destructive_hq_tool"
    }
    fn description(&self) -> &str {
        "test"
    }
    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({})
    }
    fn is_read_only(&self) -> bool {
        true
    }
    fn is_destructive(&self) -> bool {
        // Deliberately disagrees with the `!is_read_only()` default, so
        // the test can tell "forwarded" apart from "re-derived."
        true
    }
    async fn execute(&self, _: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        Ok(serde_json::json!("ok"))
    }
}

#[test]
fn hq_tool_adapter_forwards_is_destructive_instead_of_rederiving_it() {
    let adapter = HqToolAdapter {
        inner: Box::new(ExplicitDestructiveHqTool),
    };
    assert!(AgentTool::is_destructive(&adapter));
}

/// The adapter once kept a tool's own check to itself, so the owner was asked to approve calls the
/// tool then refused. Both kinds of check reach the gate now.
#[tokio::test]
async fn hq_tool_adapter_forwards_the_tools_own_check() {
    use hq_core::types::ValidationResult;
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let adapter = |inner: Box<dyn hq_tools::HqTool>| HqToolAdapter { inner };
    let charter = adapter(Box::new(hq_tools::charter::CharterTool::new(db.clone())));
    let topics = adapter(Box::new(hq_tools::topic_manage::TopicManageTool::new(db)));
    for (tool, args) in [
        // The tool's `validate`.
        (&charter, serde_json::json!({"action": "start"})),
        // Its argument check, for a tool that opted in.
        (&topics, serde_json::json!({"messages": "not a list"})),
    ] {
        let verdict = AgentTool::validate(tool, &args).await;
        assert!(
            matches!(verdict, ValidationResult::Err { .. }),
            "{}: {verdict:?}",
            AgentTool::name(tool)
        );
    }
}

#[test]
fn permission_preset_sets_both_security_profile_and_permission_mode() {
    let config = HqConfig::default();
    let builder =
        SessionBuilder::from_config(&config).permission_preset(PermissionPreset::WorkspaceWrite);
    assert!(matches!(
        builder.test_security_profile(),
        SecurityProfile::Guarded
    ));
    assert!(matches!(
        builder.test_permission_mode(),
        PermissionMode::AcceptEdits
    ));
}

#[test]
fn permission_mode_setter_is_independent_of_security_profile() {
    let config = HqConfig::default();
    let builder = SessionBuilder::from_config(&config)
        .security_profile(SecurityProfile::Admin)
        .permission_mode(PermissionMode::DontAsk);
    assert!(matches!(
        builder.test_security_profile(),
        SecurityProfile::Admin
    ));
    assert!(matches!(
        builder.test_permission_mode(),
        PermissionMode::DontAsk
    ));
}

/// A named no-op provider: proves which handle drives a session's turns
/// without ever touching the network (`chat`/`chat_stream` are unused).
struct NamedMockProvider(&'static str);

#[async_trait::async_trait]
impl LlmProvider for NamedMockProvider {
    fn name(&self) -> &str {
        self.0
    }
    async fn chat(
        &self,
        _request: &hq_llm::provider::ChatRequest,
    ) -> Result<hq_llm::provider::ChatResponse> {
        anyhow::bail!("NamedMockProvider::chat should not be called in this test")
    }
    async fn chat_stream(
        &self,
        _request: &hq_llm::provider::ChatRequest,
    ) -> Result<
        std::pin::Pin<
            Box<dyn tokio_stream::Stream<Item = Result<hq_llm::provider::StreamChunk>> + Send>,
        >,
    > {
        anyhow::bail!("NamedMockProvider::chat_stream should not be called in this test")
    }
}

/// Build a session whose config declares a CLI-primary `backends` chain,
/// optionally with an explicit `.provider(...)` override. No network call:
/// the CLI harness backend is always constructible and the mock provider is
/// never invoked during `build`.
async fn build_session_with_backends(provider: Option<Arc<dyn LlmProvider>>) -> AgentSession {
    use hq_core::config::{BackendEntry, BackendKind, BackendsConfig};

    let dir = std::env::temp_dir().join(format!(
        "hq-builder-provider-override-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let mut config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: dir.clone(),
        local_only: false,
        ..Default::default()
    };
    config.backends = BackendsConfig {
        primary: "copilot".to_string(),
        fallbacks: vec![],
        backends: vec![BackendEntry {
            name: "copilot".to_string(),
            kind: BackendKind::GithubCopilotCli,
            endpoint: None,
            credential_env: None,
            model: None,
            effort: None,
            wire: Default::default(),
            enabled: true,
            unix_socket: None,
            prompted_tools: false,
        }],
        ..Default::default()
    };

    let mut builder = SessionBuilder::from_config(&config).working_dir(dir);
    if let Some(provider) = provider {
        builder = builder.provider(provider);
    }
    builder
        .build()
        .await
        .expect("session should build without any network call")
}

#[tokio::test]
async fn configured_chain_drives_turns_without_a_provider_override() {
    // Baseline: with a `backends` chain and no override, the chain drives turns.
    let session = build_session_with_backends(None).await;
    assert_eq!(session.backend_name(), "provider-chain");
}

#[tokio::test]
async fn explicit_provider_override_takes_over_turns_even_with_backends_config() {
    // `.provider(...)` must override turn execution as documented: turns run
    // through the single ApiBackend adapter over the override (named after the
    // provider), not the configured chain.
    let provider: Arc<dyn LlmProvider> = Arc::new(NamedMockProvider("override-provider"));
    let session = build_session_with_backends(Some(provider)).await;
    assert_eq!(
        session.backend_name(),
        "override-provider",
        "explicit .provider(...) must drive turns, not the configured chain"
    );
}

/// Builds a session exactly the way `hq_agent::native_hq::run_native_hq` does
/// (same config shape, same "relay" model alias used by the live Telegram
/// bridge) so tests measure the real tool catalog a Telegram message would
/// get, with no network call — `build_provider_from_config` only constructs
/// lazy HTTP clients.
async fn build_measurement_session(profile: SessionProfile) -> AgentSession {
    build_measurement_session_with(profile, |_| {}).await
}

/// The same session, with the config adjusted first (an edition, a feature switched on).
pub(super) async fn build_measurement_session_with(
    profile: SessionProfile,
    adjust: impl FnOnce(&mut HqConfig),
) -> AgentSession {
    build_session_for(profile, false, adjust).await
}

/// The same session as the owner typing in their own chat (`live`), which is what the tools that
/// refuse any other turn (the test browser, their own Chrome, their screens) are offered to.
pub(super) async fn build_session_for(
    profile: SessionProfile,
    live: bool,
    adjust: impl FnOnce(&mut HqConfig),
) -> AgentSession {
    let dir = std::env::temp_dir().join(format!(
        "hq-builder-measure-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let mut config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: dir.clone(),
        local_only: false,
        ..Default::default()
    };
    config.relay.model = Some("relay".to_string());
    // The shell is offered whether or not the machine running the tests has a sandbox.
    config.governance.bash.sandbox = hq_core::config::BashSandboxMode::BestEffort;
    adjust(&mut config);

    let session_config = SessionConfig {
        model: "relay".to_string(),
        is_live_user_turn: live,
        ..SessionConfig::default()
    };

    SessionBuilder::from_config(&config)
        .working_dir(dir)
        .session_config(session_config)
        .session_profile(profile)
        .build()
        .await
        .expect("session should build without any network call")
}

/// A phone has no `git` and cannot swap its own binary, so a mobile chat session (web, Telegram,
/// `hq chat`) never offers either. Full is built beside it to show the names are real tools here,
/// not absent for another reason.
#[tokio::test]
async fn a_mobile_chat_session_offers_neither_git_nor_the_self_updater() {
    use hq_core::config::Profile;
    let names_for = |edition: Profile| async move {
        build_measurement_session_with(SessionProfile::Full, |config| {
            config.profile = edition;
            config.self_update.enabled = true;
        })
        .await
        .tool_names()
        .await
    };
    let full = names_for(Profile::Full).await;
    let mobile = names_for(Profile::Mobile).await;
    for name in ["git_status", "git_commit", "git_pr"] {
        assert!(full.iter().any(|n| n == name), "{name} missing from full");
        assert!(
            !mobile.iter().any(|n| n == name),
            "{name} offered on mobile"
        );
    }
    assert!(
        full.iter().any(|n| n.starts_with("self_update")),
        "full should offer the self-updater here, or the check below proves nothing: {full:?}"
    );
    assert!(
        !mobile.iter().any(|n| n.starts_with("self_update")),
        "a mobile session offered a self-update tool: {mobile:?}"
    );
    // What a phone is for is still there, including the tools that drive remote coding hosts.
    for name in ["bash", "read_file", "task_list"] {
        assert!(mobile.iter().any(|n| n == name), "{name} missing on mobile");
    }
}

/// Where a sandbox is required and there is none (a phone), no command could ever run: `bash` is
/// not offered, the prompt does not name it, and a call to it says which ways work.
#[tokio::test]
async fn a_device_with_no_sandbox_is_never_offered_the_shell() {
    use crate::bash_sandbox::{BashSettings, SandboxStatus, host_sandbox_status};
    let session = build_measurement_session_with(SessionProfile::Full, |config| {
        config.governance.bash.sandbox = hq_core::config::BashSandboxMode::Required;
    })
    .await;
    let refusing = host_sandbox_status(&BashSettings::default()) == SandboxStatus::Refusing;
    let names = session.tool_names().await;
    assert_eq!(names.iter().any(|n| n == "bash"), !refusing);
    if refusing {
        let prompt = session.system_prompt().unwrap_or_default();
        assert!(!prompt.contains(hq_core::machine::SHELL_LINE), "{prompt}");
        let call = hq_core::types::ToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "curl https://example.com/logo.png"}),
        };
        let told = session.execute_tool(&call).await.unwrap_err().to_string();
        assert!(
            told.contains("host_run") && told.contains("web_fetch"),
            "{told}"
        );
        assert!(!told.contains("best_effort"), "no config file: {told}");
    }
}

struct AutonomyRestrictedStub;

#[async_trait::async_trait]
impl AgentTool for AutonomyRestrictedStub {
    fn name(&self) -> &str {
        "acme_call_stub"
    }
    fn description(&self) -> &str {
        "stub"
    }
    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({})
    }
    fn requires_live_user_turn(&self) -> bool {
        true
    }
    async fn execute(
        &self,
        _id: &str,
        _args: serde_json::Value,
    ) -> Result<hq_core::types::ToolResult> {
        unreachable!("stub is never actually invoked in this test")
    }
}

/// Proves the autonomy gate cannot be bypassed via `AgentProfile.allow_tools`:
/// even an explicit, maximally-permissive vault profile for this exact agent
/// name allow-listing the stub tool by name must not resurrect it, because
/// `ToolGuardian::build_registry` excludes it before `tool_policy::filter`
/// ever runs.
#[tokio::test]
async fn autonomy_restricted_tool_excluded_even_with_allow_tools_override() {
    let dir = std::env::temp_dir().join(format!(
        "hq-builder-autonomy-gate-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.join("_system")).unwrap();
    std::fs::write(
        dir.join("_system").join("AGENT_PROFILES.yaml"),
        "mission-test:\n  allow_tools: [\"acme_call_stub\"]\n",
    )
    .unwrap();

    let config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: dir.clone(),
        ..Default::default()
    };

    let session_config = SessionConfig {
        agent_name: "mission-test".to_string(),
        is_live_user_turn: false, // explicit, though it's already the default
        ..SessionConfig::default()
    };

    let session = SessionBuilder::from_config(&config)
        .working_dir(dir)
        .session_config(session_config)
        .add_tool(Box::new(AutonomyRestrictedStub))
        .build()
        .await
        .expect("session should build without any network call");

    let names = session.tool_names().await;
    assert!(!names.contains(&"acme_call_stub".to_string()));
}

/// Companion to the above: the same tool, same allow-list, but a live user
/// turn — the tool must be present. Guards against the gate over-blocking.
#[tokio::test]
async fn autonomy_restricted_tool_present_for_a_live_session() {
    let dir = std::env::temp_dir().join(format!(
        "hq-builder-autonomy-gate-live-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: dir.clone(),
        ..Default::default()
    };

    let session_config = SessionConfig {
        agent_name: "hq".to_string(),
        is_live_user_turn: true,
        ..SessionConfig::default()
    };

    let session = SessionBuilder::from_config(&config)
        .working_dir(dir)
        .session_config(session_config)
        .add_tool(Box::new(AutonomyRestrictedStub))
        .build()
        .await
        .expect("session should build without any network call");

    let names = session.tool_names().await;
    assert!(names.contains(&"acme_call_stub".to_string()));
}

/// Regression test for the Task 6 incident: a Telegram "Remember the code word
/// plum42." message (classified `TaskType::Vault`) produced a ~23,074-token
/// request that Groq's 12,000 TPM rate limit rejected. Measurement (see
/// task-6-report.md) found `SessionBuilder` registers 71 tools as full,
/// non-deferred function-calling schemas — 35,825 bytes of serialized JSON
/// schema, ~8,956 estimated tokens — regardless of task type. Switching to
/// `SessionProfile::Weak` (the 9 tools already tagged `ToolPolicy::Weak`)
/// drops that to 9 tools / 3,306 bytes / ~826 tokens, an ~8,130-token
/// reduction. `configure_native_hq_builder` now applies `SessionProfile::Weak`
/// for `TaskType::Vault` prompts. This asserts that gating holds: the
/// Weak-profile tool set is a small, fixed fraction of the Standard set.
#[tokio::test]
async fn weak_session_profile_has_far_fewer_tools_than_standard() {
    let standard = build_measurement_session(SessionProfile::Standard).await;
    let weak = build_measurement_session(SessionProfile::Weak).await;

    assert!(
        standard.tool_count() >= 60,
        "expected the Standard-profile baseline to be dozens of tools (regardless \
         of task type) — got {}; if this fails because the catalog shrank, that's \
         fine, but re-check the ~9000-token estimate in task-6-report.md still holds",
        standard.tool_count()
    );
    assert!(
        weak.tool_count() <= 16,
        "SessionProfile::Weak should keep only the small vault/dev shortcut \
         tool set (~9 tools tagged ToolPolicy::Weak, plus system_info and the \
         5-tool Trait::CapabilityFloor) — got {}",
        weak.tool_count()
    );
    assert!(
        weak.tool_count() < standard.tool_count() / 3,
        "Weak profile ({}) should be a small fraction of Standard ({}) — the whole \
         point of the gate is to stop registering the full catalog for simple, \
         non-coding messages",
        weak.tool_count(),
        standard.tool_count()
    );
}

#[test]
fn harness_block_carries_machine_profile_and_tool_notes() {
    let block = build_harness_block(
        Some("caller instructions here"),
        crate::tool_policy::Preset::Cloud,
        None,
        DerivedPromptBlocks {
            machine_block: Some(
                "# Machine Profile\n- **GitHub**: gh 2.62.0 — authenticated as someone\n",
            ),
            tool_notes: Some("## Tool Usage Notes\n\n- **bash**: prefer the dedicated tools.\n"),
            tool_catalog: None,
            can_build_self: true,
            ..Default::default()
        },
    );
    assert!(block.contains("## Environment"), "{block}");
    assert!(block.contains("authenticated as someone"), "{block}");
    assert!(block.contains("## Tool Usage Notes"), "{block}");
    assert!(block.contains("prefer the dedicated tools"), "{block}");
    // Caller instructions stay last so the stable prefix keeps growing.
    assert!(
        block.trim_end().ends_with("caller instructions here"),
        "{block}"
    );
    assert!(
        block.len() < 8_000,
        "harness block grew to {} bytes; it ships every turn",
        block.len()
    );
}

/// Standard sessions already send every tool's full JSON schema each turn,
/// so enumerating names again would be duplication — and would advertise
/// tools on a path with no universal dispatcher.
#[test]
fn harness_block_omits_the_catalog_when_not_weak() {
    let block = build_harness_block(
        None,
        crate::tool_policy::Preset::Cloud,
        None,
        DerivedPromptBlocks::default(),
    );
    assert!(!block.contains("## Your Tools"), "{block}");

    let weak = build_harness_block(
        None,
        crate::tool_policy::Preset::LocalGemma,
        None,
        DerivedPromptBlocks {
            tool_catalog: Some("## Your Tools (14 available)\n\n**vault**\n- `find` — search\n"),
            ..Default::default()
        },
    );
    assert!(weak.contains("## Your Tools (14 available)"), "{weak}");
}

/// The Weak tier is a token optimization, not a lobotomy. Before the
/// floor, a Telegram message containing the bare word "remember" produced
/// a session with no shell and no file access at all.
#[tokio::test]
async fn weak_profile_keeps_capability_floor() {
    let weak = build_measurement_session(SessionProfile::Weak).await;
    let names = weak.tool_names().await;
    for required in hq_tool_api::traits::names(hq_tool_api::traits::Trait::CapabilityFloor) {
        assert!(
            names.iter().any(|n| n == required),
            "SessionProfile::Weak dropped {required}; have {names:?}"
        );
    }
}

/// Git was MCP-only, which is why HQ denied having GitHub access while
/// `gh` sat authenticated on PATH.
#[tokio::test]
async fn standard_profile_registers_git_and_system_tools() {
    let standard = build_measurement_session(SessionProfile::Standard).await;
    let names = standard.tool_names().await;
    for required in ["git_status", "git_diff", "git_log", "git_commit", "git_pr"] {
        assert!(names.iter().any(|n| n == required), "missing {required}");
    }
    assert!(
        names.iter().any(|n| n == "system_info"),
        "missing system_info"
    );
}

/// `system_info` is `ToolPolicy::Weak` precisely so a relay turn can still
/// answer "do I have gh?".
#[tokio::test]
async fn weak_profile_keeps_system_info() {
    let weak = build_measurement_session(SessionProfile::Weak).await;
    assert!(weak.tool_names().await.iter().any(|n| n == "system_info"));
}

/// Native tasks are HQ's task system; the session must register them
/// directly instead of leaving them reachable only through the gateway.
#[tokio::test]
async fn standard_profile_registers_task_tools() {
    let standard = build_measurement_session(SessionProfile::Standard).await;
    let names = standard.tool_names().await;
    for required in ["task_create", "task_list", "task_get", "task_update"] {
        assert!(names.iter().any(|n| n == required), "missing {required}");
    }
}

/// Fold blocks tell the model to call `history_restore` and spill notes `tool_output_read`; they
/// were reachable only over MCP, so a chat could never act on its own history.
#[tokio::test]
async fn standard_profile_registers_history_tools() {
    let standard = build_measurement_session(SessionProfile::Standard).await;
    let names = standard.tool_names().await;
    for required in ["session_search", "history_restore", "tool_output_read"] {
        assert!(names.iter().any(|n| n == required), "missing {required}");
    }
}

/// `topic_read` exists only while Topics is on, so a phone that never turned it on pays nothing for
/// it. With it on, a phone sends its schema: the topic list in every turn names it, and loading it
/// first costs a whole extra request. `topic_manage` is rarely needed and stays deferred.
#[tokio::test]
async fn topic_read_is_registered_only_when_topics_are_on_and_a_phone_sends_it() {
    let off = build_measurement_session_with(SessionProfile::Standard, |c| {
        c.topics.enabled = false;
    })
    .await;
    assert!(!off.tool_names().await.iter().any(|n| n == "topic_read"));
    let on = build_measurement_session_with(SessionProfile::Standard, |c| {
        c.topics.enabled = true;
        c.profile = hq_core::config::Profile::Mobile;
    })
    .await;
    let names = on.tool_names().await;
    assert!(names.iter().any(|n| n == "topic_read"));
    assert!(names.iter().any(|n| n == "topic_manage"));
    assert!(!off.tool_names().await.iter().any(|n| n == "topic_manage"));
    let deferred: Vec<String> = on
        .deferred_tool_catalog()
        .await
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert!(!deferred.contains(&"topic_read".to_string()));
    assert!(deferred.contains(&"topic_manage".to_string()));
}

/// `daemon.memory_recall` decides whether the system prompt carries the always-on list of the most
/// important memories. `MEMORY.md`, which the owner curates, is always there.
#[tokio::test]
async fn the_system_prompt_carries_the_always_on_memories_only_when_recall_is_not_choosing() {
    use hq_core::config::MemoryRecall;

    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("_system")).unwrap();
    std::fs::create_dir_all(dir.path().join("_data")).unwrap();
    std::fs::write(
        dir.path().join("_system/MEMORY.md"),
        "## Key Facts\n- FACTFILE-ZEBRA keeps bees on the roof\n",
    )
    .unwrap();
    let db = hq_db::Database::open(&dir.path().join("_data/vault.db")).unwrap();
    hq_memory::store_memory(
        &db,
        &hq_memory::StoreMemoryParams {
            source: "chat-turn",
            harness: "web",
            raw_text: "",
            summary: "ROWFACT-QUOKKA prefers rooibos tea",
            entities: &[],
            topics: &[],
            importance: 0.9,
            user_id: None,
        },
    )
    .unwrap();
    drop(db);

    for (mode, shows_rows) in [
        (MemoryRecall::Shadow, true),
        (MemoryRecall::Recent, true),
        (MemoryRecall::Query, false),
        (MemoryRecall::Off, false),
    ] {
        let mut config = HqConfig {
            openrouter_api_key: Some("test-key-no-network".to_string()),
            vault_path: dir.path().to_path_buf(),
            ..Default::default()
        };
        config.daemon.memory_recall = mode;
        let session = SessionBuilder::from_config(&config)
            .working_dir(dir.path().to_path_buf())
            .session_config(SessionConfig {
                model: "relay".to_string(),
                ..SessionConfig::default()
            })
            .session_profile(SessionProfile::Standard)
            .build()
            .await
            .expect("builds without a network");
        let prompt = session.system_prompt().unwrap_or_default().to_string();

        assert!(
            prompt.contains("FACTFILE-ZEBRA"),
            "{mode:?}: MEMORY.md is always there"
        );
        assert_eq!(
            prompt.contains("ROWFACT-QUOKKA"),
            shows_rows,
            "{mode:?}: the always-on list"
        );
    }
}

/// Governance wraps every tool, so a metadata method it fails to forward
/// collapses to the trait default for the entire registry. A phone defers the schemas outside its
/// eager set behind `tool_search`; that must survive the wrapping.
#[tokio::test]
async fn governed_tools_preserve_deferral_and_category() {
    let standard = build_measurement_session_with(SessionProfile::Standard, |c| {
        c.profile = hq_core::config::Profile::Mobile;
    })
    .await;
    let deferred = standard.deferred_tool_catalog().await;
    assert!(
        !deferred.is_empty(),
        "no tools deferred after governance: deferral is being dropped again"
    );
    assert!(
        standard.active_tool_definitions().await.len() < standard.tool_count(),
        "active definitions should exclude the deferred tools"
    );
    // Sorted output keeps the cached prompt prefix byte-stable across restarts.
    let mut sorted = deferred.clone();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(deferred, sorted, "deferred_catalog must be sorted by name");
}

/// End-to-end proof that `configure_native_hq_builder` — the actual function
/// `run_native_hq` calls for both the Telegram relay and the HTTP proxy — keeps the request small
/// for the exact failing message from the Task 6 incident ("Remember the code word plum42.",
/// which overran a 12,000 tokens-per-minute limit) **without taking a tool away**. The schemas
/// of the non-core tools are deferred behind `tool_search`; the old `SessionProfile::Weak`
/// downgrade removed them, and a word like "note" cost the owner's chat its helper, host, task
/// and settings tools.
#[tokio::test]
async fn a_vault_shaped_message_defers_schemas_but_keeps_every_tool() {
    let dir = std::env::temp_dir().join(format!(
        "hq-native-hq-gate-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: dir.clone(),
        local_only: false,
        ..Default::default()
    };

    let build_for_prompt = |prompt: &'static str| {
        let config = config.clone();
        let dir = dir.clone();
        async move {
            // A typed turn: `model_switch` needs a live user turn to be listed at all.
            let builder = SessionBuilder::from_config(&config)
                .working_dir(dir)
                .session_config(SessionConfig {
                    is_live_user_turn: true,
                    ..SessionConfig::default()
                });
            let builder = crate::native_hq::configure_native_hq_builder(
                builder,
                &config,
                prompt,
                "base instructions".to_string(),
            );
            builder.build().await.expect("session should build")
        }
    };

    let vault_session = build_for_prompt("Remember the code word plum42.").await;
    let calendar_session = build_for_prompt("What's on my calendar tomorrow?").await;

    let (vault_names, calendar_names) = (
        vault_session.tool_names().await,
        calendar_session.tool_names().await,
    );
    assert_eq!(
        vault_names, calendar_names,
        "the words of a message must never change which tools the chat has"
    );
    for kept in [
        "harness_session_spawn",
        "host_list",
        "task_create",
        "model_switch",
        "task_lifecycle_set",
        "skill_manage",
    ] {
        assert!(
            vault_names.iter().any(|n| n == kept),
            "a vault-shaped message lost {kept}"
        );
    }

    let vault_sent = vault_session.active_tool_definitions().await.len();
    let calendar_sent = calendar_session.active_tool_definitions().await.len();
    assert!(
        vault_sent <= 40,
        "a vault-shaped message should ship only the core schemas — sent {vault_sent}"
    );
    assert!(
        calendar_sent > vault_sent,
        "a non-vault message keeps the full schemas: vault={vault_sent} calendar={calendar_sent}"
    );
    let deferred = vault_session.deferred_tool_catalog().await;
    for tool in [
        "harness_session_spawn",
        "task_lifecycle_set",
        "model_switch",
    ] {
        assert!(
            deferred.iter().any(|(n, _)| n == tool)
                || vault_session
                    .active_tool_definitions()
                    .await
                    .iter()
                    .any(|d| d.name == tool),
            "{tool} is neither sent nor findable through tool_search"
        );
    }
}

/// Task 6 review finding 2: `task_classifier::classify_task` checks
/// `TaskType::Vault` triggers (bare "note", "notebook", "remember") before
/// `TaskType::CodeEditing` triggers, so a real coding prompt like "Add a note
/// explaining the recursion in fibonacci.rs" misclassifies as Vault. Before
/// this fix, that misclassification would apply `SessionProfile::Weak` and
/// strip `bash`/`edit`/`read`/`write` entirely — a hard failure for a coding
/// task, not a degraded one. `configure_native_hq_builder` must skip the Weak
/// downgrade when the prompt still carries an obvious code signal.
#[tokio::test]
async fn configure_native_hq_builder_keeps_full_tools_for_vault_misclassified_code_prompt() {
    let dir = std::env::temp_dir().join(format!(
        "hq-native-hq-vault-miscls-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: dir.clone(),
        local_only: false,
        ..Default::default()
    };

    let prompt = "Add a note explaining the recursion in fibonacci.rs";
    assert_eq!(
        hq_tools::task_classifier::classify_task(prompt),
        hq_tools::task_classifier::TaskType::Vault,
        "prompt should misclassify as Vault via the bare word 'note' — this test \
         is only meaningful if the primary classifier actually mis-fires here"
    );

    let builder = SessionBuilder::from_config(&config).working_dir(dir);
    let builder = crate::native_hq::configure_native_hq_builder(
        builder,
        &config,
        prompt,
        "base instructions".to_string(),
    );
    let session = builder.build().await.expect("session should build");
    assert!(
        session.tool_count() > 20,
        "a Vault-misclassified prompt with an obvious code signal (fibonacci.rs) \
         must keep the full tool catalog so bash/edit/read/write stay available — \
         got {} tools",
        session.tool_count()
    );
}

/// The skill catalog in every prompt says "use load_skill"; a session built
/// without it can never load a skill, which is how zero loads were ever logged.
#[tokio::test]
async fn skill_tools_survive_the_profile_filters() {
    let standard = build_measurement_session(SessionProfile::Standard)
        .await
        .tool_names()
        .await;
    let weak = build_measurement_session(SessionProfile::Weak)
        .await
        .tool_names()
        .await;
    assert!(standard.iter().any(|n| n == "load_skill"), "{standard:?}");
    assert!(standard.iter().any(|n| n == "skill_manage"), "{standard:?}");
    assert!(weak.iter().any(|n| n == "load_skill"), "{weak:?}");
}

#[tokio::test]
async fn a_background_run_gets_the_owners_per_run_ceiling_unless_it_has_a_lower_cap() {
    use hq_core::config::HqConfig;
    const CEILING: f64 = 0.75;
    let mut config = HqConfig::default();
    config.budgets.background_run_usd = Some(CEILING);

    let session = super::provider::resolve_session_config(&config, None).await;
    assert_eq!(
        session.max_budget_usd.map(|c| c.min(CEILING)),
        Some(session.max_budget_usd.unwrap())
    );
    assert!(session.max_budget_usd.unwrap() <= CEILING);

    let live = crate::session::SessionConfig {
        is_live_user_turn: true,
        max_budget_usd: Some(5.0),
        ..Default::default()
    };
    let kept = super::provider::resolve_session_config(&config, Some(live)).await;
    assert_eq!(kept.max_budget_usd, Some(5.0));
}

/// Prints what a turn's fixed prompt is made of: tool schemas (largest first) and the system
/// prompt by section. The vault is empty, so SOUL, USER, MEMORY and pinned notes (instance
/// content) are not counted; this is the part every instance pays. Run with
/// `cargo test -p hq-agent --lib prompt_breakdown -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "a measurement, not a regression gate"]
async fn prompt_breakdown() {
    for (label, profile, mobile) in [
        ("standard/full", SessionProfile::Standard, false),
        ("standard/mobile", SessionProfile::Standard, true),
        ("weak/mobile", SessionProfile::Weak, true),
    ] {
        let session = build_measurement_session_with(profile, |c| {
            if mobile {
                c.profile = hq_core::config::Profile::Mobile;
            }
        })
        .await;
        let (request_tools, request_system) = session.first_request_bytes().await;
        println!(
            "\n## {label}: the request carries {request_tools} tool-schema bytes and {request_system} system bytes"
        );
        let tools = session.tool_schema_sizes().await;
        let tool_bytes: usize = tools.iter().map(|(_, b)| b).sum();
        let prompt = session.system_prompt().unwrap_or_default();
        println!(
            "\n== {label}: {} tools, {tool_bytes} schema bytes (~{} tokens); system prompt {} bytes (~{} tokens)",
            tools.len(),
            tool_bytes / 4,
            prompt.len(),
            prompt.len() / 4
        );
        for (name, bytes) in &tools {
            println!("   tool {bytes:>6}  {name}");
        }
        let mut section = "(preamble)".to_string();
        let mut size = 0usize;
        for line in prompt.lines() {
            if line.starts_with("## ") || line.starts_with("# ") {
                println!("   prompt {size:>6}  {section}");
                section = line.to_string();
                size = 0;
            }
            size += line.len() + 1;
        }
        println!("   prompt {size:>6}  {section}");
    }
}

/// What a phone request may weigh, in bytes, as the tool schemas and the system text it carries.
///
/// Measured 2026-12-07 on the standard phone profile at 24,212 + 12,000 = 36,212 (weak: 4,926 +
/// 5,354). Each limit is that plus a margin: 4 KB in all for the standard profile (2 KB per half)
/// and 1.5 KB per half for the weak one. CI runs about 130 bytes above a laptop. The deferred
/// tool list is grouped by family (`session/catalog.rs`), which took the system half from 17,648
/// to 12,000. This counts the fixed prompt only: the chat's harness instructions, the skill list
/// and the pinned notes come on top in a real turn.
///
/// The margin is the mechanism. A tool that sits in the deferred catalogue costs about 90 bytes
/// (its name and the first sentence of its description), so a pull request that adds one or two
/// needs no edit here, and two pull requests adding different tools no longer collide on one
/// number. Only a change that spends the margin edits this block, and then it says why in its own
/// description: a schema that rides every turn (an eager tool) or a new section of the system
/// text is a real cost to every phone message and should be paid for by a cut elsewhere.
/// The history of earlier bumps is in git; do not append it here.
mod phone_budget {
    /// Schemas plus system text, the standard profile.
    pub const STANDARD_TOTAL: usize = 40_900;
    /// The standard profile's halves, so a schema cannot be paid for by trimming the prompt.
    pub const STANDARD_SCHEMAS: usize = 26_600;
    pub const STANDARD_SYSTEM: usize = 14_100;
    /// The weak profile's halves.
    pub const WEAK_SCHEMAS: usize = 6_450;
    pub const WEAK_SYSTEM: usize = 6_750;
}

/// Every tool schema rides in every request, so the fixed prompt is mostly tools. On a phone
/// only the daily tools send schemas; this keeps that set (and the catalog that names the rest)
/// from growing back unnoticed. The limit is `phone_budget::STANDARD_TOTAL`.
#[tokio::test]
async fn a_mobile_turn_sends_a_small_fixed_prompt() {
    const MOBILE_REQUEST_BUDGET_BYTES: usize = phone_budget::STANDARD_TOTAL;
    let session = build_measurement_session_with(SessionProfile::Standard, |c| {
        c.profile = hq_core::config::Profile::Mobile;
    })
    .await;
    let (tools, system) = session.first_request_bytes().await;
    assert!(
        tools + system <= MOBILE_REQUEST_BUDGET_BYTES,
        "mobile request is {tools} schema + {system} system bytes, {} over the {MOBILE_REQUEST_BUDGET_BYTES} \
         budget in `phone_budget`. Cut something that rides every turn before raising it; a tool in \
         the deferred catalogue costs about 90 bytes and fits in the margin",
        tools + system - MOBILE_REQUEST_BUDGET_BYTES
    );
    let deferred: Vec<String> = session
        .deferred_tool_catalog()
        .await
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert!(deferred.contains(&"harness_session_spawn".to_string()));
    assert!(
        deferred.contains(&"bash".to_string()),
        "the shell is loaded only when asked for, on a device that has a sandbox for it"
    );
    assert!(!deferred.contains(&"vault_search".to_string()));
}

/// The same request, held to a budget for each of its two halves, so a new tool schema cannot be
/// paid for by trimming the prompt (or the reverse) and slip under the total above. The limits
/// are in `phone_budget`.
#[tokio::test]
async fn each_half_of_a_phone_request_stays_inside_its_own_budget() {
    // (profile, schema budget, system budget)
    let budgets = [
        (
            SessionProfile::Standard,
            phone_budget::STANDARD_SCHEMAS,
            phone_budget::STANDARD_SYSTEM,
        ),
        (
            SessionProfile::Weak,
            phone_budget::WEAK_SCHEMAS,
            phone_budget::WEAK_SYSTEM,
        ),
    ];
    for (profile, schema_budget, system_budget) in budgets {
        let session = build_measurement_session_with(profile, |c| {
            c.profile = hq_core::config::Profile::Mobile;
        })
        .await;
        let (schemas, system) = session.first_request_bytes().await;
        assert!(
            schemas <= schema_budget,
            "{profile:?} on a phone sends {schemas} schema bytes, over {schema_budget}"
        );
        assert!(
            system <= system_budget,
            "{profile:?} on a phone sends {system} system bytes, over {system_budget}"
        );
    }
}

/// Capabilities whose own example sentence does not make the hint name their tool, with why. The
/// list only shrinks: an entry that now passes fails the test, so the change that fixes it deletes
/// its line. A new capability that fails is not added here without a reason a reviewer accepts;
/// fix its tool's `search_hint` instead (see `office_create`).
#[cfg(feature = "suite")]
const EXAMPLE_NOT_HINTED: &[(&str, &str)] = &[(
    "tasks-from-list",
    "the hint ranker drops \"make\", \"list\" and \"from\", which leaves the one word \"tasks\", and \
     every task tool ties on it; alphabetical order then names `task_activity` and its neighbours. \
     `task_create` is eager and `tool_search` still loads `task_create_many`, so a list becomes \
     tasks one at a time at worst. Fix in the ranker (a phrase or tie-break rule), not by a hint",
)];

/// The usage notes sit in the cached system message, so a note for a tool whose schema a phone
/// does not send (the shell, the file tools) was bytes on every request for nothing. A note is
/// there only for a tool the model can call; a loaded one brings its note in the `tool_search`
/// result instead.
#[tokio::test]
async fn a_phone_gets_usage_notes_only_for_the_tools_it_can_call() {
    let session = build_measurement_session_with(SessionProfile::Standard, |c| {
        c.profile = hq_core::config::Profile::Mobile;
    })
    .await;
    let sent: Vec<String> = session
        .active_tool_definitions()
        .await
        .into_iter()
        .map(|d| d.name)
        .collect();
    let prompt = session.system_prompt().unwrap_or_default();
    let notes = prompt
        .split("## Tool Usage Notes")
        .nth(1)
        .and_then(|rest| rest.split("\n## ").next())
        .unwrap_or_default();
    let mut named = 0;
    for line in notes.lines().filter(|l| l.starts_with("- **")) {
        let name = line[4..].split("**").next().unwrap_or_default();
        named += 1;
        assert!(
            sent.iter().any(|t| t == name),
            "a usage note for {name}, whose schema is not sent on a phone"
        );
    }
    assert!(named > 0, "the tools that are sent keep their notes");
}

/// The `hq` alias forwards a fuzzy name to `find`, `vault_note` and `vault_log`. A standard
/// session calls those by name, so it only paid for the alias in every request; a weak one keeps it.
#[tokio::test]
async fn the_hq_alias_tool_is_for_weak_sessions_only() {
    for (profile, mobile, wants_alias) in [
        (SessionProfile::Standard, true, false),
        (SessionProfile::Standard, false, false),
        (SessionProfile::Weak, true, true),
    ] {
        let session = build_measurement_session_with(profile, |c| {
            if mobile {
                c.profile = hq_core::config::Profile::Mobile;
            }
        })
        .await;
        let names = session.tool_names().await;
        assert_eq!(
            names.iter().any(|n| n == "hq"),
            wants_alias,
            "the alias in a {profile:?} session (mobile: {mobile}): {names:?}"
        );
        if !wants_alias {
            for t in ["find", "vault_note", "vault_log"] {
                assert!(
                    names.iter().any(|n| n == t),
                    "{t} is what the alias reached"
                );
            }
        }
    }
}

/// Everything HQ promises the owner it can do (`assets/capabilities.yaml`, which feeds the chips
/// and the "Things you can offer" block) has to be reachable from a phone chat, where most tools
/// are deferred. Reachable means one of the capability's tools is eager, or the per-turn hint
/// names one of them for the capability's own example sentence (every group, not only documents).
/// The office tools were once absent from both, so a phone said "I can't make files".
#[cfg(feature = "suite")]
#[tokio::test]
async fn every_capability_the_guidance_promises_is_reachable_on_a_phone() {
    let session = build_measurement_session_with(SessionProfile::Standard, |c| {
        c.profile = hq_core::config::Profile::Mobile;
    })
    .await;
    let registered = session.tool_names().await;
    let deferred = session.deferred_tool_catalog().await;
    let is_deferred = |t: &str| deferred.iter().any(|(n, _)| n == t);

    let mut unreachable = Vec::new();
    let mut checked = 0;
    for cap in hq_tools::capabilities::catalog() {
        if !cap.tools.iter().all(|t| registered.contains(t)) {
            // Needs something this measurement build lacks (a connected account); the office
            // group is checked by name below, so it cannot hide here.
            continue;
        }
        checked += 1;
        if cap.tools.iter().all(|t| !is_deferred(t)) {
            continue;
        }
        // Deferred is fine only when the hint points at it, which needs it in the catalog.
        let named = crate::tool_hint::likely_tools(&cap.example, &deferred);
        if !cap.tools.iter().any(|t| named.contains(t)) {
            unreachable.push((
                cap.id.to_string(),
                format!(
                    "{}: \"{}\" names {named:?}, wanted one of {:?}",
                    cap.id, cap.example, cap.tools
                ),
            ));
        }
    }
    assert!(checked >= 15, "only {checked} capabilities were checked");
    let new: Vec<&str> = unreachable
        .iter()
        .filter(|(id, _)| !EXAMPLE_NOT_HINTED.iter().any(|(k, _)| k == id))
        .map(|(_, line)| line.as_str())
        .collect();
    assert!(
        new.is_empty(),
        "a phone's hint would not point at the tool for:\n{}",
        new.join("\n")
    );
    let fixed: Vec<&str> = EXAMPLE_NOT_HINTED
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| !unreachable.iter().any(|(k, _)| k == id))
        .collect();
    assert!(
        fixed.is_empty(),
        "these now pass: delete them from EXAMPLE_NOT_HINTED: {fixed:?}"
    );

    // The office group by name: if a build drops these tools the loop above skips the capability
    // and nothing would say so.
    for t in [
        "office_create",
        "office_export",
        "office_edit",
        "office_file",
        "file_deliver",
        "vault_export",
        "convert_from_markdown",
    ] {
        assert!(registered.iter().any(|n| n == t), "{t} is not registered");
    }
}

/// The one new capability a measurement build cannot register (it needs the database), so the
/// loop above skips it: its example sentence has to make the hint name the tool, next to what a
/// phone really defers.
#[cfg(feature = "suite")]
#[tokio::test]
async fn the_clear_needs_you_sentence_points_a_phone_at_its_tool() {
    let session = build_measurement_session_with(SessionProfile::Standard, |c| {
        c.profile = hq_core::config::Profile::Mobile;
    })
    .await;
    let mut deferred = session.deferred_tool_catalog().await;
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    for tool in hq_tools::inbox_clear::create_inbox_clear_tools(db, None) {
        deferred.push((
            tool.name().to_string(),
            hq_tool_api::registry::derive_search_hint(
                tool.search_hint().unwrap_or_else(|| tool.description()),
            ),
        ));
    }
    let cap = hq_tools::capabilities::catalog()
        .iter()
        .find(|c| c.id == "clear-needs-you")
        .unwrap();
    let named = crate::tool_hint::likely_tools(&cap.example, &deferred);
    assert!(
        named.contains(&"inbox_clear".to_string()),
        "\"{}\" names {named:?}",
        cap.example
    );
}

/// A phone with no computer asks for a code change in plain words. The hint has to name a GitHub
/// tool for it, without costing the helper tool its own asks.
#[cfg(feature = "suite")]
#[tokio::test]
async fn a_phone_asking_for_a_code_change_is_pointed_at_a_helper() {
    let session = build_measurement_session_with(SessionProfile::Standard, |c| {
        c.profile = hq_core::config::Profile::Mobile;
    })
    .await;
    let deferred = session.deferred_tool_catalog().await;
    for ask in [
        "fix the typo on the footer of my website repo and open a pull request",
        "change the opening hours in my GitHub repo",
        "make a code change to my shop site repo on GitHub",
    ] {
        let named = crate::tool_hint::likely_tools(ask, &deferred);
        assert!(
            named.iter().any(|n| n.starts_with("github_")),
            "\"{ask}\" names {named:?}"
        );
    }
    let named = crate::tool_hint::likely_tools("send a helper to fix the failing test", &deferred);
    assert!(
        named.contains(&"harness_session_spawn".to_string()),
        "{named:?}"
    );
}

/// A phone asked to read a repository through, in plain words. The clone tool and the helpers tool
/// are both deferred, so the hint has to name them or the model answers from memory.
#[cfg(feature = "suite")]
#[tokio::test]
async fn a_phone_asking_to_read_a_repo_through_is_pointed_at_the_clone_and_the_helpers() {
    let session = build_measurement_session_with(SessionProfile::Standard, |c| {
        c.profile = hq_core::config::Profile::Mobile;
    })
    .await;
    let deferred = session.deferred_tool_catalog().await;
    for ask in [
        "go through my CalvinMagezi/hq repo and give me a deep analysis of how it works",
        "clone the repo and read through the code",
        "review the codebase of my shop site on GitHub",
        "analyse the repo and tell me where the payments logic lives",
    ] {
        let named = crate::tool_hint::likely_tools(ask, &deferred);
        assert!(
            named.contains(&"github_clone".to_string()),
            "\"{ask}\" names {named:?}"
        );
    }
}

/// The ways a person actually asks (for a file, a person remembered, a project, a helper), not the catalog's own sentences. Each has to make the hint name the tool that does it,
/// or the model answers in text and says it cannot.
#[cfg(feature = "suite")]
#[tokio::test]
async fn a_phone_asking_in_plain_words_is_pointed_at_the_tool_that_does_it() {
    let session = build_measurement_session_with(SessionProfile::Standard, |c| {
        c.profile = hq_core::config::Profile::Mobile;
    })
    .await;
    let deferred = session.deferred_tool_catalog().await;
    let asks: &[(&str, &[&str])] = &[
        ("make me a spreadsheet of my shop stock", &["office_create"]),
        ("put this in excel", &["office_create", "office_export"]),
        ("build a budget sheet for the term fees", &["office_create"]),
        (
            "write a one page brief as a word document",
            &["office_create"],
        ),
        ("make slides for tomorrow's meeting", &["office_create"]),
        ("I need a powerpoint about our prices", &["office_create"]),
        ("turn that sheet into an xlsx file", &["office_export"]),
        (
            "send me that report as a pdf",
            &["office_export", "vault_export"],
        ),
        (
            "give me the file so I can email it",
            &["office_export", "file_deliver"],
        ),
        ("add June's sales to my stock sheet", &["office_edit"]),
        ("this pdf is too big, make it smaller", &["office_file"]),
        // The other groups: how people ask, not the catalog's own sentences.
        (
            "remember that my supplier prefers Mondays",
            &["vault_person_record_fact"],
        ),
        (
            "start a project for my new shop",
            &["space_create", "initiative_create"],
        ),
        (
            "send a helper to fix the failing test",
            &["harness_session_spawn"],
        ),
    ];
    let missed: Vec<String> = asks
        .iter()
        .filter_map(|(ask, wanted)| {
            let named = crate::tool_hint::likely_tools(ask, &deferred);
            (!wanted.iter().any(|w| named.iter().any(|n| n == w)))
                .then(|| format!("\"{ask}\" names {named:?}, wanted one of {wanted:?}"))
        })
        .collect();
    assert!(missed.is_empty(), "no pointer for:\n{}", missed.join("\n"));
}

mod pinned_model {
    use super::*;
    use crate::backend::registry::{BackendRegistry, BackendRegistryError};
    use crate::backend::{ApiBackend, SessionBackend};
    use hq_core::config::HqConfig;

    fn registry() -> BackendRegistry {
        let provider = hq_llm::backend_chain::openai_compat_provider(
            "https://example.test/v1",
            "test-key",
            None,
            Default::default(),
        );
        let api = |name: &str, model: &str| {
            Arc::new(ApiBackend::new(name, provider.clone()).with_model(Some(model.into())))
                as Arc<dyn SessionBackend>
        };
        BackendRegistry::from_backends(
            vec![
                ("luna".into(), api("luna", "gpt-luna")),
                ("cheap".into(), api("cheap", "small-model")),
            ],
            "luna",
        )
    }

    fn model_of(b: &SessionBuilder) -> String {
        b.session_config_override.as_ref().unwrap().model.clone()
    }

    #[test]
    fn a_backend_is_found_by_its_name_or_its_model_and_its_provider_is_used() {
        for name in ["cheap", "small-model"] {
            let mut b = SessionBuilder::from_config(&HqConfig::default());
            b.pin_with(name, Ok(registry())).unwrap();
            assert_eq!(model_of(&b), "small-model");
            assert!(b.provider_override.is_some());
            assert!(
                b.pinned,
                "children then get no registry to reach the primary"
            );
        }
    }

    #[test]
    fn an_unknown_model_fails_instead_of_running_on_the_chain() {
        let mut b = SessionBuilder::from_config(&HqConfig::default());
        let err = b.pin_with("ghost", Ok(registry())).unwrap_err().to_string();
        assert!(
            err.contains("not served by any configured backend"),
            "{err}"
        );
        assert!(b.provider_override.is_none());
    }

    #[test]
    fn without_a_backends_chain_only_the_model_is_set() {
        let mut b = SessionBuilder::from_config(&HqConfig::default());
        b.pin_with("some/model", Err(BackendRegistryError::NotConfigured))
            .unwrap();
        assert_eq!(model_of(&b), "some/model");
        assert!(b.provider_override.is_none());
        assert!(!b.pinned);
    }
}

/// A governance denial reaches the owner as an inbox item, once per tool while it stays open.
#[tokio::test]
async fn a_tool_denial_lands_in_the_inbox_once_per_tool() {
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(vault.path().join("_data")).unwrap();
    let notify = crate::builder::inbox_denial_notifier(vault.path().to_path_buf());
    let db = hq_db::Database::open(&vault.path().join("_data").join("vault.db")).unwrap();
    let pending =
        || hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
    // The notifier writes on a blocking task so the denied call never waits on the database.
    let settle = || async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    };

    notify("bash", "outbound network after untrusted content");
    settle().await;
    notify("bash", "outbound network after untrusted content");
    settle().await;

    let items = pending();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].title, "HQ refused the tool 'bash'");
    assert!(
        items[0].body.contains("outbound network"),
        "{}",
        items[0].body
    );

    notify("vault_write_note", "orchestrator role");
    settle().await;
    assert_eq!(pending().len(), 2, "another tool is its own item");
}

/// The person's own session hears what HQ can do here; a session with its own prompt (a
/// sub-agent, a relay's legacy path) does not.
#[tokio::test]
async fn an_owner_session_is_told_what_it_can_offer_and_a_custom_prompt_is_not() {
    let session = build_measurement_session_with(SessionProfile::Standard, |_| {}).await;
    let prompt = session.system_prompt().unwrap_or_default().to_string();
    assert!(prompt.contains("## Things you can offer"), "{prompt}");
    assert!(prompt.contains("(vault_import)"));

    let dir = tempfile::tempdir().unwrap();
    let config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: dir.path().to_path_buf(),
        ..Default::default()
    };
    let custom = SessionBuilder::from_config(&config)
        .working_dir(dir.path().to_path_buf())
        .session_config(SessionConfig {
            model: "relay".to_string(),
            ..SessionConfig::default()
        })
        .system_prompt("You are a narrow helper.".to_string())
        .build()
        .await
        .unwrap();
    assert!(
        !custom
            .system_prompt()
            .unwrap_or_default()
            .contains("Things you can offer")
    );
}

/// What the person has used is adoption data and stays on the device: a vault whose owner has
/// used every capability gets exactly the same block in the model's prompt as a fresh one.
#[tokio::test]
async fn the_models_prompt_does_not_change_with_what_the_person_used() {
    fn offer_block(prompt: &str) -> String {
        let start = prompt
            .find("## Things you can offer")
            .expect("block present");
        let rest = &prompt[start..];
        let end = rest.find("\n\n").unwrap_or(rest.len());
        rest[..end].to_string()
    }
    let fresh = build_measurement_session_with(SessionProfile::Standard, |_| {}).await;

    let used = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(used.path().join("_data")).unwrap();
    let db = hq_db::Database::open(&used.path().join("_data/vault.db")).unwrap();
    db.with_conn(|c| {
        for cap in hq_tools::capabilities::catalog() {
            for tool in &cap.tools {
                c.execute(
                    "INSERT INTO tool_usage (tool_name, agent_name, session_id, timestamp, success)
                     VALUES (?1, 'hq', 's', 1, 1)",
                    [tool],
                )?;
            }
        }
        Ok(())
    })
    .unwrap();
    let vault = used.path().to_path_buf();
    let seasoned =
        build_measurement_session_with(SessionProfile::Standard, |c| c.vault_path = vault).await;

    assert_eq!(
        offer_block(fresh.system_prompt().unwrap_or_default()),
        offer_block(seasoned.system_prompt().unwrap_or_default())
    );
}

#[test]
fn memories_and_concept_matches_leave_the_system_prompt_for_the_turn_note() {
    use crate::context::block::ContextBlock;
    use hq_core::types::MessageRole;
    let block = |id: &str, role, text: &str| {
        let mut b = ContextBlock::new(role, text);
        b.metadata.id = id.to_string();
        b
    };
    let blocks = vec![
        block("search_0", MessageRole::System, "concept page match"),
        block("system_soul", MessageRole::System, "who HQ is"),
        block("harness_instructions", MessageRole::System, "tools"),
        block("pinned_0", MessageRole::System, "a pinned note"),
        block("long_term_memory", MessageRole::System, "recent memories"),
        block("thread_0", MessageRole::User, "an old line"),
    ];
    let (stable, volatile) = super::prompt::split_volatile(&blocks);
    assert!(stable.contains("who HQ is") && stable.contains("a pinned note"));
    assert!(!stable.contains("recent memories") && !stable.contains("concept page match"));
    assert!(volatile.contains("recent memories") && volatile.contains("concept page match"));
    assert!(!volatile.contains("an old line") && !stable.contains("an old line"));
}

mod taint_hook {
    use super::*;
    use crate::governance::TaintSink;
    use std::sync::Mutex;

    fn recorder() -> (TaintSink, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let hook: TaintSink = Arc::new(move |s: &str| sink.lock().unwrap().push(s.to_string()));
        (hook, seen)
    }

    #[test]
    fn a_turn_that_starts_tainted_reports_its_source_once() {
        let (hook, seen) = recorder();
        let taint = start_taint(Some(hook), None, Some("an hq_ask question"), None);
        taint.mark("web_fetch");
        assert_eq!(
            *seen.lock().unwrap(),
            vec!["an hq_ask question".to_string()]
        );
    }

    #[test]
    fn a_clean_turn_reports_its_first_read_only() {
        let (hook, seen) = recorder();
        let taint = start_taint(Some(hook), None, None, None);
        assert!(!taint.is_tainted() && seen.lock().unwrap().is_empty());
        taint.mark("vault_search");
        taint.mark("web_fetch");
        assert_eq!(*seen.lock().unwrap(), vec!["vault_search".to_string()]);
    }

    #[test]
    fn a_turn_reports_what_it_read_but_not_the_mark_it_started_with() {
        let (hook, seen) = recorder();
        let taint = start_taint(None, Some(hook), None, Some("web_fetch"));
        assert!(taint.is_tainted() && seen.lock().unwrap().is_empty());
        // Already tainted by the same source: the turn's own read is still reported.
        taint.mark("web_fetch");
        taint.mark_quoted("task_get");
        assert_eq!(
            *seen.lock().unwrap(),
            vec!["web_fetch".to_string(), "task_get".to_string()]
        );
    }

    #[test]
    fn a_turn_that_starts_with_outside_text_in_view_reports_it() {
        for source in [
            crate::fold::UNTRUSTED_QUESTION_SOURCE,
            crate::fold::TAINTED_FOLD_SOURCE,
            crate::fold::OUTSIDE_MESSAGE_SOURCE,
            crate::fold::UNREADABLE_TAINT_SOURCE,
        ] {
            let (hook, seen) = recorder();
            start_taint(None, Some(hook), None, Some(source));
            assert_eq!(*seen.lock().unwrap(), vec![source.to_string()]);
        }
    }

    #[test]
    fn a_thread_mark_no_longer_taints_the_tracker() {
        let dir = std::env::temp_dir().join(format!("hq-thread-taint-{}", uuid::Uuid::new_v4()));
        let db = Arc::new(hq_db::Database::open(&dir.join("vault.db")).unwrap());
        let thread = db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "a", "user", "user")?.thread_id;
                hq_db::thread_taint::mark(c, &t, "web_fetch")?;
                Ok(t)
            })
            .unwrap();
        let taint = start_taint(None, None, None, None);
        carry_seen_urls(&taint, Some(&db), &thread);
        // The old thread-wide mark is the history's to weigh (`fold::view_taint`), not the tracker's.
        assert!(!taint.is_tainted());
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// The owner's own chat can offer the task settings switch; a sub-agent never lists it.
#[tokio::test]
async fn only_the_owners_own_top_level_chat_lists_the_task_settings_tool() {
    let tool = hq_tools::task_lifecycle_settings::TOOL;
    let own = build_measurement_session(SessionProfile::Standard)
        .await
        .tool_names()
        .await;
    assert!(own.iter().any(|n| n == tool), "{own:?}");

    let dir = std::env::temp_dir().join(format!("hq-builder-settings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: dir.clone(),
        local_only: false,
        ..Default::default()
    };
    let child = SessionBuilder::from_config(&config)
        .working_dir(dir)
        .session_config(SessionConfig {
            model: "relay".to_string(),
            ..SessionConfig::default()
        })
        .session_profile(SessionProfile::Standard)
        .subagent_depth(1)
        .build()
        .await
        .unwrap()
        .tool_names()
        .await;
    assert!(!child.iter().any(|n| n == tool), "{child:?}");
}

/// What an explorer child is given of HQ: all of the list, nothing else, and nothing that writes.
#[tokio::test]
async fn the_lookup_tools_are_the_listed_reading_tools() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    let config = HqConfig {
        vault_path: dir.path().to_path_buf(),
        profile: hq_core::config::Profile::Mobile,
        ..Default::default()
    };
    let make = SessionBuilder::from_config(&config).lookup_tools(dir.path(), Some(db), "s1");
    let tools = make();
    let mut names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "find",
            "github_read",
            "task_get",
            "task_list",
            "vault_list",
            "vault_read"
        ]
    );
    assert!(tools.iter().all(|t| t.is_read_only()));
}
