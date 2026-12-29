//! What a chat turn sends in front of the conversation, and whether two turns of the same chat
//! send the same bytes there. A provider's prompt cache reads a request's leading bytes (tools,
//! then the system prompt, then the history), so the first byte that differs from the last
//! request costs the whole history behind it.

use super::*;

/// The leading part of a request as a provider caches it: tool schemas, then the system message.
async fn front_of(session: &crate::session::AgentSession) -> String {
    let request = session.next_request().await;
    let tools = serde_json::to_string(&request.tools).unwrap();
    let system: String = request
        .messages
        .iter()
        .filter(|m| m.role == hq_core::types::MessageRole::System)
        .map(|m| m.content.as_str())
        .collect();
    format!("{tools}\n{system}")
}

fn shared_prefix(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count()
}

fn phone_config(dir: &std::path::Path) -> HqConfig {
    let mut config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: dir.to_path_buf(),
        ..Default::default()
    };
    config.relay.model = Some("relay".to_string());
    config.profile = hq_core::config::Profile::Mobile;
    config
}

async fn build(
    config: &HqConfig,
    tweak: impl FnOnce(SessionBuilder) -> SessionBuilder,
) -> crate::session::AgentSession {
    let builder = SessionBuilder::from_config(config)
        .working_dir(config.vault_path.clone())
        .session_config(SessionConfig {
            model: "relay".to_string(),
            ..SessionConfig::default()
        })
        .session_profile(SessionProfile::Standard)
        .harness_instructions(crate::session_presets::chat_harness_instructions(
            &config.vault_path,
        ));
    tweak(builder)
        .build()
        .await
        .expect("builds without a network")
}

fn remember(db: &hq_db::Database, summary: &str, importance: f64) {
    hq_memory::store_memory(
        db,
        &hq_memory::StoreMemoryParams {
            source: "chat-turn",
            harness: "web",
            raw_text: "",
            summary,
            entities: &[],
            topics: &[],
            importance,
            user_id: None,
        },
    )
    .unwrap();
}

fn vault() -> (tempfile::TempDir, hq_db::Database) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("_system")).unwrap();
    std::fs::create_dir_all(dir.path().join("_data")).unwrap();
    // The daemon's cached machine profile, so no build here probes the machine.
    std::fs::write(
        dir.path().join("_system/MACHINE.md"),
        "# Machine Profile\n_Kept current by hq-daemon._\n\n- **Host**: test host\n",
    )
    .unwrap();
    let db = hq_db::Database::open(&dir.path().join("_data/vault.db")).unwrap();
    (dir, db)
}

/// With `context_fold.stable_prompt` on, what changes between turns of one chat is not in front
/// of the history: a new memory, a helper-driven turn in place of a typed one, and the list of
/// deferred tools all leave the tool schemas and the system message byte for byte as they were.
#[tokio::test]
async fn a_stable_front_survives_a_new_memory_and_a_helper_driven_turn() {
    let (dir, db) = vault();
    for (i, text) in ["likes rooibos", "lives in Kampala", "works on HQ"]
        .iter()
        .enumerate()
    {
        remember(&db, text, 0.9 - i as f64 * 0.05);
    }
    let mut config = phone_config(dir.path());
    config.context_fold.stable_prompt = true;

    let typed = front_of(&build(&config, |b| b).await).await;
    remember(&db, "just said: call Amina tomorrow", 0.95);
    let typed_after_a_memory = front_of(&build(&config, |b| b).await).await;
    let helper_driven = front_of(&build(&config, |b| b.unattended(true)).await).await;

    assert_eq!(typed, typed_after_a_memory, "a new memory moved the front");
    assert_eq!(typed, helper_driven, "a helper-driven turn moved the front");
    assert!(
        !typed.contains("## Deferred Tools") && !typed.contains("just said"),
        "the front still carries what changes"
    );
}

