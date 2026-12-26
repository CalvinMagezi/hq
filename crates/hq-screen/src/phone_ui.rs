//! What is on an `adb` phone's screen by name, from the XML `uiautomator dump` writes.

use crate::elements::{self, Element, Tree};

/// Deepest tree and most nodes read from one dump.
const MAX_DEPTH: usize = 60;
const MAX_NODES: usize = 3000;

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let c = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => n.strip_prefix('#').and_then(|n| {
                let code = match n.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => n.parse().ok(),
                };
                code.and_then(char::from_u32)
            }),
        };
        match c {
            Some(c) => out.push(c),
            None => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The attributes of one tag, `key="value"` after another.
fn attributes(mut tag: &str) -> impl Iterator<Item = (&str, &str)> {
    std::iter::from_fn(move || {
        let (key, rest) = tag.split_once("=\"")?;
        let (value, rest) = rest.split_once('"')?;
        tag = rest;
        Some((key.trim(), value))
    })
}

/// `[0,66][1080,2400]`.
fn bounds(value: &str) -> Option<(i32, i32, u32, u32)> {
    let mut n = value
        .split(['[', ']', ','])
        .filter(|p| !p.is_empty())
        .map(|p| p.parse::<i32>().ok());
    let (x, y, right, bottom) = (n.next()??, n.next()??, n.next()??, n.next()??);
    let side = |from: i32, to: i32| u32::try_from(to.saturating_sub(from)).unwrap_or(0);
    Some((x, y, side(x, right), side(y, bottom)))
}

fn element(tag: &str) -> Element {
    let (mut text, mut about, mut class) = (String::new(), String::new(), String::new());
    let (mut clickable, mut checkable, mut checked, mut password) = (false, false, false, false);
    let mut out = Element::default();
    for (key, value) in attributes(tag) {
        let on = value == "true";
        match key {
            "text" => text = unescape(value),
            "content-desc" => about = unescape(value),
            "class" => class = value.to_string(),
            "clickable" => clickable = on,
            "checkable" => checkable = on,
            "checked" => checked = on,
            "password" => password = on,
            "enabled" => out.disabled = !on,
            "focused" => out.focused = on,
            "bounds" => {
                if let Some((x, y, width, height)) = bounds(value) {
                    (out.x, out.y, out.width, out.height) = (x, y, width, height);
                }
            }
            _ => {}
        }
    }
    let field = class.ends_with("EditText") || class.ends_with("AutoCompleteTextView");
    let role = if field {
        "field"
    } else if checkable && class.ends_with("RadioButton") {
        "radio"
    } else if checkable {
        "checkbox"
    } else if class.ends_with("Button") || clickable {
        "button"
    } else if !text.is_empty() {
        "text"
    } else {
        "other"
    };
    out.role = role.to_string();
    // A field's text is what it holds; its description, if any, is its name.
    out.value = match role {
        "field" if !password => text.clone(),
        "checkbox" | "radio" => if checked { "on" } else { "off" }.to_string(),
        _ => String::new(),
    };
    out.name = if about.is_empty() && !password {
        text
    } else {
        about
    };
    out
}

/// The elements of one dump. Anything around the XML (adb's own line) is skipped.
pub(crate) fn parse(dump: &str) -> Vec<Element> {
    let leaf = |element| Tree {
        element,
        handle: (),
        children: Vec::new(),
    };
    // The open nodes, from the root down.
    let mut open: Vec<Tree<()>> = vec![leaf(Element::default())];
    let (mut seen, mut skipped) = (0, 0usize);
    let mut rest = dump;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        // A value cannot hold a `>`: it is written `&gt;`.
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        if let Some(body) = tag.strip_prefix("node ") {
            seen += 1;
            if seen > MAX_NODES {
                break;
            }
            let empty = body.ends_with('/');
            let node = leaf(element(body.strip_suffix('/').unwrap_or(body)));
            if empty {
                if let Some(parent) = open.last_mut() {
                    parent.children.push(node);
                }
            } else if open.len() >= MAX_DEPTH {
                skipped += 1;
            } else {
                open.push(node);
            }
        } else if tag == "/node" {
            if skipped > 0 {
                skipped -= 1;
            } else if open.len() > 1
                && let Some(node) = open.pop()
                && let Some(parent) = open.last_mut()
            {
                parent.children.push(node);
            }
        }
    }
    // A dump cut short still lists what it had.
    while open.len() > 1 {
        if let Some(node) = open.pop()
            && let Some(parent) = open.last_mut()
        {
            parent.children.push(node);
        }
    }
    let mut out = Vec::new();
    if let Some(root) = open.pop() {
        elements::flatten(root, false, &mut out);
    }
    out.into_iter().map(|(element, ())| element).collect()
}
