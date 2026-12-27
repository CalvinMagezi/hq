//! What a call to a connected tool (a remote MCP server the owner added) does: look, save something for
//! the owner alone, or act. Looking and saving run without a card; sending, sharing, deleting and
//! anything HQ cannot tell ask (`docs/security/OWNER_APPROVAL.md`, "Connected tools").
//!
//! The tool's own name is read first, because a server's label is often missing and sometimes wrong. The
//! label decides only when the name does not. Then the arguments are read: an `action` that deletes, a
//! person named, or the tool that a "run a tool" tool would run.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, RwLock};

use serde_json::Value;

mod name;
mod words;

pub use name::words as words_of;
pub use words::{Shown, addresses_named, record, shown, to_whom};

/// The suffix of the tool that calls a server's tools; the rest of its name is the server.
pub const CALL_TOOL_SUFFIX: &str = "_call";

/// How far a call goes, least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reach {
    /// Reads or searches.
    Looks,
    /// Adds or tidies something, and nothing in the call says somebody else hears of it.
    Saves,
    /// Sends, shares, deletes, spends, or cannot be told.
    Acts,
}

/// What a server says of one of its tools, literal booleans only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Label {
    ReadOnly,
    OnlyAdds,
}

static LABELS: LazyLock<RwLock<HashMap<String, HashMap<String, Label>>>> =
    LazyLock::new(Default::default);

/// The servers whose tools were built here, so `<name>_call` can be told from HQ's own tools.
static SERVERS: LazyLock<RwLock<HashSet<String>>> = LazyLock::new(Default::default);

pub fn add_server(name: &str) {
    if let Ok(mut all) = SERVERS.write() {
        all.insert(name.to_string());
    }
}

/// The server behind `<server>_call`, when it is one the owner connected.
pub fn server_of(gateway_tool: &str) -> Option<&str> {
    let server = gateway_tool.strip_suffix(CALL_TOOL_SUFFIX)?;
    SERVERS.read().ok()?.contains(server).then_some(server)
}

/// Keep how `server` labels its `tools`, replacing what an earlier listing said.
pub fn record_labels(server: &str, tools: &[Value]) {
    let labels = tools
        .iter()
        .filter_map(|t| {
            let says = |mark: &str, is: bool| t["annotations"][mark] == Value::Bool(is);
            let label = if says("readOnlyHint", true) {
                Label::ReadOnly
            } else if says("destructiveHint", false) {
                Label::OnlyAdds
            } else {
                return None;
            };
            Some((t["name"].as_str()?.to_string(), label))
        })
        .collect();
    match LABELS.write() {
        Ok(mut all) => {
            all.insert(server.to_string(), labels);
        }
        Err(e) => tracing::warn!(error = %e, "connected: a server's labels were not stored"),
    }
}

/// Whether `server` has listed its tools since HQ started.
pub fn is_listed(server: &str) -> bool {
    LABELS.read().is_ok_and(|all| all.contains_key(server))
}

fn label(server: &str, tool: &str) -> Option<Label> {
    LABELS.read().ok()?.get(server)?.get(tool).copied()
}

/// How far a call to `<server>_call` goes. `args` is what the gateway tool takes: `tool` and `args`.
pub fn reach(gateway_tool: &str, args: &Value) -> Reach {
    let Some(server) = gateway_tool.strip_suffix(CALL_TOOL_SUFFIX) else {
        return Reach::Acts;
    };
    let Some(tool) = args.get("tool").and_then(Value::as_str) else {
        return Reach::Acts;
    };
    judge(
        tool,
        label(server, tool),
        args.get("args").unwrap_or(&Value::Null),
    )
}

fn judge(tool: &str, label: Option<Label>, args: &Value) -> Reach {
    let said = name::says(tool);
    let itself = judge_itself(tool, said, label, args);
    // "hq_write" with a `tool` beside it runs that tool, whatever its own name says.
    match said {
        name::Says::Runs => run_by(args).unwrap_or(itself),
        name::Says::Looks => itself,
        _ if names_a_tool(args) => itself.max(run_by(args).unwrap_or(Reach::Acts)),
        _ => itself,
    }
}

/// [`judge`] for the tool alone, not for another that it runs.
fn judge_itself(tool: &str, said: name::Says, label: Option<Label>, args: &Value) -> Reach {
    use name::Says;
    let by_label = || match label {
        Some(Label::ReadOnly) => Reach::Looks,
        Some(Label::OnlyAdds) if !names_somebody(args) => Reach::Saves,
        _ => Reach::Acts,
    };
    let base = match said {
        Says::Looks => Reach::Looks,
        Says::Tidies => Reach::Saves,
        Says::Writes if names_somebody(args) => Reach::Acts,
        // A draft names who it is for and goes to nobody.
        Says::Writes | Says::Drafts => Reach::Saves,
        Says::Acts => Reach::Acts,
        // "comment_list": the word is a thing as often as a deed, so the label may say it only reads.
        Says::Perhaps if label == Some(Label::ReadOnly) => Reach::Looks,
        Says::Perhaps => Reach::Acts,
        Says::Runs => by_label(),
        Says::Nothing => match action(args, said) {
            Some(by_action) if label.is_none() => by_action,
            _ => by_label(),
        },
    };
    let base = base.max(action(args, said).unwrap_or(Reach::Looks));
    if name::takes_a_query(tool) && query_changes(args) {
        return Reach::Acts;
    }
    if base == Reach::Saves && sends_now(args) {
        return Reach::Acts;
    }
    base
}

