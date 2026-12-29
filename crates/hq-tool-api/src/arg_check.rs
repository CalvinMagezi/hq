//! Checks a tool call's arguments against the tool's own parameter schema, and fixes the slips a
//! model makes most (a number sent as a string, one item sent where a list was wanted).
//!
//! This is opt-in per tool (`HqTool::checks_arguments`). Many tools read their arguments with
//! helpers that quietly fall back to a default, so a wrong key does nothing and the model never
//! learns why. A tool that opts in gets a specific message instead: what is missing, which
//! argument name does not exist and which one was probably meant, and the call shape. A tool that
//! does not opt in runs as asked, and [`likely_ignored`] says beside its answer what it probably
//! passed over.
//!
//! Offline and deterministic: the schema and the arguments are all it reads.

use serde_json::{Map, Value};

use crate::tool_rank::nearest;

/// Argument names the runtime adds (`_hq_connector`, `_hq_caller_session`, ...). They are not the
/// model's and are never checked.
const RESERVED_PREFIX: &str = "_hq_";

/// The names without that prefix HQ itself sets on a call: the gateway's batch id, what governance
/// says of the turn, what the browser card was approved for, and a search passed on by a peer.
const SET_BY_HQ: [&str; 5] = [
    "batch_id",
    "expect_url_origin",
    "peer_hop",
    "sign_in",
    "untrusted_turn",
];

/// Words HQ's own tools use for one thing, each group in the order they are offered: a note is
/// `path` in one tool, `note` or `file` in the next, and a model carries the word over.
const SAME_THING: [&[&str]; 8] = [
    &["path", "note", "file", "note_path", "file_path", "filename"],
    &[
        "query",
        "q",
        "search",
        "search_query",
        "keywords",
        "question",
    ],
    &["content", "body", "text", "markdown", "message"],
    &["limit", "count", "max", "max_results", "top_k", "n"],
    &["folder", "directory", "dir", "notebook"],
    &["title", "name", "label", "subject"],
    &["at", "time", "when", "due", "due_date", "date"],
    &["since", "after", "from"],
];

/// The argument `key` was probably meant as, out of the ones not given yet: another word for the
/// same thing first, since a short word is a letter or two from many others (`path` from `at`),
/// then the closest spelling.
fn meant<'a>(free: &[&'a str], key: &str) -> Option<&'a str> {
    let key = key.trim().to_lowercase();
    SAME_THING
        .iter()
        .filter(|group| group.contains(&key.as_str()))
        .flat_map(|group| group.iter())
        .find_map(|word| free.iter().find(|name| *name == word))
        .or_else(|| nearest(free, &key, 1).first().map(|&i| &free[i]))
        .copied()
}

/// The arguments the schema requires that the call left out.
fn missing_from<'a>(parameters: &'a Value, args: &Map<String, Value>) -> Vec<&'a str> {
    parameters
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| args.get(*name).is_none_or(Value::is_null))
        .collect()
}

/// One argument that does not exist and one required argument missing are almost certainly the
/// same thing.
fn only_pair<'a>(unknown: usize, missing: &[&'a str]) -> Option<&'a str> {
    match missing {
        [name] if unknown == 1 => Some(name),
        _ => None,
    }
}

/// The required arguments a call left out, for a tool that failed without checking for them.
pub fn missing(parameters: &Value, args: &Value) -> Vec<String> {
    let none = Map::new();
    missing_from(parameters, args.as_object().unwrap_or(&none))
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// The arguments with safe type slips fixed, and what is still wrong with them.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub args: Value,
    pub problems: Vec<String>,
}