/// The old layout keeps the memories and the tool list in the system message, so they can still
/// change it; but the count of tools, which differs between a typed and a helper-driven turn,
/// is gone from the start of it, so the two turns share everything up to the tool list.
#[tokio::test]
async fn the_default_layout_no_longer_changes_at_the_top_for_a_helper_driven_turn() {
    let (dir, db) = vault();
    remember(&db, "likes rooibos", 0.9);
    let config = phone_config(dir.path());

    let typed = front_of(&build(&config, |b| b).await).await;
    let helper_driven = front_of(&build(&config, |b| b.unattended(true)).await).await;

    let list = typed
        .find("## Deferred Tools")
        .expect("a phone defers tools");
    assert!(
        shared_prefix(&typed, &helper_driven) >= list,
        "the two turns differ before the deferred tool list, at byte {} of {}",
        shared_prefix(&typed, &helper_driven),
        typed.len()
    );
    assert!(!typed.contains(" available\n"), "the tool count is back");
}

/// Appending a context meter line after a tool step never mutates the tool schemas,
/// system prompt, or any earlier message: every byte in front of the meter stays identical.
#[tokio::test]
async fn an_appended_context_meter_leaves_earlier_messages_byte_identical() {
    use hq_core::types::{ChatMessage, MessageRole, ToolCall};

    let (dir, _db) = vault();
    let config = phone_config(dir.path());
    let mut session = build(&config, |b| b).await;

    session.push_message(ChatMessage {
        image_parts: Vec::new(),
        role: MessageRole::User,
        content: "check the status".to_string(),
        tool_calls: Vec::new(),
        tool_call_id: None,
        reasoning_content: None,
    });
    session.push_message(ChatMessage {
        image_parts: Vec::new(),
        role: MessageRole::Assistant,
        content: String::new(),
        tool_calls: vec![ToolCall {
            id: "c1".to_string(),
            name: "vault_search".to_string(),
            arguments: serde_json::json!({"query": "status"}),
        }],
        tool_call_id: None,
        reasoning_content: None,
    });
    session.push_message(ChatMessage {
        image_parts: Vec::new(),
        role: MessageRole::Tool,
        content: "all green".to_string(),
        tool_calls: Vec::new(),
        tool_call_id: Some("c1".to_string()),
        reasoning_content: None,
    });

    let before = session.next_request().await;
    session.append_context_meter(1, std::time::Instant::now());
    let after = session.next_request().await;

    assert_eq!(
        serde_json::to_string(&before.tools).unwrap(),
        serde_json::to_string(&after.tools).unwrap(),
        "tool schemas changed after appending meter"
    );
    assert_eq!(after.messages.len(), before.messages.len() + 1);
    for (idx, (a, b)) in before
        .messages
        .iter()
        .zip(after.messages.iter())
        .enumerate()
    {
        assert_eq!(
            serde_json::to_string(a).unwrap(),
            serde_json::to_string(b).unwrap(),
            "earlier message {idx} changed after appending meter"
        );
    }
    assert!(hq_core::types::is_context_meter_message(
        after.messages.last().unwrap()
    ));
}

/// SOUL.md and MEMORY.md ship with `pinned: true` and also have sections of their own, so the
/// prompt used to carry each twice. A note pinned by the owner still rides along once.
#[tokio::test]
async fn a_pinned_soul_is_in_the_prompt_once() {
    let (dir, _db) = vault();
    let sys = dir.path().join("_system");
    std::fs::write(
        sys.join("SOUL.md"),
        "---\npinned: true\n---\n# Soul\n\nCANARY-SOUL-LINE you are HQ.\n",
    )
    .unwrap();
    std::fs::write(
        sys.join("MEMORY.md"),
        "---\npinned: true\n---\n# Agent Memory\n\nCANARY-MEMORY-LINE likes rooibos.\n",
    )
    .unwrap();
    std::fs::write(
        sys.join("PREFERENCES.md"),
        "---\npinned: true\n---\n# Preferences\n\nCANARY-PREF-LINE short replies.\n",
    )
    .unwrap();
    let config = phone_config(dir.path());
    let session = build(&config, |b| b).await;
    let front = front_of(&session).await;
    assert_eq!(front.matches("CANARY-SOUL-LINE").count(), 1);
    assert_eq!(front.matches("CANARY-MEMORY-LINE").count(), 1);
    assert_eq!(
        front.matches("CANARY-PREF-LINE").count(),
        1,
        "a pin the prompt has no other section for stays"
    );
}

