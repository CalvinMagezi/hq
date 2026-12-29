//! Steps and expectations of a page check, in the words of Ekyuma's check files
//! (`docs/TESTING_A_WEB_APP.md` there): each step is an object keyed by its verb, and a control is
//! named the way a snapshot shows it, `{"role": "button", "name": "Add"}`.

use serde_json::{Value, json};

pub(super) const MAX_STEPS: usize = 40;

const ACTS: [&str; 6] = ["click", "fill", "select", "set", "press", "submit"];
const OTHERS: [&str; 8] = [
    "open",
    "back",
    "expect",
    "expect_gone",
    "expect_text",
    "expect_no_text",
    "expect_url",
    "expect_no_problems",
];

/// What a step takes beside its verb. Models often write it inside the thing instead, as in
/// `{"fill": {"name": "Eggs", "text": "2"}}`.
const BESIDE: [&str; 7] = [
    "text", "option", "key", "checked", "value", "count", "disabled",
];

/// Every step with its verb, or what is wrong with the first that cannot be run. Both the check
/// made before the owner is asked and the run read the steps here.
pub(super) fn read(steps: Option<&Value>) -> Result<Vec<(&'static str, Value)>, String> {
    let list = match steps {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(all)) => all,
        Some(_) => return Err("steps is a list".into()),
    };
    if list.len() > MAX_STEPS {
        return Err(format!("at most {MAX_STEPS} steps in one check"));
    }
    list.iter()
        .enumerate()
        .map(|(n, step)| {
            let mut step = step.clone();
            lift(&mut step);
            let verb = verb(&step).map_err(|why| format!("step {}: {why}", n + 1))?;
            Ok((verb, step))
        })
        .collect()
}

/// Reads the other shapes models write. What was put inside the thing is moved beside the verb:
/// left inside it would be ignored, and an `expect` with its `value` there would pass without
/// looking at the value. `label` is a thing's name, and `value` is what a `fill` types.
fn lift(step: &mut Value) {
    let Some(object) = step.as_object_mut() else {
        return;
    };
    let mut found = Vec::new();
    for verb in ACTS.iter().chain(["expect", "expect_gone"].iter()) {
        if let Some(thing) = object.get_mut(*verb).and_then(Value::as_object_mut) {
            found.extend(BESIDE.iter().filter_map(|k| thing.remove_entry(*k)));
            if !thing.contains_key("name")
                && let Some(label) = thing.remove("label")
            {
                thing.insert("name".into(), label);
            }
        }
    }
    for (key, value) in found {
        object.entry(key).or_insert(value);
    }
    if object.contains_key("fill")
        && !object.contains_key("text")
        && let Some(value) = object.remove("value")
    {
        object.insert("text".into(), value);
    }
}

/// The verb of a step, or why the step cannot be run.
pub(super) fn verb(step: &Value) -> Result<&'static str, String> {
    let Some(object) = step.as_object() else {
        return Err("a step is an object like {\"click\": {\"name\": \"Add\"}}".into());
    };
    let found: Vec<&'static str> = ACTS
        .iter()
        .chain(OTHERS.iter())
        .copied()
        .filter(|v| object.contains_key(*v))
        .collect();
    let [verb] = found[..] else {
        return Err(format!(
            "a step has exactly one of {}, {}",
            ACTS.join(", "),
            OTHERS.join(", ")
        ));
    };
    let text = Value::is_string as fn(&Value) -> bool;
    let needs = match verb {
        "fill" => Some(("text", text, r#"{"fill": {"name": "Eggs"}, "text": "2"}"#)),
        "select" => Some((
            "option",
            text,
            r#"{"select": {"name": "Size"}, "option": "L"}"#,
        )),
        "press" => Some((
            "key",
            text,
            r#"{"press": {"name": "Search"}, "key": "Enter"}"#,
        )),
        "set" => Some((
            "checked",
            Value::is_boolean as fn(&Value) -> bool,
            r#"{"set": {"name": "Gift"}, "checked": true}"#,
        )),
        _ => None,
    };
    if let Some((key, ok, like)) = needs
        && !object.get(key).is_some_and(ok)
    {
        return Err(format!("{verb} needs `{key}`, like {like}"));
    }
    let arg = &object[verb];
    let right = match verb {
        "back" | "expect_no_problems" => true,
        "open" => arg.as_str().is_some_and(|p| p.starts_with('/')),
        "expect_text" | "expect_no_text" | "expect_url" => {
            arg.as_str().is_some_and(|s| !s.is_empty())
        }
        _ => ["role", "name", "name_has"]
            .iter()
            .any(|k| arg[*k].is_string()),
    };
    right.then_some(verb).ok_or_else(|| match verb {
        "open" => "open takes a path from the site's root, like \"/about.html\"".into(),
        v if v.starts_with("expect_") && v != "expect_gone" => format!("{v} takes words"),
        v => format!("{v} names a thing: {{\"role\": ..., \"name\": ...}}"),
    })
}

/// One line of a snapshot.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Node {
    depth: usize,
    role: String,
    name: String,
    value: Option<String>,
    hint: Option<String>,
    checked: Option<bool>,
    disabled: bool,
    hidden: bool,
    pub(super) reference: Option<String>,
}

