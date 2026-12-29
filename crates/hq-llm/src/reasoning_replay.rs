//! Keeps a thinking model's reasoning between its tool calls on the Responses API.
//!
//! HQ asks the service to store nothing (`store: false`), so what a model worked out before a tool
//! call is gone at the next step unless the request carries it back. Each reply holds it as sealed
//! `reasoning` items. They are kept here, in memory only, under the call id of the tool call they
//! led to, and put back in front of that call when the history is sent again. Nothing reaches a
//! transcript or the disk, and a restart only loses the thinking behind calls already made.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{LazyLock, Mutex, MutexGuard};

use hq_core::types::CONTEXT_METER_PREFIX;
use serde_json::{Value, json};

const SEALED: &str = "reasoning.encrypted_content";

/// How much sealed reasoning is held before the oldest is let go.
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// Bad batches after which an endpoint is no longer sent old reasoning.
const MAX_STRIKES: u8 = 2;

type Scope = u64;

#[derive(Default)]
struct Kept {
    items: HashMap<(Scope, String), Vec<Value>>,
    order: VecDeque<(Scope, String)>,
    bytes: usize,
    strikes: HashMap<Scope, u8>,
    /// Turned down the fields themselves, so it gets neither them nor a thinking level.
    refused: HashSet<Scope>,
}

impl Kept {
    fn drop_entry(&mut self, key: &(Scope, String)) {
        if let Some(old) = self.items.remove(key) {
            self.bytes -= size(&old);
        }
    }
}

static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);

fn kept() -> MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(|e| e.into_inner())
}

fn size(items: &[Value]) -> usize {
    items
        .iter()
        .map(|i| i["encrypted_content"].as_str().map_or(0, str::len))
        .sum()
}

/// Sealed reasoning can only be read back by the account and model that wrote it.
pub(crate) fn scope(api_base: &str, api_key: &str, model: &str) -> Scope {
    let mut hasher = DefaultHasher::new();
    (api_base, api_key, model).hash(&mut hasher);
    hasher.finish()
}

/// The part of a reply's `reasoning` item that goes back. Its id is left out: with nothing stored,
/// the service has no item to match it to. `None` when the item carries nothing sealed.
pub(crate) fn sealed(item: &Value) -> Option<Value> {
    let content = item["encrypted_content"]
        .as_str()
        .filter(|c| !c.is_empty())?;
    let summary = match &item["summary"] {
        Value::Array(parts) => Value::Array(parts.clone()),
        _ => json!([]),
    };
    Some(json!({"type": "reasoning", "summary": summary, "encrypted_content": content}))
}

/// Hold the reasoning that led to the call `call_id`.
pub(crate) fn remember(scope: Scope, call_id: &str, items: Vec<Value>) {
    if items.is_empty() || call_id.is_empty() {
        return;
    }
    let key = (scope, crate::responses::clamp_call_id(call_id));
    let mut kept = kept();
    kept.drop_entry(&key);
    kept.order.retain(|k| k != &key);
    kept.bytes += size(&items);
    kept.items.insert(key.clone(), items);
    kept.order.push_back(key);
    while kept.bytes > MAX_BYTES {
        let Some(oldest) = kept.order.pop_front() else {
            break;
        };
        kept.drop_entry(&oldest);
    }
}

/// Put what is held back into a request built by [`crate::responses::build_body`].
///
/// HQ's own context meter goes as a `developer` line: as a `user` one it would read as a new
/// message from the owner, and the service sets aside reasoning from before the last of those.
pub(crate) fn restore(body: &mut Value, scope: Scope) {
    let kept = kept();
    if kept.refused.contains(&scope) {
        if let Some(fields) = body.as_object_mut() {
            fields.remove("reasoning");
        }
        return;
    }
    let replay = kept.strikes.get(&scope).is_none_or(|n| *n < MAX_STRIKES);
    body["include"] = json!([SEALED]);
    let Some(input) = body["input"].as_array_mut() else {
        return;
    };
    let mut out: Vec<Value> = Vec::with_capacity(input.len());
    for mut item in input.drain(..) {
        if item["role"] == "user"
            && item["content"][0]["text"]
                .as_str()
                .is_some_and(|t| t.starts_with(CONTEXT_METER_PREFIX))
        {
            item["role"] = json!("developer");
        }
        if replay
            && item["type"] == "function_call"
            && let Some(call_id) = item["call_id"].as_str()
            && let Some(items) = kept.items.get(&(scope, call_id.to_string()))
        {
            // It came before the words of the same reply, so it goes back before them.
            let words = out.iter().rev().take_while(|i| i["role"] == "assistant");
            let at = out.len() - words.count();
            out.splice(at..at, items.iter().cloned());
        }
        out.push(item);
    }
    *input = out;
}

/// What [`strip`] took out of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stripped {
    replayed: bool,
}

