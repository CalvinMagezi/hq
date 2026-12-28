//! The checks Ekyuma makes of a page besides looking at it: accessibility faults, how it sits at
//! other widths, how long it takes to load, and tests that can be run again.

use super::*;

/// The actions this file answers for.
pub(super) const ACTIONS: [&str; 6] = [
    "audit",
    "layout",
    "layout_diff",
    "speed",
    "save_check",
    "check",
];
/// The engine takes no more widths than this in one look.
const MAX_WIDTHS: usize = 3;
/// The largest check file passed on; the host holds the same line.
const MAX_CHECK: usize = 64 * 1024;

/// The tool's schema with the words these take.
pub(super) fn with_parameters(mut schema: Value) -> Value {
    let words = json!({
        "widths": { "type": "array", "items": { "type": "integer" }, "description": "layout: up to 3 window widths (default 390 and 1280)." },
        "width": { "type": "integer", "description": "speed: the window width (default 390)." },
        "name": { "type": "string", "description": "save_check: what the check tests." },
        "expect": { "type": "array", "items": { "type": "object" }, "description": "save_check: what the app shows at the end, like {\"expect_text\": \"1 left\"}. At least one." },
        "keep": { "type": "array", "items": { "type": "string" }, "description": "save_check: words of the app's test data to write as they are, not made up. Nothing private." },
        "skip": { "type": "array", "items": { "type": "integer" }, "description": "save_check: step numbers to leave out." },
        "check": { "type": "object", "description": "check: a check file, as save_check returns it: {name, base, steps}. base is one of this run's addresses. No sign_in." }
    });
    if let (Some(all), Value::Object(more)) = (schema["properties"].as_object_mut(), words) {
        all.extend(more);
    }
    schema
}

/// The check file as text, however it was sent.
fn file_of(args: &Value) -> Option<String> {
    match &args["check"] {
        Value::Object(o) if !o.is_empty() => Some(Value::Object(o.clone()).to_string()),
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// What is wrong with a call of one of these, if anything.
pub(super) fn mistake(action: &str, args: &Value) -> Option<String> {
    match action {
        "layout" => match args.get("widths") {
            None => None,
            Some(w) => (!w.as_array().is_some_and(|w| {
                !w.is_empty() && w.len() <= MAX_WIDTHS && w.iter().all(|n| n.as_u64().is_some())
            }))
            .then(|| format!("widths lists 1 to {MAX_WIDTHS} window widths, like [390, 1280]")),
        },
        "save_check" => (word(args, "name").is_empty()
            || !args["expect"].as_array().is_some_and(|e| !e.is_empty()))
        .then(|| {
            "save_check needs `name` and `expect`: what the app shows at the end, like [{\"expect_text\": \"saved\"}]"
                .to_string()
        }),
        "check" => match file_of(args) {
            None => Some("check needs `check`: a check file, as save_check returns it".into()),
            Some(file) => (file.len() > MAX_CHECK)
                .then(|| format!("a check file is at most {} KB", MAX_CHECK / 1024)),
        },
        _ => None,
    }
}

/// The lane request for one of these, or `None` for another action.
pub(super) fn request(action: &str, args: &Value) -> Option<Value> {
    if !ACTIONS.contains(&action) {
        return None;
    }
    let mut request = json!({ "op": action });
    let take: &[&str] = match action {
        "layout" => &["widths"],
        "speed" => &["url", "width"],
        "save_check" => &["name", "expect", "keep", "since", "skip"],
        _ => &[],
    };
    for key in take {
        if let Some(value) = args.get(*key).filter(|v| !v.is_null()) {
            request[*key] = value.clone();
        }
    }
    if action == "check" {
        request["file"] = json!(file_of(args));
    }
    Some(request)
}

/// Words for a computer whose host program was built before it knew these.
pub(super) fn too_old(computer: &str, action: &str, error: anyhow::Error) -> anyhow::Error {
    if ACTIONS.contains(&action) && error.to_string().contains("a lane takes") {
        anyhow::anyhow!(
            "{computer}'s host program cannot do `{action}` yet: update it with host_update, then start a new run"
        )
    } else {
        error
    }
}