/// A quoted word at the start of `text`, and what follows it.
fn quoted(text: &str) -> Option<(String, &str)> {
    let mut chars = text.strip_prefix('"')?.char_indices();
    let mut out = String::new();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => out.push(chars.next()?.1),
            '"' => return Some((out, &text[at + 2..])),
            c => out.push(c),
        }
    }
    None
}

fn node(line: &str) -> Option<Node> {
    let body = line.trim_start();
    let depth = (line.len() - body.len()) / 2;
    let body = body.strip_prefix("- ")?;
    let (role, mut rest) = body.split_once(' ').unwrap_or((body, ""));
    let mut n = Node {
        depth,
        role: role.to_string(),
        ..Node::default()
    };
    if let Some((name, after)) = quoted(rest) {
        n.name = name;
        rest = after;
    }
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return Some(n);
        }
        if let Some((value, after)) = rest.strip_prefix("value=").and_then(quoted) {
            n.value = Some(value);
            rest = after;
            continue;
        }
        if let Some((hint, after)) = rest.strip_prefix("hint=").and_then(quoted) {
            n.hint = Some(hint);
            rest = after;
            continue;
        }
        let (word, after) = rest.split_once(' ').unwrap_or((rest, ""));
        match word {
            "checked" => n.checked = Some(true),
            "unchecked" => n.checked = Some(false),
            "disabled" => n.disabled = true,
            "hidden" => n.hidden = true,
            // An address is one word, and the engine encodes brackets after its host, so the
            // reference that follows is the page's own.
            "->" => {
                rest = after.split_once(' ').map_or("", |(_, r)| r);
                continue;
            }
            w if w.starts_with("[e") && w.ends_with(']') => {
                n.reference = Some(w[1..w.len() - 1].to_string());
            }
            _ => {}
        }
        rest = after;
    }
}

/// A snapshot read back into what a step can look for. What a stylesheet hides is left out, with
/// everything inside it.
#[derive(Default)]
pub(super) struct Page {
    nodes: Vec<Node>,
    title: String,
    pub(super) url: String,
}

