//! A call to a connected tool in plain words, for the owner's card.

use serde_json::{Map, Value};

use super::{inner_calls, name, server_of};

/// What the owner is shown: "send an email in Zoho", and the call's own facts.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// What happens, to follow "HQ wants to".
    pub sentence: String,
    /// The arguments, taken out of the containers a service wraps them in. Nothing is left out.
    pub facts: Value,
}

/// The longest thing named in a sentence, in words.
const MAX_THING_WORDS: usize = 5;
/// What services wrap a call's own arguments in.
const CONTAINERS: &[&str] = &[
    "args",
    "arguments",
    "params",
    "parameters",
    "input",
    "inputs",
    "body",
    "data",
    "payload",
    "queryparams",
    "pathvariables",
    "pathparams",
    "requestbody",
];

/// `<server>_call` with `args`, or `None` when it is not a tool the owner connected.
pub fn shown(gateway_tool: &str, args: &Value) -> Option<Shown> {
    let server = server_of(gateway_tool)?;
    let outer = args.get("tool").and_then(Value::as_str)?;
    let given = args.get("args").unwrap_or(&Value::Null);
    let inner = matches!(name::says(outer), name::Says::Runs)
        .then(|| inner_calls(given))
        .unwrap_or_default();
    let place = place(server);
    let (tool, facts) = match inner.as_slice() {
        [one] => (*one, given),
        [] => (outer, given),
        several => {
            return Some(Shown {
                sentence: format!("do {} things in {place}", several.len()),
                facts: flat(given, None),
            });
        }
    };
    Some(Shown {
        sentence: sentence(tool, &place),
        facts: flat(facts, (tool != outer).then_some(tool)),
    })
}

/// `hq_zoho` as "Zoho".
fn place(server: &str) -> String {
    let words = name::words(server);
    let words = match words.as_slice() {
        [first, rest @ ..] if first == "hq" && !rest.is_empty() => rest,
        all => all,
    };
    let text = words.join(" ");
    let mut chars = text.chars();
    chars.next().map_or_else(
        || "a connected tool".into(),
        |c| c.to_uppercase().chain(chars).collect(),
    )
}

/// `ZohoMail_sendEmail` as "send an email in Zoho".
fn sentence(tool: &str, place: &str) -> String {
    let words = name::words(tool);
    let Some(at) = name::deed_at(&words) else {
        let name = words.join(" ");
        return format!("use \u{201c}{name}\u{201d} in {place}");
    };
    let verb = &words[at];
    let after: Vec<&str> = words[at + 1..].iter().map(String::as_str).collect();
    // "comment_create": what is made stands in front.
    let before: Vec<&str> = words[..at].iter().map(String::as_str).collect();
    let thing = if after.is_empty() {
        before.last().copied().into_iter().collect()
    } else {
        after
    };
    let thing = &thing[..thing.len().min(MAX_THING_WORDS)];
    let Some(first) = thing.first() else {
        return format!("{verb} something in {place}");
    };
    let joined = thing.join(" ");
    // One countable thing takes an article; "emails", "label to messages" and "all" do not.
    let bare = thing
        .last()
        .is_some_and(|w| w.ends_with('s') || matches!(*w, "mail" | "access"))
        || ["to", "from", "all", "in", "as", "and", "or"]
            .iter()
            .any(|w| thing.contains(w));
    if bare {
        return format!("{verb} {joined} in {place}");
    }
    let article = if first.starts_with(['a', 'e', 'i', 'o']) {
        "an"
    } else {
        "a"
    };
    format!("{verb} {article} {joined} in {place}")
}

/// The arguments in one level, so the card reads "To" and "Subject" and not "Body: to address: ...".
/// `said` is the inner tool's name, which the sentence already gives.
fn flat(args: &Value, said: Option<&str>) -> Value {
    fn put(out: &mut Map<String, Value>, key: &str, value: &Value) {
        let words = name::words(key);
        let mut key = match words
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            [
                "to" | "cc" | "bcc",
                "address" | "addresses" | "email" | "emails",
            ] => words[0].clone(),
            _ => words.join("_"),
        };
        // Two fields of one name are both shown.
        while out.contains_key(&key) {
            key.push_str("_2");
        }
        out.insert(key, value.clone());
    }
    fn walk(out: &mut Map<String, Value>, v: &Value, said: Option<&str>) {
        let Some(map) = v.as_object() else { return };
        for (k, v) in map {
            if CONTAINERS.contains(&name::squeezed(k).as_str()) && v.is_object() {
                walk(out, v, said);
            } else if said.is_none() || v.as_str() != said {
                put(out, k, v);
            }
        }
    }
    let mut out = Map::new();
    walk(&mut out, args, said);
    if out.is_empty() && !args.is_null() && !args.is_object() {
        out.insert("arguments".into(), args.clone());
    }
    Value::Object(out)
}
