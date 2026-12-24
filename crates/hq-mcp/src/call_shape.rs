//! The shape of an `hq_call`: a tool name, and that tool's own arguments as an object in `args`.
//!
//! A call in any other shape is refused with the right one spelled out. It used to run with no
//! arguments at all, so a search answered "0 results" and a list came back unfiltered. The marks
//! a caller is held to (its session, its scope) are written into `args` too, so a call whose
//! `args` cannot carry them must never reach a tool. Text that holds JSON is refused as well,
//! not read: the checks before this one looked at `args` as sent.

use serde_json::{Map, Value};

/// Why `call` cannot run as sent, in words a model can act on. `None` when its shape is fine.
pub(crate) fn problem(call: &Map<String, Value>) -> Option<String> {
    let what = match call.get("args") {
        // A mark the transport added is not an argument of the tool's own.
        Some(Value::Object(args)) if args.keys().any(|k| !k.starts_with('_')) => return None,
        Some(Value::Object(_)) | Some(Value::Null) | None => {
            let outside: Vec<String> = call
                .keys()
                .filter(|k| !matches!(k.as_str(), "tool" | "args") && !k.starts_with('_'))
                .map(|k| format!("`{k}`"))
                .collect();
            if outside.is_empty() {
                return None;
            }
            format!("{} was outside `args`", outside.join(", "))
        }
        Some(Value::String(_)) => "`args` was text, not an object".to_string(),
        Some(Value::Array(_)) => "`args` was a list, not an object".to_string(),
        Some(_) => "`args` was not an object".to_string(),
    };
    Some(format!(
        "{what}, so nothing ran. Put the tool's own arguments inside `args` as an object: \
         {{\"tool\": \"vault_search\", \"args\": {{\"query\": \"coffee\"}}}}."
    ))
}

#[cfg(test)]
mod tests {
    use super::problem;
    use serde_json::{Value, json};

    fn of(call: Value) -> Option<String> {
        problem(call.as_object().unwrap())
    }

    #[test]
    fn a_call_in_the_right_shape_has_no_problem() {
        for call in [
            json!({"tool": "task_list"}),
            json!({"tool": "task_list", "args": null}),
            json!({"tool": "task_list", "args": {}}),
            json!({"tool": "task_list", "args": {}, "_meta": {"a": 1}}),
            json!({"tool": "vault_search", "args": {"query": "x"}}),
            json!({"tool": "vault_search", "args": {"query": "x"}, "reason": "looking"}),
        ] {
            assert_eq!(of(call.clone()), None, "{call}");
        }
    }

    #[test]
    fn a_call_in_another_shape_is_told_what_was_wrong() {
        for (call, says) in [
            (
                json!({"tool": "t", "args": "{\"query\":\"x\"}"}),
                "was text",
            ),
            (json!({"tool": "t", "args": ["x"]}), "was a list"),
            (json!({"tool": "t", "args": 3}), "was not an object"),
            (
                json!({"tool": "t", "arguments": {"query": "x"}}),
                "`arguments` was outside `args`",
            ),
            (
                json!({"tool": "t", "query": "x", "args": {}}),
                "`query` was outside `args`",
            ),
            (
                json!({"tool": "t", "arguments": {"query": "x"}, "args": {"_hq_mark": "hs-1"}}),
                "`arguments` was outside `args`",
            ),
        ] {
            let why = of(call.clone()).unwrap_or_else(|| panic!("{call} passed"));
            assert!(why.contains(says), "{why}");
            assert!(why.contains("nothing ran"), "{why}");
        }
    }
}