impl Page {
    pub(super) fn read(text: &str) -> Self {
        let mut page = Page::default();
        let mut hidden_above: Option<usize> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("page ") {
                let (title, rest) = quoted(rest).unwrap_or_else(|| (String::new(), rest));
                page.title = title;
                page.url = rest.split_whitespace().next().unwrap_or("").to_string();
                continue;
            }
            let Some(n) = node(line) else { continue };
            if hidden_above.is_some_and(|d| n.depth > d) {
                continue;
            }
            hidden_above = n.hidden.then_some(n.depth);
            if !n.hidden {
                page.nodes.push(n);
            }
        }
        page
    }

    /// What a person reads on the page, on one line.
    fn words(&self) -> String {
        let mut all = vec![self.title.as_str()];
        for n in &self.nodes {
            all.push(&n.name);
            all.extend(n.value.as_deref());
            all.extend(n.hint.as_deref());
        }
        squeeze(&all.join(" "))
    }

    fn matches(n: &Node, thing: &Value) -> bool {
        thing["role"].as_str().is_none_or(|r| n.role == r)
            && thing["name"]
                .as_str()
                .is_none_or(|x| squeeze(&n.name) == squeeze(x))
            && thing["name_has"]
                .as_str()
                .is_none_or(|x| squeeze(&n.name).contains(&squeeze(x)))
    }

    /// The places that match `thing`, looking `within` another thing when it says so.
    fn find(&self, thing: &Value) -> Vec<usize> {
        let inside: Vec<usize> = match thing.get("within").filter(|w| w.is_object()) {
            Some(within) => self
                .find(within)
                .into_iter()
                .flat_map(|at| {
                    let depth = self.nodes[at].depth;
                    (at + 1..self.nodes.len()).take_while(move |&i| self.nodes[i].depth > depth)
                })
                .collect(),
            None => (0..self.nodes.len()).collect(),
        };
        let mut found: Vec<usize> = inside
            .into_iter()
            .filter(|&i| Self::matches(&self.nodes[i], thing))
            .collect();
        found.sort_unstable();
        found.dedup();
        match thing["nth"].as_u64() {
            Some(n) => found
                .get((n as usize).wrapping_sub(1))
                .copied()
                .into_iter()
                .collect(),
            None => found,
        }
    }

    /// The one control a step acts on.
    pub(super) fn one(&self, thing: &Value) -> Result<&Node, String> {
        match self.find(thing)[..] {
            [at] => Ok(&self.nodes[at]),
            [] => Err(format!("nothing on the page is {thing}")),
            ref many => Err(format!(
                "{} things on the page are {thing}: add `nth` or `within`",
                many.len()
            )),
        }
    }

    /// Whether an expectation holds now, or what is there instead. `expect_no_problems` is judged
    /// elsewhere.
    pub(super) fn expect(&self, verb: &str, step: &Value) -> Result<(), String> {
        let arg = &step[verb];
        let words = arg.as_str().unwrap_or_default();
        let hold = |ok: bool, why: String| if ok { Ok(()) } else { Err(why) };
        match verb {
            "expect_text" => hold(
                self.words().contains(&squeeze(words)),
                format!("the page does not say {words:?}"),
            ),
            "expect_no_text" => hold(
                !self.words().contains(&squeeze(words)),
                format!("the page says {words:?}"),
            ),
            "expect_url" => hold(
                self.url.contains(words),
                format!("the address is {}", self.url),
            ),
            "expect_gone" => hold(
                self.find(arg).is_empty(),
                format!("{arg} is still on the page"),
            ),
            "expect" => {
                let found = self.find(arg);
                if let Some(count) = step["count"].as_u64() {
                    return hold(
                        found.len() as u64 == count,
                        format!("{} things are {arg}, not {count}", found.len()),
                    );
                }
                let Some(n) = found.first().map(|&i| &self.nodes[i]) else {
                    return Err(format!("nothing on the page is {arg}"));
                };
                if let Some(value) = step["value"].as_str() {
                    let is = n.value.as_deref().unwrap_or_default();
                    hold(is == value, format!("its value is {is:?}"))?;
                }
                if let Some(checked) = step["checked"].as_bool() {
                    hold(
                        n.checked == Some(checked),
                        format!("checked is {:?}", n.checked),
                    )?;
                }
                if let Some(disabled) = step["disabled"].as_bool() {
                    hold(
                        n.disabled == disabled,
                        format!("disabled is {}", n.disabled),
                    )?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// The worker's `act` for a step that presses something.
pub(super) fn action(verb: &str, step: &Value, reference: &str) -> Value {
    match verb {
        "fill" => json!({ "type": "fill", "reference": reference, "text": step["text"] }),
        "select" => json!({ "type": "select", "reference": reference, "option": step["option"] }),
        "set" => json!({ "type": "check", "reference": reference, "checked": step["checked"] }),
        "press" => json!({ "type": "press", "reference": reference, "key": step["key"] }),
        other => json!({ "type": other, "reference": reference }),
    }
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