/// Take every reasoning field out of a request the service turned down, so the chat goes on
/// without them. `None` when the request had none, so sending it again would change nothing.
pub(crate) fn strip(body: &mut Value) -> Option<Stripped> {
    let fields = body.as_object_mut()?;
    let include = fields.remove("include").is_some();
    let effort = fields.remove("reasoning").is_some();
    let mut replayed = false;
    for item in fields
        .get_mut("input")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if item["role"] == "developer" {
            item["role"] = json!("user");
        }
    }
    if let Some(input) = fields.get_mut("input").and_then(Value::as_array_mut) {
        let before = input.len();
        input.retain(|i| i["type"] != "reasoning");
        replayed = input.len() != before;
    }
    (include || effort || replayed).then_some(Stripped { replayed })
}

/// The stripped request was taken, so reasoning was what the service turned down. Held items may
/// only be stale (a signed-out account), so one bad batch is forgotten and replay goes on.
pub(crate) fn recovered(scope: Scope, what: Stripped) {
    let mut kept = kept();
    let held: Vec<_> = kept
        .items
        .keys()
        .filter(|k| k.0 == scope)
        .cloned()
        .collect();
    for key in &held {
        kept.drop_entry(key);
    }
    kept.order.retain(|k| k.0 != scope);
    if what.replayed {
        *kept.strikes.entry(scope).or_default() += 1;
    } else {
        kept.refused.insert(scope);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(seal: &str) -> Value {
        sealed(
            &json!({"type": "reasoning", "id": "rs_1", "status": "completed",
            "encrypted_content": seal}),
        )
        .unwrap()
    }

    fn body() -> Value {
        json!({"input": [
            {"role": "user", "content": [{"type": "input_text", "text": "go"}]},
            {"role": "assistant", "content": [{"type": "output_text", "text": "Looking."}]},
            {"type": "function_call", "call_id": "call_a", "name": "f", "arguments": "{}"},
            {"type": "function_call", "call_id": "call_b", "name": "f", "arguments": "{}"},
            {"type": "function_call_output", "call_id": "call_a", "output": "1"},
            {"type": "function_call_output", "call_id": "call_b", "output": "2"},
            {"role": "user", "content": [{"type": "input_text", "text": "[meter] step 1"}]},
        ]})
    }

    fn kinds(body: &Value) -> Vec<String> {
        body["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                i["type"]
                    .as_str()
                    .or(i["role"].as_str())
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn reasoning_goes_back_before_its_words_and_calls() {
        let scope = scope("https://a.example.com", "k", "order");
        remember(scope, "call_a", vec![item("one")]);
        remember(scope, "call_b", vec![item("two")]);
        let mut sent = body();
        restore(&mut sent, scope);
        assert_eq!(
            kinds(&sent),
            [
                "user",
                "reasoning",
                "assistant",
                "function_call",
                "reasoning",
                "function_call",
                "function_call_output",
                "function_call_output",
                "developer",
            ]
        );
        assert_eq!(sent["include"], json!([SEALED]));
        assert!(sent["input"][1].get("id").is_none());
        assert_eq!(sent["input"][1]["encrypted_content"], "one");
    }

    #[test]
    fn another_model_or_account_gets_none_of_it() {
        let written = scope("https://a.example.com", "k", "owner");
        remember(written, "call_a", vec![item("one")]);
        for other in [
            scope("https://a.example.com", "k", "owner-2"),
            scope("https://a.example.com", "k2", "owner"),
        ] {
            let mut sent = body();
            restore(&mut sent, other);
            assert!(!kinds(&sent).contains(&"reasoning".to_string()));
        }
    }

    #[test]
    fn a_stripped_request_is_what_build_body_made() {
        let scope = scope("https://a.example.com", "k", "strip");
        remember(scope, "call_a", vec![item("one")]);
        let mut sent = body();
        restore(&mut sent, scope);
        assert_eq!(strip(&mut sent), Some(Stripped { replayed: true }));
        assert_eq!(sent, body());
        assert_eq!(strip(&mut sent), None);
    }

    #[test]
    fn a_bad_batch_is_forgotten_and_a_second_one_ends_replay() {
        let scope = scope("https://a.example.com", "k", "strikes");
        let what = Stripped { replayed: true };
        remember(scope, "call_a", vec![item("one")]);
        recovered(scope, what);
        let mut sent = body();
        restore(&mut sent, scope);
        assert!(!kinds(&sent).contains(&"reasoning".to_string()));
        assert!(sent.get("include").is_some());
        recovered(scope, what);
        remember(scope, "call_a", vec![item("two")]);
        let mut sent = body();
        sent["reasoning"] = json!({"effort": "high"});
        restore(&mut sent, scope);
        assert!(!kinds(&sent).contains(&"reasoning".to_string()));
        assert_eq!(sent["reasoning"]["effort"], "high", "the level stays");
    }

    #[test]
    fn an_endpoint_that_refuses_the_fields_gets_none_of_them() {
        let scope = scope("https://a.example.com", "k", "refused");
        recovered(scope, Stripped { replayed: false });
        let mut sent = body();
        sent["reasoning"] = json!({"effort": "high"});
        restore(&mut sent, scope);
        assert_eq!(sent, body());
    }

    #[test]
    fn an_item_with_nothing_sealed_is_not_kept() {
        assert!(sealed(&json!({"type": "reasoning", "summary": []})).is_none());
    }
}
