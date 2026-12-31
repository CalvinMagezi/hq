//! Cache breakpoints for the two Copilot wires that take them: Claude over `/v1/messages` and
//! GPT-5.6 or later over `/responses`. Each tells the service where the part of a request that the
//! next turn sends again unchanged ends. Gemini caches by itself and takes no mark.
//!
//! GitHub does not document either field for its API, so a request it turns down with a 400 goes
//! again without the marks, and if that one is taken the model is not sent them again until HQ
//! restarts.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, MutexGuard};

use hq_core::types::TURN_CONTEXT_HEADER;
use serde_json::{Value, json};

use crate::anthropic::history_anchor;

/// How many of the owner's earlier messages get a mark on `/responses`. The older one was written
/// by the turn before, which is what this turn reads; the newer one is for the turn after.
const RESPONSES_MARKS: usize = 2;

static REFUSED: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(Mutex::default);

fn set() -> MutexGuard<'static, HashSet<u64>> {
    REFUSED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the model or account `key` stands for turned the marks down.
pub(crate) fn refused(key: u64) -> bool {
    set().contains(&key)
}

pub(crate) fn refuse(key: u64) {
    set().insert(key);
}

/// Claude on Copilot: a mark after the tools and system prompt, one at the end of the stable
/// history and one on the newest block, which each tool round trip reads back. Anthropic's
/// automatic top-level field is left out, since a gateway may not know it.
pub(crate) fn mark_messages(body: &mut Value) {
    let ephemeral = json!({"type": "ephemeral"});
    if let Some(block) = history_anchor(body) {
        block.insert("cache_control".to_string(), ephemeral.clone());
    }
    if let Some(block) = body["messages"]
        .as_array_mut()
        .and_then(|m| m.last_mut())
        .and_then(|m| m.get_mut("content"))
        .and_then(Value::as_array_mut)
        .and_then(|c| c.last_mut())
        .and_then(Value::as_object_mut)
    {
        block.insert("cache_control".to_string(), ephemeral.clone());
    }
    // The tools come before the system prompt, so one mark on it covers both.
    if let Some(system) = body.get("system").and_then(Value::as_str) {
        body["system"] = json!([{"type": "text", "text": system, "cache_control": ephemeral}]);
    } else if let Some(tool) = body
        .get_mut("tools")
        .and_then(Value::as_array_mut)
        .and_then(|t| t.last_mut())
        .and_then(Value::as_object_mut)
    {
        tool.insert("cache_control".to_string(), ephemeral);
    }
}

/// Whether a model on `/responses` takes an explicit breakpoint. Earlier GPT models answer 400.
pub(crate) fn takes_breakpoints(model: &str) -> bool {
    model.contains("gpt-5.6") || model.contains("gpt-6")
}

/// GPT on `/responses` writes its own cache entry at the end of the request, past the turn note,
/// which the next turn never sends again. These marks sit on the last owner messages before the
/// note that a reply follows, which the next turn does send again. Without a note there is one
/// turn, and the service's own entry serves it.
pub(crate) fn mark_responses(body: &mut Value) {
    let Some(input) = body["input"].as_array_mut() else {
        return;
    };
    let is_note = |i: &Value| {
        i["role"] == "user"
            && i["content"][0]["text"]
                .as_str()
                .is_some_and(|t| t.starts_with(TURN_CONTEXT_HEADER))
    };
    let Some(note) = input.iter().rposition(is_note) else {
        return;
    };
    let replied = |i: usize| {
        input[i]["role"] == "user"
            && input
                .get(i + 1)
                .is_some_and(|n| n["role"] == "assistant" || n["type"] == "function_call")
    };
    let marks: Vec<usize> = (0..note)
        .rev()
        .filter(|&i| replied(i))
        .take(RESPONSES_MARKS)
        .collect();
    for i in marks {
        input[i]["content"][0]["prompt_cache_breakpoint"] = json!({"mode": "explicit"});
    }
}

/// Take the breakpoints out of a `/responses` body. `false` when it had none.
pub(crate) fn unmark_responses(body: &mut Value) -> bool {
    let mut had = false;
    for part in body["input"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter_map(|i| i.get_mut("content").and_then(Value::as_array_mut))
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        had |= part.remove("prompt_cache_breakpoint").is_some();
    }
    had
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note() -> String {
        format!("{TURN_CONTEXT_HEADER}\nmemories")
    }

    fn user(text: &str) -> Value {
        json!({"role": "user", "content": [{"type": "input_text", "text": text}]})
    }

    fn reply(text: &str) -> Value {
        json!({"role": "assistant", "content": [{"type": "output_text", "text": text}]})
    }

    fn marked(body: &Value) -> Vec<usize> {
        let input = body["input"].as_array().unwrap();
        (0..input.len())
            .filter(|&i| !input[i]["content"][0]["prompt_cache_breakpoint"].is_null())
            .collect()
    }

    #[test]
    fn responses_marks_the_last_two_answered_messages_before_the_note() {
        let mut body = json!({"input": [
            user("one"), reply("a"), user("two"), reply("b"), user("three"), reply("c"),
            user("topic index"), user(&note()), user("four"),
            {"type": "function_call", "call_id": "1", "name": "x", "arguments": "{}"},
            {"type": "function_call_output", "call_id": "1", "output": "ok"},
        ]});
        let before = body.clone();
        mark_responses(&mut body);
        assert_eq!(marked(&body), vec![2, 4]);
        assert!(unmark_responses(&mut body));
        assert_eq!(body, before);
        assert!(!unmark_responses(&mut body));
    }

    #[test]
    fn responses_leaves_a_request_without_a_note_or_history_alone() {
        for input in [
            json!([user("one"), reply("a"), user("two")]),
            json!([user(&note()), user("one")]),
        ] {
            let mut body = json!({ "input": input });
            mark_responses(&mut body);
            assert!(marked(&body).is_empty(), "{body}");
        }
    }

    #[test]
    fn only_newer_gpt_models_take_a_breakpoint() {
        assert!(takes_breakpoints("gpt-6-luna"));
        assert!(takes_breakpoints("gpt-6.2-sol"));
        assert!(!takes_breakpoints("gpt-5.4"));
        assert!(!takes_breakpoints("gemini-4-neon"));
    }

    #[test]
    fn claude_is_marked_on_system_history_and_newest_block() {
        let mut body = json!({
            "system": "soul",
            "tools": [{"name": "t"}],
            "messages": [
                {"role": "user", "content": [{"type": "text", "text": "q"}]},
                {"role": "assistant", "content": [{"type": "text", "text": "a"}]},
                {"role": "user", "content": [
                    {"type": "text", "text": "topic index"},
                    {"type": "text", "text": note()},
                    {"type": "text", "text": "next"},
                ]},
            ],
        });
        mark_messages(&mut body);
        let ephemeral = json!({"type": "ephemeral"});
        assert_eq!(body["system"][0]["text"], "soul");
        assert_eq!(body["system"][0]["cache_control"], ephemeral);
        assert_eq!(
            body["messages"][1]["content"][0]["cache_control"],
            ephemeral
        );
        assert_eq!(
            body["messages"][2]["content"][2]["cache_control"],
            ephemeral
        );
        assert_eq!(body.to_string().matches("cache_control").count(), 3);
    }
}
