//! The web chat's wire form of a session event.

use hq_core::frames::{
    AdvisorEnd, AdvisorStart, Failed, ReasoningDelta, ServerFrame, StepCredits, TextDelta, ToolEnd,
    ToolPreparing, ToolProgress, ToolStart,
};
use hq_core::types::SessionEvent;

use super::record;

/// Longest tool arguments sent live; the stored copy has its own, smaller cap.
const LIVE_ARGS_CHARS: usize = 4_000;

/// Map a session event to the web chat wire format. `TurnEnd` is per agent-loop
/// iteration, so it is not forwarded: the driver sends one `turn_end` per reply.
pub(super) fn session_event_json(
    event: &SessionEvent,
    tid: &Option<String>,
    helpers: &[serde_json::Value],
) -> Option<String> {
    let frame: ServerFrame = match event {
        SessionEvent::TextDelta(s) => TextDelta {
            thread_id: tid.clone(),
            content: s.clone(),
            thinking: false,
        }
        .into(),
        SessionEvent::Reasoning(s) => ReasoningDelta {
            thread_id: tid.clone(),
            content: s.clone(),
        }
        .into(),
        SessionEvent::ToolStart {
            tool_name,
            tool_call_id,
            arguments,
        } => ToolStart {
            thread_id: tid.clone(),
            tool_call_id: tool_call_id.clone(),
            tool_name: tool_name.clone(),
            args: record::args_preview(arguments, LIVE_ARGS_CHARS),
            step: serde_json::json!(record::step_words(tool_name, arguments)),
        }
        .into(),
        SessionEvent::ToolPreparing {
            tool_name,
            tool_call_id,
        } => ToolPreparing {
            thread_id: tid.clone(),
            tool_call_id: tool_call_id.clone(),
            tool_name: tool_name.clone(),
            step: serde_json::json!(record::step_words(tool_name, &serde_json::Value::Null)),
        }
        .into(),
        SessionEvent::ToolProgress {
            tool_call_id,
            message,
            ..
        } => ToolProgress {
            thread_id: tid.clone(),
            tool_call_id: tool_call_id.clone(),
            message: message.clone(),
        }
        .into(),
        SessionEvent::ToolEnd {
            tool_name,
            tool_call_id,
            result,
        } => ToolEnd {
            thread_id: tid.clone(),
            tool_call_id: tool_call_id.clone(),
            tool_name: tool_name.clone(),
            result: record::result_preview(result, record::LIVE_RESULT_CHARS),
            helpers: helpers.to_vec(),
        }
        .into(),
        SessionEvent::AdvisorStart {
            call_id,
            advisor,
            family,
            lens,
        } => AdvisorStart {
            thread_id: tid.clone(),
            call_id: call_id.clone(),
            advisor: advisor.clone(),
            family: family.clone(),
            lens: lens.clone(),
        }
        .into(),
        SessionEvent::AdvisorEnd {
            call_id,
            advisor,
            family,
            lens,
            verdict,
            headline,
            points,
            blind_spots,
            duration_ms,
        } => AdvisorEnd {
            thread_id: tid.clone(),
            call_id: call_id.clone(),
            advisor: advisor.clone(),
            family: family.clone(),
            lens: lens.clone(),
            verdict: verdict.clone(),
            headline: headline.clone(),
            points: points.clone(),
            blind_spots: blind_spots.clone(),
            duration_ms: *duration_ms,
        }
        .into(),
        SessionEvent::StepCredits { turn, delta, .. } => StepCredits {
            thread_id: tid.clone(),
            turn: *turn,
            delta: *delta,
        }
        .into(),
        SessionEvent::Error(msg) => Failed {
            thread_id: tid.clone(),
            content: msg.clone(),
        }
        .into(),
        SessionEvent::BudgetExhausted { spent, budget } => Failed {
            thread_id: tid.clone(),
            content: format!("This reply reached its spending limit: ${spent:.2} of ${budget:.2}."),
        }
        .into(),
        _ => return None,
    };
    Some(frame.wire())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advisor_events_become_frames_with_the_thread_and_call_id() {
        let tid = Some("t1".to_string());
        let frame = |event| -> serde_json::Value {
            serde_json::from_str(&session_event_json(&event, &tid, &[]).unwrap()).unwrap()
        };
        let start = frame(SessionEvent::AdvisorStart {
            call_id: "c1".into(),
            advisor: "gpt-6.1-terra".into(),
            family: "openai".into(),
            lens: "risk".into(),
        });
        assert_eq!(
            start,
            serde_json::json!({"type": "advisor_start", "thread_id": "t1", "call_id": "c1",
                "advisor": "gpt-6.1-terra", "family": "openai", "lens": "risk"})
        );
        let end = frame(SessionEvent::AdvisorEnd {
            call_id: "c1".into(),
            advisor: "gpt-6.1-terra".into(),
            family: "openai".into(),
            lens: "risk".into(),
            verdict: "rethink".into(),
            headline: "h".into(),
            points: vec!["p".into()],
            blind_spots: vec!["b".into()],
            duration_ms: 9,
        });
        assert_eq!(end["type"], "advisor_end");
        assert_eq!(end["thread_id"], "t1");
        assert_eq!(end["call_id"], "c1");
        assert_eq!(end["blind_spots"], serde_json::json!(["b"]));
        assert_eq!(end["duration_ms"], 9);
    }
}