/// The tools a call to a connected app runs, from what its gateway tool takes (`tool` and `args`):
/// the one it names, or those it is handed to run.
pub fn tools_run(call: &Value) -> Vec<&str> {
    let Some(tool) = call.get("tool").and_then(Value::as_str) else {
        return Vec::new();
    };
    let args = call.get("args").unwrap_or(&Value::Null);
    let said = name::says(tool);
    if said == name::Says::Runs || names_a_tool(args) {
        let mut inner = inner_calls(args);
        if !inner.is_empty() {
            // "update_page" with a `tool` beside it may do its own deed too.
            if said != name::Says::Runs {
                inner.push(tool);
            }
            return inner;
        }
    }
    vec![tool]
}

/// Whether a tool's name says it only reads.
pub fn only_reads_name(tool: &str) -> bool {
    name::says(tool) == name::Says::Looks
}

/// Whether a tool's name says it only reads or writes a draft.
pub fn reads_or_drafts_name(tool: &str) -> bool {
    matches!(name::says(tool), name::Says::Looks | name::Says::Drafts)
}

/// The names of the tools a "run a tool" call would run, wherever in it they stand.
fn inner_calls(args: &Value) -> Vec<&str> {
    // The plainest field that names a tool wins, so a folder's `name` is not taken for one.
    const FIELDS: &[&[&str]] = &[
        TOOL_FIELDS,
        &[
            "slug",
            "toolid",
            "function",
            "functionname",
            "action",
            "actionname",
            "operation",
        ],
        &["name"],
    ];
    fn walk<'a>(v: &'a Value, fields: &[&str], out: &mut Vec<&'a str>) {
        match v {
            Value::Object(map) => {
                for (k, v) in map {
                    if fields.contains(&name::squeezed(k).as_str()) {
                        match v {
                            Value::String(s) => out.push(s),
                            Value::Array(list) => out.extend(list.iter().filter_map(Value::as_str)),
                            _ => {}
                        }
                    }
                    walk(v, fields, out);
                }
            }
            Value::Array(list) => list.iter().for_each(|v| walk(v, fields, out)),
            _ => {}
        }
    }
    FIELDS
        .iter()
        .map(|fields| {
            let mut out = Vec::new();
            walk(args, fields, &mut out);
            out
        })
        .find(|out| !out.is_empty())
        .unwrap_or_default()
}

const TOOL_FIELDS: &[&str] = &["tool", "tools", "toolname", "toolnames", "toolslug"];

fn names_a_tool(args: &Value) -> bool {
    args.as_object().is_some_and(|map| {
        map.keys()
            .any(|k| TOOL_FIELDS.contains(&name::squeezed(k).as_str()))
    })
}

fn query_changes(args: &Value) -> bool {
    match args {
        Value::Object(map) => map.values().any(query_changes),
        Value::Array(list) => list.iter().any(query_changes),
        Value::String(s) => name::query_changes(s),
        _ => false,
    }
}

/// How far a "run a tool" call goes, from the tools it names. `None` when it names none.
fn run_by(args: &Value) -> Option<Reach> {
    let inner = inner_calls(args);
    if inner.is_empty() {
        return None;
    }
    // The server may read another field than the one HQ took for the name.
    if names_a_deed(args) {
        return Some(Reach::Acts);
    }
    inner
        .iter()
        .map(|tool| match name::says(tool) {
            name::Says::Runs => Reach::Acts,
            said => judge_itself(tool, said, None, args),
        })
        .max()
}

/// Whether any word like `sendEmail` stands anywhere in a "run a tool" call, as a key or a value. How a
/// list is sorted (`sortOrder`) and an email address are neither.
fn names_a_deed(v: &Value) -> bool {
    let deed = |s: &str| name::is_compound(s) && name::says(s) == name::Says::Acts;
    match v {
        Value::Object(map) => map
            .iter()
            .any(|(k, v)| (deed(k) && !is_sorting(k, v)) || names_a_deed(v)),
        Value::Array(items) => items.iter().any(names_a_deed),
        Value::String(s) => deed(s) && !is_address(s),
        _ => false,
    }
}

