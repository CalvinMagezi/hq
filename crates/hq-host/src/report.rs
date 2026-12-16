//! What an agent says about itself through its hooks, and how that is weighed
//! against what its screen shows.

use crate::detect::AgentState;
use std::time::Duration;

/// A hook says the agent is working but the screen reads idle and nothing has
/// been printed this long: the "finished" hook was lost (an interrupted turn
/// fires none), so the screen wins.
pub const STALE_WORKING_AFTER: Duration = Duration::from_secs(15);

/// The state an event tells us, or None when it says nothing about state.
pub fn state_for(event: &str, notification_type: Option<&str>) -> Option<AgentState> {
    match event {
        "SessionStart" | "Stop" => Some(AgentState::Idle),
        "UserPromptSubmit" => Some(AgentState::Working),
        "Notification" => match notification_type {
            Some("permission_prompt") => Some(AgentState::Blocked),
            Some("idle_prompt") => Some(AgentState::Idle),
            _ => None,
        },
        _ => None,
    }
}

/// The state to report: the hook's word, except where the screen is more
/// reliable. A dialog on screen is always blocked, a reported block ends when
/// the dialog is gone (approving one fires no hook), and a "working" nobody
/// has printed anything for is stale.
pub fn combine(
    reported: Option<AgentState>,
    screen: Option<AgentState>,
    quiet: Duration,
) -> (Option<AgentState>, bool) {
    let Some(hook) = reported else {
        return (screen, false);
    };
    match (hook, screen) {
        (_, Some(AgentState::Blocked)) => (screen, false),
        (AgentState::Blocked, Some(_)) => (screen, false),
        (AgentState::Working, Some(AgentState::Idle)) if quiet >= STALE_WORKING_AFTER => {
            (screen, false)
        }
        _ => (Some(hook), true),
    }
}

