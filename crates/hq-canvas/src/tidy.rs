//! Markup as a model tends to write it, rewritten into the canvas's own before the strict reader.
//!
//! A model that knows HTML writes `<div>`, `padding="16px"`, `<td>` or a chart with one `<bar>` per
//! number. Refusing each in turn costs a call every time, and the meaning is rarely in doubt. So
//! the clear cases are rewritten, what has no place is left out **and said**, and only an element
//! that cannot be guessed is refused, all of them at once.
//!
//! The rewritten markup is what gets stored, so an edit by id works on one spelling. Canvas markup
//! comes through unchanged, byte for byte.

mod attrs;
mod shape;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use crate::CanvasError;
use crate::model::Kind;

pub(crate) use attrs::canonical as attribute_name;

/// One element while it is being rewritten.
pub(crate) struct Node {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub items: Vec<Item>,
    pub line: u32,
    /// Line breaks inside the start tag, written back so later lines keep their numbers.
    pub breaks: usize,
}

pub(crate) enum Item {
    El(Node),
    Text(String),
    Comment(String),
}

impl Node {
    pub fn new(tag: &str, line: u32) -> Self {
        Node {
            tag: tag.to_string(),
            attrs: Vec::new(),
            items: Vec::new(),
            line,
            breaks: 0,
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Sets an attribute the node does not have yet.
    pub fn default_attr(&mut self, name: &str, value: impl Into<String>) {
        if self.attr(name).is_none() {
            self.attrs.push((name.to_string(), value.into()));
        }
    }

    pub fn take_attr(&mut self, name: &str) -> Option<String> {
        let at = self.attrs.iter().position(|(k, _)| k == name)?;
        Some(self.attrs.remove(at).1)
    }

    /// Every word in the element and below it, with `<br>` as a written line break.
    pub fn words(&self) -> String {
        let mut out = String::new();
        for item in &self.items {
            let piece = match item {
                Item::Text(t) => t.split_whitespace().collect::<Vec<_>>().join(" "),
                Item::El(n) if n.tag.eq_ignore_ascii_case("br") => "\\n".to_string(),
                Item::El(n) => match n.words() {
                    w if w.is_empty() => ["label", "text", "title"]
                        .iter()
                        .find_map(|a| n.attr(a))
                        .unwrap_or_default()
                        .to_string(),
                    w => w,
                },
                Item::Comment(_) => String::new(),
            };
            if piece.is_empty() {
                continue;
            }
            if !out.is_empty() && !out.ends_with("\\n") && piece != "\\n" {
                out.push(' ');
            }
            out.push_str(&piece);
        }
        out
    }
}

/// What the rewrite found on the way.
#[derive(Default)]
pub(crate) struct Notes {
    pub changed: bool,
    /// A board was put around parts that had none.
    pub wrapped: bool,
    /// What was left out, with the first line it was on and how often.
    left_out: BTreeMap<String, (u32, usize)>,
}

impl Notes {
    pub fn leave_out(&mut self, what: impl Into<String>, line: u32) {
        self.changed = true;
        let seen = self.left_out.entry(what.into()).or_insert((line, 0));
        seen.1 += 1;
    }

    fn into_lines(self) -> Vec<String> {
        let mut all: Vec<_> = self.left_out.into_iter().collect();
        all.sort_by_key(|(_, (line, _))| *line);
        all.into_iter()
            .map(|(what, (line, times))| match times {
                1 => format!("line {line}: {what}"),
                n => format!("line {line} and {} more: {what}", n - 1),
            })
            .collect()
    }
}

/// Markup after the rewrite, and what had no place in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tidied {
    pub markup: String,
    /// Things that were written and are not drawn, each with its line.
    pub left_out: Vec<String>,
    /// A board was put around parts written without one.
    pub wrapped: bool,
}

/// Rewrites well formed `markup` into canvas markup. Markup that is not XML is returned as it is,
/// for the reader to report.
pub(crate) fn rewrite(markup: String) -> Result<Tidied, CanvasError> {
    let Ok(doc) = roxmltree::Document::parse(&markup) else {
        return Ok(Tidied {
            markup,
            left_out: Vec::new(),
            wrapped: false,
        });
    };
    let lines: Vec<usize> = markup.match_indices('\n').map(|(i, _)| i).collect();
    let mut root = read(&markup, doc.root_element(), &lines);
    let mut notes = Notes::default();
    shape::element(&mut root, "", &mut notes);
    let root = shape::top(root, &mut notes);

    let mut unknown = BTreeMap::new();
    find_unknown(&root, &mut unknown);
    // One is left to the reader, which suggests the nearest name.
    if unknown.len() > 1 {
        let mut all: Vec<_> = unknown.into_iter().collect();
        all.sort_by_key(|(_, line)| *line);
        let (line, list) = (
            all[0].1,
            all.iter()
                .map(|(tag, line)| format!("<{tag}> (line {line})"))
                .collect::<Vec<_>>()
                .join(", "),
        );
        return Err(CanvasError::Markup {
            line,
            message: format!(
                "there are no such elements: {list}. The elements are: {}",
                Kind::NAMES[1..].join(", ")
            ),
        });
    }
    if !notes.changed {
        return Ok(Tidied {
            markup,
            left_out: Vec::new(),
            wrapped: false,
        });
    }
    let mut out = String::with_capacity(markup.len() + 64);
    write(&root, &mut out);
    Ok(Tidied {
        markup: out,
        wrapped: notes.wrapped,
        left_out: notes.into_lines(),
    })
}

fn read(source: &str, node: roxmltree::Node<'_, '_>, lines: &[usize]) -> Node {
    let start = node.range().start;
    let mut out = Node::new(
        node.tag_name().name(),
        lines.partition_point(|&at| at < start) as u32 + 1,
    );
    out.attrs = node
        .attributes()
        .map(|a| (a.name().to_string(), a.value().to_string()))
        .collect();
    let open = source[node.range()].split('>').next().unwrap_or_default();
    out.breaks = open.matches('\n').count();
    for child in node.children() {
        if child.is_element() {
            out.items.push(Item::El(read(source, child, lines)));
        } else if child.is_comment() {
            out.items
                .push(Item::Comment(child.text().unwrap_or_default().to_string()));
        } else if child.is_text() {
            out.items
                .push(Item::Text(child.text().unwrap_or_default().to_string()));
        }
    }
    out
}

fn find_unknown(node: &Node, out: &mut BTreeMap<String, u32>) {
    if Kind::from_name(&node.tag).is_none() {
        out.entry(node.tag.clone()).or_insert(node.line);
    }
    for item in &node.items {
        if let Item::El(child) = item {
            find_unknown(child, out);
        }
    }
}

fn write(node: &Node, out: &mut String) {
    out.push('<');
    out.push_str(&node.tag);
    for (k, v) in &node.attrs {
        let v = v
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;")
            .replace('\n', "&#10;");
        out.push_str(&format!(" {k}=\"{v}\""));
    }
    out.extend(std::iter::repeat_n('\n', node.breaks));
    if node.items.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for item in &node.items {
        match item {
            Item::El(child) => write(child, out),
            Item::Text(t) => out.push_str(
                &t.replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;"),
            ),
            Item::Comment(c) => {
                out.push_str("<!--");
                out.push_str(c);
                out.push_str("-->");
            }
        }
    }
    out.push_str("</");
    out.push_str(&node.tag);
    out.push('>');
}