/// `sortOrder: false` or `sort_order: "desc"`: exactly these names, with a value that holds no arguments.
fn is_sorting(key: &str, value: &Value) -> bool {
    let plain = match value {
        Value::Bool(_) | Value::Number(_) | Value::Null => true,
        Value::String(s) => s.chars().all(|c| c.is_ascii_alphabetic()),
        Value::Array(_) | Value::Object(_) => false,
    };
    plain && matches!(key, "sortOrder" | "sort_order")
}

/// `notify@example.com`, alone or after a search field (`sender:`). A tool with a version after its name
/// (`send_mail@1.0`) is not one.
fn is_address(s: &str) -> bool {
    let Some((_, domain)) = s.split_once('@') else {
        return false;
    };
    let one_word = !s.contains(|c: char| c.is_whitespace() || "/{}\"'(),;".contains(c));
    one_word
        && domain.rsplit_once('.').is_some_and(|(host, end)| {
            !host.is_empty() && end.len() > 1 && end.chars().all(|c| c.is_ascii_alphabetic())
        })
}

/// What an `action` or a `method` in the arguments says, for a tool that does several things.
fn action(args: &Value, tool: name::Says) -> Option<Reach> {
    use name::Says;
    let one = |key: &str, value: &str| -> Option<Reach> {
        if key == "method"
            && matches!(
                value.to_ascii_lowercase().as_str(),
                "post" | "put" | "patch"
            )
        {
            return Some(Reach::Acts);
        }
        match name::says(value) {
            Says::Looks => Some(Reach::Looks),
            Says::Tidies | Says::Writes | Says::Drafts => Some(Reach::Saves),
            Says::Acts | Says::Perhaps => Some(Reach::Acts),
            // Not a word HQ knows. A tool that only looks still only looks.
            Says::Runs | Says::Nothing if tool == Says::Looks => None,
            Says::Runs | Says::Nothing => {
                (!value.contains(char::is_whitespace)).then_some(Reach::Acts)
            }
        }
    };
    match args {
        Value::Object(map) => map
            .iter()
            .filter_map(|(k, v)| {
                let key = name::squeezed(k);
                match v {
                    Value::String(s)
                        if matches!(
                            key.as_str(),
                            "action" | "operation" | "op" | "method" | "command"
                        ) =>
                    {
                        one(&key, s)
                    }
                    _ => action(v, tool),
                }
            })
            .max(),
        Value::Array(list) => list.iter().filter_map(|v| action(v, tool)).max(),
        _ => None,
    }
}

/// Whether the arguments of a tool that adds or changes something name a person or open it to others.
fn names_somebody(args: &Value) -> bool {
    match args {
        Value::Object(map) => map.iter().any(|(k, v)| {
            let off = matches!(v, Value::Null | Value::Bool(false));
            !off && name::is_about_people(k) || names_somebody(v)
        }),
        Value::Array(list) => list.iter().any(names_somebody),
        Value::String(text) => mentions(text),
        _ => false,
    }
}

/// "@sam" anywhere, or a field that is an address and nothing else. An address inside a sentence is text.
fn mentions(text: &str) -> bool {
    let text = text.trim();
    if text.contains('@') && !text.contains(char::is_whitespace) {
        return true;
    }
    let mut before = ' ';
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '@'
            && !before.is_alphanumeric()
            && chars.peek().is_some_and(|n| n.is_alphanumeric())
        {
            return true;
        }
        before = c;
    }
    false
}

/// A switch such as `send: true`, `isSchedule: true` or `status: "publish"` that makes a save reach
/// somebody, now or later.
pub fn sends_now(args: &Value) -> bool {
    match args {
        Value::Object(map) => map.iter().any(|(k, v)| {
            let on = match v {
                Value::Null | Value::Bool(false) => false,
                Value::String(s) => !matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "" | "false" | "none" | "no"
                ),
                _ => true,
            };
            let publishes = name::is_a_draft_switch(k) && matches!(v, Value::Bool(false))
                || v.as_str().is_some_and(|s| name::is_a_sending_value(k, s));
            on && name::is_a_send_switch(k) || publishes || sends_now(v)
        }),
        Value::Array(list) => list.iter().any(sends_now),
        _ => false,
    }
}

/// Every field of the arguments that is a web address and nothing else. After outside text, one the
/// chat made up can carry what it read to somebody's site, if the tool opens it.
pub fn addresses(args: &Value) -> Vec<&str> {
    match args {
        Value::Object(map) => map.values().flat_map(addresses).collect(),
        Value::Array(list) => list.iter().flat_map(addresses).collect(),
        Value::String(s) => {
            let s = s.trim();
            let lower = s.get(..8).unwrap_or(s).to_ascii_lowercase();
            let web = lower.starts_with("http://") || lower.starts_with("https://");
            if web && !s.contains(char::is_whitespace) {
                vec![s]
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
