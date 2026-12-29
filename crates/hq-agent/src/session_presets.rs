//! Session presets shared by the chat surfaces: the terminal coding agent
//! (`hq chat`) and the web chat orchestrator.

use std::path::Path;

use crate::session::SessionConfig;

/// `SessionConfig` for interactive terminal coding sessions (`hq chat`).
pub fn code_session_config() -> SessionConfig {
    SessionConfig {
        model: "code".to_string(),
        context_window: 32_000,
        temperature: Some(0.2),
        max_tokens: Some(4096),
        ..Default::default()
    }
}

/// Returns the harness instructions used for interactive terminal agent sessions (`hq` in directory).
///
/// Instructs HQ to act as an autonomous, multi-step senior coding agent that directly
/// uses file tools, bash execution, and testing to complete developer tasks.
pub fn terminal_code_harness_instructions(cwd: &Path) -> String {
    format!(
        "## Terminal Coding Agent Instructions\n\n\
         You are HQ, an autonomous senior AI coding assistant operating directly in terminal session.\n\
         Working directory: {cwd}\n\n\
         ## Execution Discipline\n\
         - **Direct Action**: Work autonomously and efficiently to fulfill the user's request using available tools (`read_file`, `edit_file`, `write_file`, `grep`, `run_command`, etc.).\n\
         - **Multi-Step Execution**: Break complex requests into clear steps. Inspect files before editing, make surgical changes, and verify with tests/builds.\n\
         - **Tool Calling**: Call tools immediately when needed. Do not narrate or output filler text before invoking a tool.\n\
         - **Token Efficiency**: For large source files, `grep` for the symbol and read only the line range you need.\n\
         - **Verification**: Never declare a coding task complete without running relevant test or build commands to verify your changes.\n\
         - **Subagents**: Use `spawn_subagents` for parallel research or sub-tasks when helpful.\n",
        cwd = cwd.display()
    )
}

/// Session config for web chat turns: the same model and unbounded turns as a Telegram relay
/// turn. The owner typing is not capped per turn; their own spending limits still apply.
pub fn chat_session_config(config: &hq_core::config::HqConfig) -> SessionConfig {
    SessionConfig {
        model: hq_core::config::resolve_session_model(config),
        max_budget_usd: None,
        is_live_user_turn: true,
        copilot_step_credits: config.copilot_usage.per_step,
        context_meter: config.agent.context_meter,
        ..Default::default()
    }
}

/// What the owner's chat is told about helpers and its own commands. When to hand work off is in
/// the builder's "How to work" list, and each tool's schema says what it takes: repeating either
/// here is how the chat came to be told both to finish work itself and to delegate almost all of it.
pub fn chat_harness_instructions(cwd: &Path) -> String {
    format!(
        "## Helpers and computers\n\n\
         Working directory: {cwd}\n\
         - Coding agents (claude-code, codex, cursor, opencode, pi, kimi, qwen, antigravity, github-copilot) take code and \
         repository changes. General-purpose agents (hermes, openclaw) are assistants with their own tools and memory, for \
         `purpose: monitor` (with a task_id and the session ids in `observe`), `research`, `review` or `general`. Never give \
         one a coding task. A monitor or reviewer comments on its task and never moves its status.\n\
         - Give a helper a task, a goal and done criteria. Leave `harness` out and HQ picks the agent; name one only when the \
         owner asks. HQ drives and watches what it starts; `team_roster` shows a helper's own team.\n\
         - Specialists in the owner's Agentic Stack take tasks assigned to their name (`task_update` assignees), with no \
         session to spawn.\n\
         - Commands and edits you run yourself may ask the owner first. A small edit or one-off command is yours; more than \
         about three on a project folder, or any script or data job, goes to a helper (`helper_setup` shows which are ready \
         and sets up the free ones).\n\
         - Read files over 300 lines by line range. Never run `find` or `bash` above the working directory.\n",
        cwd = cwd.display()
    )
}

#[cfg(test)]
mod role_tests {
    use super::*;

    #[test]
    fn every_chat_surface_is_told_the_two_kinds_of_host_agent_apart() {
        let text = chat_harness_instructions(Path::new("/work"));
        assert!(text.contains("General-purpose agents (hermes, openclaw)"));
        assert!(text.contains("Never give one"));
        assert!(text.contains("`purpose: monitor`") && text.contains("`review`"));
    }
}

#[cfg(test)]
mod chat_budget_tests {
    use super::*;

    #[test]
    fn the_chat_is_told_to_hand_multi_step_project_work_to_a_helper() {
        let text = chat_harness_instructions(Path::new("/work"));
        assert!(text.contains("goes to a helper"), "{text}");
        assert!(text.contains("helper_setup"), "{text}");
    }

    /// It used to open by saying almost everything is delegated, and sent documents to a code
    /// agent, against the rule to finish the work.
    #[test]
    fn the_chat_is_not_told_to_hand_off_the_work_it_should_do() {
        let text = chat_harness_instructions(Path::new("/work"));
        for words in ["delegate", "spawn_subagents", "Document creation"] {
            assert!(!text.contains(words), "{words}: {text}");
        }
    }

    #[test]
    fn the_owners_chat_has_no_per_turn_cap() {
        let config = hq_core::config::HqConfig::default();
        assert_eq!(chat_session_config(&config).max_budget_usd, None);
    }
}