/// A chat the owner types into says when to ask with `ask_owner` and when to act (the clarity rule),
/// names the tool because it is deferred on a phone, and carries the same words every turn so the
/// cached front does not move.
#[tokio::test]
async fn a_web_chat_prompt_carries_the_clarity_rule_and_names_ask_owner() {
    let (dir, db) = vault();
    let config = phone_config(dir.path());
    let identity = hq_core::identity::RequestIdentity::from_web_thread("t1", false, false);
    let web = build(&config, |b| b.with_identity(identity.clone())).await;
    let front = front_of(&web).await;
    for needle in [
        "ask once with `ask_owner`",
        "up to three questions on one card",
        "do the work end to end",
        "Never ask what the vault, the task, git or a tool can tell you",
    ] {
        assert!(front.contains(needle), "missing {needle:?}");
    }
    assert!(
        front.contains(
            prompt::ASK_OWNER_GUIDANCE
                .trim_start()
                .split('.')
                .next()
                .unwrap()
        )
    );
    // Handed work is started the same way every turn: one gathering step, then helpers.
    assert!(front.contains(prompt::PICKUP_GUIDANCE.trim_start()));
    // It is told to draw unasked, and where the tool is: it is deferred on a phone.
    assert!(front.contains(prompt::PICTURE_GUIDANCE.trim_start()));
    let line = front.lines().find(|l| l.starts_with("- canvas:")).unwrap();
    assert!(line.contains("flow, plan, mind map"), "{line}");
    // A turn that is not a web chat gets none of it.
    let cli = build(&config, |b| b).await;
    let cli_front = front_of(&cli).await;
    assert!(!cli_front.contains("ask_owner` (load it"));
    assert!(!cli_front.contains("Draw unasked when a picture"));
    // Two turns of the same chat send the same words.
    let again = build(&config, |b| b.with_identity(identity.clone())).await;
    assert_eq!(front_of(&again).await, front);
    drop(db);
}

/// A budget crossing its line used to put a note in the system message, so the first turn after
/// it re-billed the whole cached history. It now rides in the per-turn note.
#[tokio::test]
async fn a_budget_note_rides_in_the_turn_note_and_never_moves_the_front() {
    let (dir, db) = vault();
    let mut config = phone_config(dir.path());
    config.budgets = serde_yaml::from_str(
        "guidance: true\nbudgets:\n  - {name: month, scope: global, period: month, limit_usd: 10}\n",
    )
    .unwrap();

    let before = build(&config, |b| b).await;
    assert!(
        before
            .turn_context()
            .is_none_or(|c| !c.contains("Budget note"))
    );
    let front_before = front_of(&before).await;

    let mut spent = hq_db::task_outcomes::TaskOutcome::now("s", 0, "m", "haiku", "chat");
    spent.cost_usd = 9.5;
    db.with_conn(|c| hq_db::task_outcomes::insert(c, &spent))
        .unwrap();

    let after = build(&config, |b| b).await;
    assert!(
        after
            .turn_context()
            .is_some_and(|c| c.contains("Budget note")),
        "the note is in the per-turn context: {:?}",
        after.turn_context()
    );
    assert_eq!(
        front_before,
        front_of(&after).await,
        "crossing a budget line moved the front"
    );
}

/// A skill that needs a computer is in the catalog only while one is connected. Its line used to
/// sit in the system message, so a computer coming or going moved the front.
#[tokio::test]
async fn a_computer_connecting_adds_skill_lines_to_the_turn_note_not_the_front() {
    let (dir, db) = vault();
    let skill = dir.path().join("skills").join("laptop-only");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: laptop-only\ndescription: \"Do a thing on the paired computer\"\nrequires:\n  host: default\n---\nbody\n",
    )
    .unwrap();
    let config = phone_config(dir.path());

    let alone = build(&config, |b| b).await;
    let front_alone = front_of(&alone).await;
    assert!(!front_alone.contains("laptop-only"));
    assert!(
        alone
            .turn_context()
            .is_none_or(|c| !c.contains("laptop-only"))
    );

    hq_db::host_builds::note_answered(
        &db,
        "laptop",
        "1.0.0",
        "abc",
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    let connected = build(&config, |b| b).await;
    assert_eq!(
        front_alone,
        front_of(&connected).await,
        "a computer connecting moved the front"
    );
    assert!(
        connected
            .turn_context()
            .is_some_and(|c| c.contains("laptop-only")),
        "the skill line is in the per-turn note: {:?}",
        connected.turn_context()
    );
}