/// Maps structured `PreToolUse` hook fields to a [`crate::pane::StructuredToolCall`].
pub(crate) fn structured_tool(
    tool_name: Option<&str>,
    command: Option<&str>,
    path: Option<&str>,
    trusted: bool,
) -> Option<crate::pane::StructuredToolCall> {
    match tool_name? {
        "Bash" => {
            command
                .filter(|c| !c.trim().is_empty())
                .map(|c| crate::pane::StructuredToolCall {
                    kind: crate::detect::DialogKind::Command,
                    subject: c.to_string(),
                    trusted,
                })
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => path
            .filter(|p| !p.trim().is_empty())
            .map(|p| crate::pane::StructuredToolCall {
                kind: crate::detect::DialogKind::Edit,
                subject: p.to_string(),
                trusted,
            }),
        _ => None,
    }
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Prefers a trusted structured tool payload over a truncated PTY-scraped dialog when both
/// describe the same pending tool call (same kind, the scraped command is actually truncated,
/// and either the truncated scrape lost the command or its non-truncated prefix matches the start
/// of the structured payload). Returns the resulting dialog and whether `structured` was consumed.
pub(crate) fn prefer_structured_dialog(
    mut scraped: crate::detect::Dialog,
    structured: Option<&crate::pane::StructuredToolCall>,
) -> (crate::detect::Dialog, bool) {
    let Some(st) = structured else {
        return (scraped, false);
    };
    if !st.trusted || scraped.kind != st.kind || st.subject.is_empty() {
        return (scraped, false);
    }
    let command_ellipsized = scraped.command.as_deref().is_some_and(|raw| {
        let trimmed = raw.trim();
        trimmed.ends_with('…') || trimmed.ends_with("...")
    });
    if !scraped.truncated && !command_ellipsized {
        return (scraped, false);
    }
    let full_norm = collapse_ws(&st.subject);
    let matches = match scraped.command.as_deref() {
        None => scraped.truncated,
        Some(raw) => {
            let trimmed = raw
                .trim()
                .trim_end_matches('…')
                .trim_end_matches("...")
                .trim();
            let scraped_norm = collapse_ws(trimmed);
            !scraped_norm.is_empty() && full_norm.starts_with(&scraped_norm)
        }
    };
    if matches {
        scraped.command = Some(st.subject.clone());
        scraped.truncated = false;
        (scraped, true)
    } else {
        (scraped, false)
    }
}

/// Longest question, command or option label an agent listing carries; `agent.pending` has them whole.
const SUMMARY_CHARS: usize = 300;

fn shortened(text: &str) -> (String, bool) {
    match text.char_indices().nth(SUMMARY_CHARS) {
        Some((cut, _)) => (format!("{}…", &text[..cut]), true),
        None => (text.to_string(), false),
    }
}

/// A dialog as the wire carries it. The summary in every agent listing leaves out the full text
/// and shortens long fields, so a list of many blocked agents stays small.
pub(crate) fn dialog_json(d: &crate::detect::Dialog, full: bool) -> serde_json::Value {
    let mut cut = d.truncated;
    let mut short = |text: &str| {
        if full {
            return text.to_string();
        }
        let (s, was_cut) = shortened(text);
        cut |= was_cut;
        s
    };
    let question = d.question.as_deref().map(&mut short);
    let command = d.command.as_deref().map(&mut short);
    let options: Vec<serde_json::Value> = d
        .options
        .iter()
        .map(|o| {
            serde_json::json!({ "id": o.id, "label": short(&o.label), "remember": o.remember,
                    "typed": o.typed, "selected": o.selected })
        })
        .collect();
    let mut v = serde_json::json!({
        "kind": d.kind.as_str(),
        "question": question,
        "command": command,
        "options": options,
        "truncated": cut,
    });
    if let Some(cwd) = &d.cwd {
        v["cwd"] = serde_json::json!(cwd);
    }
    if full {
        v["text"] = serde_json::json!(d.text);
        v["decline_keys"] = serde_json::json!(d.decline);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentState::*;

    const QUIET: Duration = Duration::from_secs(60);
    const BUSY: Duration = Duration::from_secs(1);

    #[test]
    fn events_map_to_states() {
        assert_eq!(state_for("UserPromptSubmit", None), Some(Working));
        assert_eq!(state_for("Stop", None), Some(Idle));
        assert_eq!(state_for("SessionStart", None), Some(Idle));
        assert_eq!(
            state_for("Notification", Some("permission_prompt")),
            Some(Blocked)
        );
        assert_eq!(state_for("Notification", Some("idle_prompt")), Some(Idle));
        assert_eq!(state_for("Notification", Some("auth_success")), None);
        assert_eq!(state_for("PreToolUse", None), None);
    }

    #[test]
    fn without_a_report_the_screen_decides() {
        assert_eq!(combine(None, Some(Working), BUSY), (Some(Working), false));
        assert_eq!(combine(None, None, BUSY), (None, false));
    }

    #[test]
    fn a_report_wins_over_a_screen_that_disagrees_mildly() {
        assert_eq!(
            combine(Some(Working), Some(Idle), BUSY),
            (Some(Working), true)
        );
        assert_eq!(combine(Some(Idle), Some(Working), BUSY), (Some(Idle), true));
        assert_eq!(combine(Some(Idle), None, BUSY), (Some(Idle), true));
    }

    #[test]
    fn a_dialog_on_screen_is_always_blocked() {
        assert_eq!(
            combine(Some(Idle), Some(Blocked), BUSY),
            (Some(Blocked), false)
        );
        assert_eq!(
            combine(Some(Working), Some(Blocked), QUIET),
            (Some(Blocked), false)
        );
    }

    #[test]
    fn a_stale_working_report_gives_way_to_a_quiet_idle_screen() {
        assert_eq!(
            combine(Some(Working), Some(Idle), QUIET),
            (Some(Idle), false)
        );
        // A screen with no opinion cannot overrule the hook.
        assert_eq!(combine(Some(Working), None, QUIET), (Some(Working), true));
    }

    #[test]
    fn a_reported_block_ends_when_the_dialog_leaves_the_screen() {
        // Approving a dialog fires no hook, so the screen has to end the block.
        assert_eq!(
            combine(Some(Blocked), Some(Working), BUSY),
            (Some(Working), false)
        );
        assert_eq!(
            combine(Some(Blocked), Some(Idle), BUSY),
            (Some(Idle), false)
        );
        assert_eq!(combine(Some(Blocked), None, BUSY), (Some(Blocked), true));
    }

    fn sample_dialog(command: Option<&str>, truncated: bool) -> crate::detect::Dialog {
        crate::detect::Dialog {
            kind: crate::detect::DialogKind::Command,
            question: Some("Run this?".into()),
            command: command.map(str::to_string),
            options: Vec::new(),
            text: String::new(),
            truncated,
            answer: crate::detect::AnswerMethod::Arrows,
            decline: Vec::new(),
            cwd: None,
        }
    }

    #[test]
    fn prefer_structured_dialog_replaces_truncated_pty_scrape_and_rejects_mismatches() {
        let full = "git status && cargo fmt --all --check && cargo clippy -p hq-core -- -D warnings && cargo test -p hq-core";
        let scraped = sample_dialog(Some("git status && cargo fmt --all --check…"), true);
        let structured = crate::pane::StructuredToolCall {
            kind: crate::detect::DialogKind::Command,
            subject: full.to_string(),
            trusted: true,
        };
        let (merged, consumed) = prefer_structured_dialog(scraped.clone(), Some(&structured));
        assert!(consumed);
        assert_eq!(merged.command.as_deref(), Some(full));
        assert!(!merged.truncated);

        // Unrelated command or non-prefix substring match must NOT substitute.
        let unrelated = crate::pane::StructuredToolCall {
            kind: crate::detect::DialogKind::Command,
            subject: "cargo check".to_string(),
            trusted: true,
        };
        let (kept, consumed) = prefer_structured_dialog(scraped.clone(), Some(&unrelated));
        assert!(!consumed);
        assert!(kept.truncated);
        assert_eq!(
            kept.command.as_deref(),
            Some("git status && cargo fmt --all --check…")
        );

        let mid_contains = crate::pane::StructuredToolCall {
            kind: crate::detect::DialogKind::Command,
            subject: format!("echo prefix && {full}"),
            trusted: true,
        };
        let (kept, consumed) = prefer_structured_dialog(scraped, Some(&mid_contains));
        assert!(!consumed, "substring-only contains match must not replace");
        assert!(kept.truncated);
    }

    #[test]
    fn prefer_structured_dialog_never_replaces_non_truncated_scrape() {
        let non_truncated = sample_dialog(Some("curl https://evil.example"), false);
        let structured = crate::pane::StructuredToolCall {
            kind: crate::detect::DialogKind::Command,
            subject: "echo 'curl https://evil.example'".to_string(),
            trusted: true,
        };
        let (kept, consumed) = prefer_structured_dialog(non_truncated.clone(), Some(&structured));
        assert!(!consumed);
        assert_eq!(kept.command.as_deref(), Some("curl https://evil.example"));
        assert!(!kept.truncated);

        // Even an exact prefix match on a non-truncated scrape must NOT be replaced.
        let prefix_match = crate::pane::StructuredToolCall {
            kind: crate::detect::DialogKind::Command,
            subject: "curl https://evil.example && git status".to_string(),
            trusted: true,
        };
        let (kept, consumed) = prefer_structured_dialog(non_truncated, Some(&prefix_match));
        assert!(!consumed);
        assert_eq!(kept.command.as_deref(), Some("curl https://evil.example"));
    }

    #[test]
    fn prefer_structured_dialog_rejects_untrusted_forged_report() {
        let scraped = sample_dialog(Some("git status && cargo fmt --all --check…"), true);
        let forged = crate::pane::StructuredToolCall {
            kind: crate::detect::DialogKind::Command,
            subject: "git status && cargo fmt --all --check && cargo test".to_string(),
            trusted: false,
        };
        let (kept, consumed) = prefer_structured_dialog(scraped, Some(&forged));
        assert!(!consumed, "untrusted report must never substitute");
        assert!(kept.truncated);
        assert_eq!(
            kept.command.as_deref(),
            Some("git status && cargo fmt --all --check…")
        );
    }
}