/// Check `args` against `parameters` (a JSON Schema object). A schema with no `properties` is
/// not checked, since there is nothing to check against.
pub fn check(parameters: &Value, args: Value) -> Checked {
    let Some(props) = parameters.get("properties").and_then(Value::as_object) else {
        return Checked {
            args,
            problems: Vec::new(),
        };
    };
    let mut problems = Vec::new();
    let mut map: Map<String, Value> = match args {
        Value::Object(m) => m,
        Value::Null => Map::new(),
        other => {
            return Checked {
                args: other,
                problems: vec!["the arguments must be an object of named values".to_string()],
            };
        }
    };

    let open = parameters
        .get("additionalProperties")
        .is_some_and(|v| v != &Value::Bool(false));
    let prop_names: Vec<&str> = props.keys().map(String::as_str).collect();
    let missing = missing_from(parameters, &map);
    let unknown: Vec<String> = map
        .keys()
        .filter(|k| {
            !k.starts_with(RESERVED_PREFIX)
                && !SET_BY_HQ.contains(&k.as_str())
                && !props.contains_key(*k)
                && !open
        })
        .cloned()
        .collect();

    for key in &unknown {
        // Offer the closest name the caller has not already used. When the spelling is nowhere
        // near but exactly one argument was sent that does not exist and exactly one required
        // argument is missing, the two are almost certainly the same thing.
        let free: Vec<&str> = prop_names
            .iter()
            .copied()
            .filter(|n| !map.contains_key(*n))
            .collect();
        let guess = meant(&free, key).or_else(|| only_pair(unknown.len(), &missing));
        problems.push(match guess {
            Some(g) => format!("`{key}` is not an argument (did you mean `{g}`?)"),
            None => format!("`{key}` is not an argument"),
        });
    }

    for name in &missing {
        problems.push(format!("`{name}` is required"));
    }

    drop_blank_optionals(parameters, props, &mut map);

    for (name, schema) in props {
        let Some(value) = map.get_mut(name) else {
            continue;
        };
        if value.is_null() {
            continue;
        }
        if let Some(problem) = fit(name, schema, value) {
            problems.push(problem);
        }
    }

    Checked {
        args: Value::Object(map),
        problems,
    }
}

/// Some models fill every optional argument they do not mean with `""`. Where an empty string
/// could not be a value (not a string argument, or not one of its choices), it means "not given".
fn drop_blank_optionals(
    parameters: &Value,
    props: &Map<String, Value>,
    map: &mut Map<String, Value>,
) {
    let required: Vec<&str> = parameters
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    map.retain(|name, value| {
        if value.as_str() != Some("") || required.contains(&name.as_str()) {
            return true;
        }
        let Some(schema) = props.get(name) else {
            return true;
        };
        let types = allowed_types(schema);
        let is_text = types.is_empty() || types.contains(&"string");
        let is_choice = schema
            .get("enum")
            .and_then(Value::as_array)
            .is_none_or(|options| options.iter().any(|o| o.as_str() == Some("")));
        is_text && is_choice
    });
}

/// What of `args` a tool that reads them leniently is likely to have ignored: names the schema does
/// not have, and values of a type it does not list. Nothing is changed and nothing is refused, so
/// what was approved is what runs. A missing argument is left to the tool, which knows its defaults.
pub fn likely_ignored(parameters: &Value, args: &Value) -> Vec<String> {
    let (Some(props), Some(map)) = (
        parameters.get("properties").and_then(Value::as_object),
        args.as_object(),
    ) else {
        return Vec::new();
    };
    let open = parameters
        .get("additionalProperties")
        .is_some_and(|v| v != &Value::Bool(false));
    let free: Vec<&str> = props
        .keys()
        .map(String::as_str)
        .filter(|name| !map.contains_key(*name))
        .collect();
    let missing = missing_from(parameters, map);
    let unknown = map
        .keys()
        .filter(|key| {
            !key.starts_with(RESERVED_PREFIX)
                && !SET_BY_HQ.contains(&key.as_str())
                && !props.contains_key(*key)
        })
        .count();
    map.iter()
        .filter(|(key, value)| {
            !value.is_null()
                && !key.starts_with(RESERVED_PREFIX)
                && !(SET_BY_HQ.contains(&key.as_str()) && !props.contains_key(*key))
        })
        .filter_map(|(key, value)| {
            let Some(schema) = props.get(key) else {
                return (!open).then(|| {
                    match meant(&free, key).or_else(|| only_pair(unknown, &missing)) {
                        Some(name) => {
                            format!("`{key}` is not an argument (did you mean `{name}`?)")
                        }
                        None => format!("`{key}` is not an argument"),
                    }
                });
            };
            let types = allowed_types(schema);
            (!types.is_empty() && !types.iter().any(|t| matches(t, value))).then(|| {
                format!(
                    "`{key}` should be {}, not {}",
                    describe(&types),
                    type_of(value)
                )
            })
        })
        .collect()
}

