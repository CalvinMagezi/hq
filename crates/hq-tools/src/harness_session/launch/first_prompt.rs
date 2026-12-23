//! From the moment an agent runs until its first prompt is typed: a trust question HQ vouches for is
//! accepted, any other dialog is reported with its screen, and a host that stops answering is a note.

use super::*;

/// Where a new agent stood once its start was seen through.
pub(in crate::harness_session) struct Settled {
    pub(super) ready: bool,
    pub(super) status: Option<AgentStatus>,
    /// Screen text when the agent is stuck at a dialog.
    pub(super) screen: Option<String>,
}

pub(super) fn settle_startup(
    host: &dyn HostBackend,
    name: &str,
    trust_pattern: Option<&str>,
    launched: &Launched,
) -> Result<Settled, AgentHostError> {
    let status = launched.agent.as_ref().map(|a| a.status);
    if launched.ready {
        return Ok(Settled {
            ready: true,
            status,
            screen: None,
        });
    }
    // Still loading when the launch bound ran out (a slow MCP server, say): there
    // is no dialog to answer, so this is not reported as one.
    if status == Some(AgentStatus::Working) {
        return Ok(Settled {
            ready: false,
            status,
            screen: None,
        });
    }
    let screen = host.read(name, BLOCKED_SCREEN_LINES)?;
    let accepts_trust = trust_pattern.is_some_and(|p| screen.contains(p));
    if !accepts_trust {
        return Ok(Settled {
            ready: false,
            status,
            screen: Some(screen),
        });
    }
    host.send_keys(name, &["enter".to_string()])?;
    let until = [AgentStatus::Idle, AgentStatus::Done, AgentStatus::Blocked];
    let agent = host.wait(name, &until, TRUST_SETTLE_TIMEOUT)?;
    let ready = matches!(agent.status, AgentStatus::Idle | AgentStatus::Done);
    let screen = if ready {
        None
    } else {
        Some(host.read(name, BLOCKED_SCREEN_LINES)?)
    };
    Ok(Settled {
        ready,
        status: Some(agent.status),
        screen,
    })
}

pub(super) enum FirstPrompt {
    Typed(PromptOutcome),
    BlockedFirst(Settled),
}

/// Types the first prompt into an agent that looked ready. An agent can show a dialog
/// (a folder trust question, say) after it first reads as idle; that is a launch that
/// stopped at a dialog, reported with its screen, not a failed spawn.
pub(super) fn submit_at_start(
    host: &dyn HostBackend,
    name: &str,
    prompt: &str,
) -> Result<FirstPrompt, AgentHostError> {
    match host.submit(name, prompt) {
        Ok(outcome) => Ok(FirstPrompt::Typed(outcome)),
        Err(AgentHostError::Api { code, .. }) if code == AGENT_BLOCKED_CODE => {
            Ok(FirstPrompt::BlockedFirst(Settled {
                ready: false,
                status: Some(AgentStatus::Blocked),
                screen: Some(host.read(name, BLOCKED_SCREEN_LINES)?),
            }))
        }
        Err(e) => Err(e),
    }
}

/// The host's error code for text refused because the agent waits at a dialog.
const AGENT_BLOCKED_CODE: &str = "agent_blocked";

/// The session is recorded, but a call to its host failed before its start was seen through.
pub(super) fn unseen_start(e: &AgentHostError, prompt_waits: bool) -> String {
    let prompt = if prompt_waits {
        " The prompt may not have been typed: read harness_session_logs, and send it with harness_session_send if it is missing."
    } else {
        ""
    };
    format!(
        "The session was started and is tracked, but HQ could not see its start through ({e}).{prompt} Check it with harness_session_status before you start another for the same work."
    )
}

pub(super) const STILL_STARTING: &str = "The agent was still starting when the launch bound ran out. A prompt given at launch runs once it is ready; wait for it with harness_session_wait.";
pub(super) const STILL_STARTING_UNTYPED: &str = "The agent was still starting when the launch bound ran out, so the prompt was not typed. Wait for it with harness_session_wait, then send the prompt.";
