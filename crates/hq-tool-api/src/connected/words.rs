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

/// Where a call that reaches somebody names them.
const RECIPIENTS: &[&str] = &[
    "to",
    "cc",
    "bcc",
    "email",
    "emails",
    "email_address",
    "recipient",
    "recipients",
    "attendees",
    "invitees",
    "share_with",
];
/// Addresses a line of the record names before it only counts them.
const NAMED_RECIPIENTS: usize = 2;
const MAX_ADDRESS_CHARS: usize = 80;

/// One line of the Lockbox's record for `<server>_call`: what was done and, when it acts, to whom. No
/// content is in it. `None` when it is not a tool the owner connected.
pub fn record(gateway_tool: &str, args: &Value) -> Option<String> {
    let server = server_of(gateway_tool)?;
    let shown = shown(gateway_tool, args)?;
    let here = format!(" in {}", place(server));
    let mut line = capital(
        shown
            .sentence
            .strip_suffix(&here)
            .unwrap_or(&shown.sentence),
    );
    if super::reach(gateway_tool, args) == super::Reach::Acts {
        line.push_str(&to_whom(&shown.facts));
    }
    Some(line)
}

/// " to a@example.com, b@example.com and 2 more", from the fields of `facts` that name who a call goes
/// to; empty when they name nobody.
pub fn to_whom(facts: &Value) -> String {
    let to = addresses_named(facts);
    let named: Vec<&str> = to
        .iter()
        .take(NAMED_RECIPIENTS)
        .map(String::as_str)
        .collect();
    match to.len().saturating_sub(named.len()) {
        _ if named.is_empty() => String::new(),
        0 => format!(" to {}", named.join(", ")),
        more => format!(" to {} and {more} more", named.join(", ")),
    }
}

/// The mail addresses under the fields that name who a call goes to, each once.
pub fn addresses_named(facts: &Value) -> Vec<String> {
    fn take(out: &mut Vec<String>, value: &Value) {
        match value {
            Value::String(text) => {
                for word in text.split(|c: char| c.is_whitespace() || ",;<>\"'()".contains(c)) {
                    let fits = word.len() <= MAX_ADDRESS_CHARS
                        && word.chars().all(|c| c.is_ascii_graphic())
                        && word.split_once('@').is_some_and(|(who, at)| {
                            !who.is_empty() && at.contains('.') && !at.ends_with('.')
                        });
                    if fits && !out.iter().any(|o| o.eq_ignore_ascii_case(word)) {
                        out.push(word.to_string());
                    }
                }
            }
            Value::Array(all) => all.iter().for_each(|v| take(out, v)),
            Value::Object(map) => map.values().for_each(|v| take(out, v)),
            _ => {}
        }
    }
    fn walk(out: &mut Vec<String>, value: &Value) {
        match value {
            Value::Object(map) => {
                // "To" before the copies, whatever order the call gave them in.
                let mut fields: Vec<_> = map.iter().collect();
                fields.sort_by_key(|(k, _)| !name::words(k).first().is_some_and(|w| w == "to"));
                for (key, v) in fields {
                    let key = name::words(key).join("_");
                    let key = key.trim_end_matches("_2");
                    if RECIPIENTS.contains(&key) || key.ends_with("_email") && key != "from_email" {
                        take(out, v);
                    } else {
                        walk(out, v);
                    }
                }
            }
            Value::Array(all) => all.iter().for_each(|v| walk(out, v)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(&mut out, facts);
    out
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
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