/// The JSON Schema type names a property allows.
fn allowed_types(schema: &Value) -> Vec<&str> {
    match schema.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

fn matches(ty: &str, v: &Value) -> bool {
    match ty {
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "null" => v.is_null(),
        _ => true,
    }
}

/// Make `value` fit `schema` when the fix cannot change its meaning, otherwise say why it does
/// not fit. Also checks an `enum`.
fn fit(name: &str, schema: &Value, value: &mut Value) -> Option<String> {
    let types = allowed_types(schema);
    if !types.is_empty()
        && !types.iter().any(|t| matches(t, value))
        && !coerce(&types, schema, value)
    {
        return Some(format!(
            "`{name}` should be {}, not {}",
            describe(&types),
            type_of(value)
        ));
    }
    if let (Some(options), Some(text)) = (
        schema.get("enum").and_then(Value::as_array),
        value.as_str().map(str::to_string),
    ) && !options.iter().any(|o| o.as_str() == Some(text.as_str()))
    {
        let names: Vec<&str> = options.iter().filter_map(Value::as_str).collect();
        let guess = nearest(&names, &text, 1).first().map(|&i| names[i]);
        return Some(match guess {
            Some(g) => format!(
                "`{name}` must be one of {} (did you mean `{g}`?)",
                names.join(", ")
            ),
            None => format!("`{name}` must be one of {}", names.join(", ")),
        });
    }
    None
}

fn describe(types: &[&str]) -> String {
    let words: Vec<&str> = types
        .iter()
        .filter(|t| **t != "null")
        .map(|t| match *t {
            "string" => "a string",
            "integer" => "a whole number",
            "number" => "a number",
            "boolean" => "true or false",
            "array" => "a list",
            "object" => "an object",
            other => other,
        })
        .collect();
    words.join(" or ")
}

/// The slips that cannot change what was meant: `"5"` for 5, `"true"` for true, 5 for `"5"`, and
/// one item where a list of them was wanted. Returns whether the value now fits.
fn coerce(types: &[&str], schema: &Value, value: &mut Value) -> bool {
    for ty in types {
        let fixed = match (*ty, &*value) {
            ("integer", Value::String(s)) => s.trim().parse::<i64>().ok().map(Value::from),
            ("number", Value::String(s)) => s
                .trim()
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number),
            ("boolean", Value::String(s)) => match s.trim().to_lowercase().as_str() {
                "true" => Some(Value::Bool(true)),
                "false" => Some(Value::Bool(false)),
                _ => None,
            },
            ("string", Value::Number(n)) => Some(Value::String(n.to_string())),
            ("string", Value::Bool(b)) => Some(Value::String(b.to_string())),
            ("array", v) if !v.is_array() && !v.is_object() => {
                // Only when the single item is what the list holds.
                let item_ok = schema
                    .get("items")
                    .map(|items| {
                        let t = allowed_types(items);
                        t.is_empty() || t.iter().any(|t| matches(t, v))
                    })
                    .unwrap_or(true);
                item_ok.then(|| Value::Array(vec![v.clone()]))
            }
            _ => None,
        };
        if let Some(f) = fixed {
            *value = f;
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "limit": {"type": "integer"},
                "recursive": {"type": "boolean"},
                "tags": {"type": "array", "items": {"type": "string"}},
                "mode": {"type": "string", "enum": ["read", "write", "append"]},
            },
            "required": ["path"],
        })
    }

    #[test]
    fn a_blank_optional_argument_that_could_not_be_a_value_counts_as_not_given() {
        let got = check(
            &schema(),
            json!({"path": "a.md", "limit": "", "mode": "", "recursive": "", "tags": ""}),
        );
        assert_eq!(got.problems, Vec::<String>::new());
        assert_eq!(got.args, json!({"path": "a.md"}));
        // A required one, and plain text, are still what was sent.
        assert_eq!(
            check(&schema(), json!({"path": ""})).args,
            json!({"path": ""})
        );
    }

    #[test]
    fn what_a_lenient_tool_would_pass_over_is_named_and_what_the_runtime_adds_is_not() {
        let said = |args: Value| likely_ignored(&schema(), &args);
        assert_eq!(
            said(json!({"path": "a.md", "limit": "5", "recursve": true})),
            [
                "`limit` should be a whole number, not a string",
                "`recursve` is not an argument (did you mean `recursive`?)",
            ]
        );
        // Fine as sent, left to the tool, or not the model's.
        for quiet in [
            json!({"path": "a.md", "limit": 5, "mode": "nonsense"}),
            json!({"limit": null}),
            json!({"path": "a.md", "_hq_trace_id": 1, "batch_id": "b", "untrusted_turn": true}),
            json!("a.md"),
        ] {
            assert!(said(quiet.clone()).is_empty(), "{quiet}");
        }
        let open = json!({"properties": {"a": {"type": "string"}}, "additionalProperties": true});
        assert!(likely_ignored(&open, &json!({"b": 1})).is_empty());
    }

    fn problems(args: Value) -> Vec<String> {
        check(&schema(), args).problems
    }

    #[test]
    fn a_correct_call_passes_unchanged() {
        let args = json!({"path": "a.md", "limit": 5, "mode": "read"});
        let c = check(&schema(), args.clone());
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!(c.args, args);
    }

    #[test]
    fn a_missing_required_argument_is_named() {
        assert_eq!(problems(json!({})), ["`path` is required"]);
        assert_eq!(problems(json!({"path": null})), ["`path` is required"]);
    }

    #[test]
    fn an_unknown_argument_points_at_the_closest_real_one() {
        let p = problems(json!({"path": "a", "limt": 3}));
        assert_eq!(p, ["`limt` is not an argument (did you mean `limit`?)"]);
        // Nothing like it by spelling, but it is the only unknown name and `path` is the only
        // missing required one, so it is offered.
        let p = problems(json!({"thing": "a.md"}));
        assert_eq!(
            p,
            [
                "`thing` is not an argument (did you mean `path`?)",
                "`path` is required"
            ]
        );
        // With two unknown names the pairing would be a guess, so none is made.
        let p = problems(json!({"thing": "a.md", "bogus": 1}));
        assert!(p.iter().all(|m| !m.contains("did you mean")), "{p:?}");
    }

    #[test]
    fn another_word_for_the_same_thing_beats_a_close_spelling() {
        let free = |names: &[&'static str], key: &str| meant(names, key);
        // `office_edit` takes `note` and `at`; `path` used to be told `at`.
        assert_eq!(free(&["action", "at", "note", "by"], "path"), Some("note"));
        assert_eq!(free(&["query", "limit", "mode"], "q"), Some("query"));
        assert_eq!(free(&["title", "path"], "file"), Some("path"));
        assert_eq!(free(&["query", "notebook"], "folder"), Some("notebook"));
        assert_eq!(free(&["title", "at", "repeat"], "time"), Some("at"));
        // No such word among them, and two letters are not a spelling of four.
        assert_eq!(free(&["at", "by"], "path"), None);
        assert_eq!(free(&["limit", "mode"], "limt"), Some("limit"));
    }

    #[test]
    fn an_argument_already_supplied_is_not_offered_as_the_fix() {
        let p = problems(json!({"path": "a", "pth": "b"}));
        assert_eq!(p.len(), 1);
        assert!(!p[0].contains("did you mean `path`"), "{p:?}");
    }

    #[test]
    fn harmless_type_slips_are_fixed_not_reported() {
        let c = check(
            &schema(),
            json!({"path": 7, "limit": "12", "recursive": "true", "tags": "draft"}),
        );
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!(
            c.args,
            json!({"path": "7", "limit": 12, "recursive": true, "tags": ["draft"]})
        );
    }

    #[test]
    fn a_value_that_cannot_be_fixed_says_what_was_wanted() {
        let p = problems(json!({"path": "a", "limit": "lots", "recursive": "maybe"}));
        assert!(
            p.contains(&"`limit` should be a whole number, not a string".to_string()),
            "{p:?}"
        );
        assert!(
            p.contains(&"`recursive` should be true or false, not a string".to_string()),
            "{p:?}"
        );
        let p = problems(json!({"path": {"a": 1}}));
        assert_eq!(p, ["`path` should be a string, not an object"]);
    }

    #[test]
    fn an_enum_value_that_is_not_allowed_lists_the_options() {
        let p = problems(json!({"path": "a", "mode": "writ"}));
        assert_eq!(
            p,
            ["`mode` must be one of read, write, append (did you mean `write`?)"]
        );
    }

    #[test]
    fn runtime_arguments_are_never_checked() {
        let c = check(
            &schema(),
            json!({"path": "a", "_hq_connector": "x", "_hq_caller_session": "s", "batch_id": "b"}),
        );
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!(c.args["_hq_connector"], "x");
    }

    #[test]
    fn a_schema_that_allows_extra_arguments_or_has_no_properties_is_not_policed() {
        let open = json!({"type": "object", "properties": {"a": {"type": "string"}}, "additionalProperties": true});
        assert!(check(&open, json!({"b": 1})).problems.is_empty());
        let none = json!({"type": "object"});
        assert!(check(&none, json!({"anything": 1})).problems.is_empty());
        assert!(
            check(&json!({}), json!("not an object"))
                .problems
                .is_empty()
        );
    }

    #[test]
    fn arguments_that_are_not_an_object_are_reported() {
        let p = problems(json!("just a string"));
        assert_eq!(p, ["the arguments must be an object of named values"]);
    }
}
