//! The web chat's wire form of a session event.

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
    let v = match event {
        SessionEvent::TextDelta(s) => {
            serde_json::json!({"type": "text_delta", "thread_id": tid, "content": s, "thinking": false})
        }
        SessionEvent::Reasoning(s) => {
            serde_json::json!({"type": "reasoning_delta", "thread_id": tid, "content": s})
        }
        SessionEvent::ToolStart {
            tool_name,
            tool_call_id,
            arguments,
        } => {
            let args = record::args_preview(arguments, LIVE_ARGS_CHARS);
            let step = record::step_words(tool_name, arguments);
            serde_json::json!({"type": "tool_start", "thread_id": tid, "tool_name": tool_name, "tool_call_id": tool_call_id, "args": args, "step": step})
        }
        SessionEvent::ToolPreparing {
            tool_name,
            tool_call_id,
        } => {
            let step = record::step_words(tool_name, &serde_json::Value::Null);
            serde_json::json!({"type": "tool_preparing", "thread_id": tid, "tool_call_id": tool_call_id, "tool_name": tool_name, "step": step})
        }
        SessionEvent::ToolProgress {
            tool_call_id,
            message,
            ..
        } => {
            serde_json::json!({"type": "tool_progress", "thread_id": tid, "tool_call_id": tool_call_id, "message": message})
        }
        SessionEvent::ToolEnd {
            tool_name,
            tool_call_id,
            result,
        } => {
            let preview = record::result_preview(result, record::LIVE_RESULT_CHARS);
            serde_json::json!({"type": "tool_end", "thread_id": tid, "tool_call_id": tool_call_id, "tool_name": tool_name, "result": preview, "helpers": helpers})
        }
        SessionEvent::AdvisorStart {
            call_id,
            advisor,
            family,
            lens,
        } => {
            serde_json::json!({"type": "advisor_start", "thread_id": tid, "call_id": call_id, "advisor": advisor, "family": family, "lens": lens})
        }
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
        } => {
            serde_json::json!({"type": "advisor_end", "thread_id": tid, "call_id": call_id, "advisor": advisor, "family": family, "lens": lens, "verdict": verdict, "headline": headline, "points": points, "blind_spots": blind_spots, "duration_ms": duration_ms})
        }
        SessionEvent::StepCredits { turn, delta, .. } => {
            serde_json::json!({"type": "step_credits", "thread_id": tid, "turn": turn, "delta": delta})
        }
        SessionEvent::Error(msg) => {
            serde_json::json!({"type": "error", "thread_id": tid, "content": msg})
        }
        SessionEvent::BudgetExhausted { spent, budget } => serde_json::json!({
            "type": "error",
            "thread_id": tid,
            "content": format!("Budget exhausted: spent ${spent:.2} of ${budget:.2}"),
        }),
        _ => return None,
    };
    Some(v.to_string())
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
