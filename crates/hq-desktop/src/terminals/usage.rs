//! What is left of the allowance of the agent in a pane, for the signal bar.
//!
//! The page names an agent kind, never a lane or a command. Only the agents whose own login this
//! computer's host can read have a lane here. The host reads the agent's own login on this
//! machine and asks that agent's own provider (`hq-host/src/quota`); no credential reaches the
//! page, and nothing goes to HQ or to any other service.

use serde_json::{Value, json};

/// The lane the host reads for an agent kind, in any spelling the host or a helper uses. `None`
/// for an agent with no reader (Gemini CLI and the rest), which shows nothing.
pub fn lane_of(agent: &str) -> Option<&'static str> {
    match agent.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => Some("claude"),
        "codex" => Some("codex"),
        "copilot" | "github-copilot" => Some("copilot"),
        "agy" | "antigravity" => Some("agy"),
        "cursor" | "cursor-agent" => Some("cursor"),
        "opencode" | "open-code" | "opencode-go" | "opencode-lean" => Some("opencode"),
        _ => None,
    }
}

/// The one reading for `lane` out of what the host sent, as the page takes it: windows, account
/// label, how sure the host is and why not. Anything the page does not need is dropped.
pub fn reading(lane: &str, quotas: &Value) -> Value {
    let found = quotas
        .as_array()
        .into_iter()
        .flatten()
        .find(|q| q.get("lane").and_then(Value::as_str) == Some(lane));
    let Some(q) = found else {
        return json!({ "lane": lane, "confidence": "unknown", "reason": "this computer's terminal host did not report it, probably because it is older than this app and does not know the request; quit and reopen the app so it starts a fresh one", "windows": [] });
    };
    json!({
        "lane": lane,
        "account": q.get("account").cloned().unwrap_or(Value::Null),
        "confidence": q.get("confidence").cloned().unwrap_or(json!("unknown")),
        "reason": q.get("reason").cloned().unwrap_or(Value::Null),
        "observed_at": q.get("observed_at").cloned().unwrap_or(Value::Null),
        "windows": q.get("windows").cloned().unwrap_or_else(|| json!([])),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_an_agent_folds_to_its_lane() {
        assert_eq!(lane_of("claude"), Some("claude"));
        assert_eq!(lane_of("Claude-Code"), Some("claude"));
        assert_eq!(lane_of("antigravity"), Some("agy"));
        assert_eq!(lane_of("github-copilot"), Some("copilot"));
        assert_eq!(lane_of("cursor-agent"), Some("cursor"));
        assert_eq!(lane_of("codex"), Some("codex"));
    }

    #[test]
    fn an_agent_with_no_reader_has_no_lane_and_a_path_is_never_one() {
        assert_eq!(lane_of("opencode"), Some("opencode"));
        assert_eq!(lane_of("gemini"), None);
        assert_eq!(lane_of("../../etc/passwd"), None);
        assert_eq!(lane_of(""), None);
    }

    #[test]
    fn the_reading_keeps_only_what_the_page_needs() {
        let quotas = json!([
            { "lane": "codex", "windows": [], "confidence": "live", "source": "local_log", "observed_at": "2026-12-18T08:00:00Z" },
            { "lane": "claude", "account": "max", "confidence": "live", "source": "api",
              "observed_at": "2026-12-18T08:00:00Z", "token": "must-not-pass",
              "windows": [{ "label": "5 hours", "kind": "five_hour", "used_percent": 42.0, "resets_at": "2026-12-18T10:00:00Z" }] },
        ]);
        let r = reading("claude", &quotas);
        assert_eq!(r["account"], "max");
        assert_eq!(r["windows"][0]["used_percent"], 42.0);
        assert!(r.get("token").is_none() && r.get("source").is_none());
    }

    #[test]
    fn a_lane_the_host_did_not_answer_is_unknown_never_zero() {
        let r = reading("claude", &json!([]));
        assert_eq!(r["confidence"], "unknown");
        assert!(r["windows"].as_array().unwrap().is_empty());
    }
}
