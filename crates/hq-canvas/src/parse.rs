//! Markup to a checked tree.
//!
//! The markup is XML. The habits a model brings from HTML are rewritten first (`tidy`), and what
//! has no place is left out and said, never dropped silently. The reader itself stays strict: it
//! refuses what it does not know, with the line and what would be right.

use crate::CanvasError;
use crate::model::{Canvas, Element, Kind};
use crate::tidy::{self, Tidied};

/// The most markup one canvas may hold.
pub(crate) const MAX_SOURCE: usize = 512 * 1024;
/// The most elements one canvas may hold.
pub(crate) const MAX_ELEMENTS: usize = 4000;
/// How deep elements may nest.
pub(crate) const MAX_DEPTH: usize = 32;

/// Attributes every drawn element takes.
const COMMON: &[&str] = &[
    "id", "w", "h", "grow", "pad", "gap", "align", "justify", "bg", "border", "radius", "shadow",
    "opacity", "color", "x", "y",
];
/// Attributes that set type.
const TYPE: &[&str] = &["style", "size", "weight", "text-align", "lines"];

fn own_attributes(kind: Kind) -> &'static [&'static str] {
    use Kind::*;
    match kind {
        Canvas => &["theme", "accent", "brand"],
        Board => &["name", "theme", "accent", "brand", "direction"],
        Row | Col | Card | Box => &["wrap"],
        Grid => &["cols"],
        Text => &[],
        Image => &["src", "fit", "alt"],
        Icon => &["name"],
        Button => &["variant", "icon", "label", "tone"],
        Input => &["label", "placeholder", "value", "icon", "type", "multiline"],
        Checkbox | Radio => &["label", "checked"],
        Toggle => &["label", "on"],
        Chip => &["label", "selected", "icon"],
        Badge => &["label", "tone"],
        Avatar => &["name", "src"],
        Nav => &["title", "back", "action"],
        Tab => &["label", "icon", "active"],
        Item => &["title", "subtitle", "icon", "avatar", "trailing", "chevron"],
        Progress => &["value", "tone"],
        Stat => &["label", "value", "delta", "tone"],
        Note => &["tone"],
        Mindmap => &["name", "direction", "layout"],
        Flow => &["name", "direction", "layout"],
        Node => &["text", "tone"],
        Step => &["shape", "tone", "label"],
        Link => &["from", "to", "label", "dashed"],
        Chart => &["type", "name", "title", "unit", "labels", "direction"],
        Series => &["name", "values", "tone"],
        Table => &["name", "title", "columns"],
        Tr => &["tone"],
        Timeline => &["name", "title", "direction"],
        Event => &["when", "title", "state", "tone"],
        Sequence => &["name", "title"],
        Actor => &["label"],
        Message => &["from", "to", "label", "dashed"],
        Model => &["name", "views", "units"],
        Part => &[
            "shape", "w", "h", "d", "dia", "top", "wall", "tube", "points", "bend", "holes",
            "finish", "round", "side", "align", "inset", "gap", "offset", "turn", "mirror",
            "repeat", "ring", "axis", "color", "on",
        ],
        Stack | Circle | Divider | Spacer | Tabbar => &[],
    }
}

/// Whether a `kind` takes the attribute `name`.
pub(crate) fn known(kind: Kind, name: &str) -> bool {
    use Kind::*;
    let typed = takes_words(kind) || matches!(kind, Input | Nav | Stat);
    own_attributes(kind).contains(&name)
        || (!matches!(kind, Canvas | Model | Part) && COMMON.contains(&name))
        || (matches!(kind, Model | Part) && name == "id")
        || (typed && TYPE.contains(&name))
        || (name == "size" && matches!(kind, Board | Circle | Icon | Avatar | Button))
}

/// Which children an element may hold. `None` means any drawn element.
pub(crate) fn allowed_children(kind: Kind) -> Option<&'static [Kind]> {
    use Kind::*;
    match kind {
        Canvas => Some(&[
            Board, Mindmap, Flow, Chart, Table, Timeline, Sequence, Model,
        ]),
        Model | Part => Some(&[Part]),
        Chart => Some(&[Series]),
        Table => Some(&[Tr]),
        Timeline => Some(&[Event]),
        Sequence => Some(&[Actor, Message]),
        Tabbar => Some(&[Tab]),
        Mindmap => Some(&[Node]),
        Node => Some(&[Node]),
        Flow => Some(&[Step, Link]),
        Text | Icon | Image | Divider | Spacer | Input | Checkbox | Radio | Toggle | Chip
        | Badge | Avatar | Progress | Stat | Tab | Step | Link | Series | Tr | Event | Actor
        | Message => Some(&[]),
        _ => None,
    }
}

pub(crate) fn takes_words(kind: Kind) -> bool {
    use Kind::*;
    matches!(
        kind,
        Text | Button
            | Checkbox
            | Radio
            | Toggle
            | Chip
            | Badge
            | Note
            | Node
            | Step
            | Item
            | Tr
            | Event
            | Actor
            | Message
    )
}

/// Attributes that may be written as a bare `true` in HTML habit (`<checkbox checked>`), which XML
/// does not allow. They are filled in before parsing.
const BARE: &[&str] = &[
    "checked",
    "on",
    "selected",
    "active",
    "back",
    "chevron",
    "dashed",
    "multiline",
    "wrap",
    "bold",
];

/// Elements HTML writes without an end.
const VOID: &[&str] = &["input", "br", "hr", "img"];

/// Entities HTML names and XML does not.
const NAMED: &[(&str, &str)] = &[
    ("&nbsp;", "\u{a0}"),
    ("&mdash;", "\u{2014}"),
    ("&ndash;", "\u{2013}"),
    ("&bull;", "\u{2022}"),
    ("&middot;", "\u{b7}"),
    ("&times;", "\u{d7}"),
    ("&rarr;", "\u{2192}"),
    ("&larr;", "\u{2190}"),
    ("&check;", "\u{2713}"),
    ("&hellip;", "\u{2026}"),
    ("&copy;", "\u{a9}"),
    ("&deg;", "\u{b0}"),
];

/// Makes markup a model wrote into XML: a code fence around it is taken off, `&` and `<` that
/// start nothing are escaped, a bare boolean attribute gets `="true"`, a value without quotes gets
/// them and `<br>` is closed. No line is added or removed, so line numbers stay right.
fn forgive(source: &str) -> String {
    let source = unfenced(source);
    let source = source.as_str();
    let mut out = String::with_capacity(source.len() + 64);
    let mut rest = source;
    // The name of the tag being read.
    let mut tag: Option<String> = None;
    let mut quote: Option<char> = None;
    while let Some(c) = rest.chars().next() {
        if c == '&' {
            if let Some((name, to)) = NAMED.iter().find(|(name, _)| rest.starts_with(name)) {
                out.push_str(to);
                rest = &rest[name.len()..];
                continue;
            }
            out.push_str(if starts_entity(rest) { "&" } else { "&amp;" });
            rest = &rest[1..];
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if let Some(name) = &tag {
            match c {
                '"' | '\'' => quote = Some(c),
                '>' => {
                    if VOID.contains(&name.as_str())
                        && !out.ends_with('/')
                        && !source.contains(&format!("</{name}>"))
                    {
                        out.push('/');
                    }
                    tag = None;
                }
                '=' => {
                    let after = rest[1..].trim_start_matches([' ', '\t']);
                    if !after.starts_with(['"', '\'', '\n', '\r']) {
                        let end = after
                            .find(|c: char| c.is_whitespace() || c == '>' || c == '<')
                            .unwrap_or(after.len());
                        let mut value = &after[..end];
                        if after[end..].starts_with('>') {
                            value = value.strip_suffix('/').unwrap_or(value);
                        }
                        if !value.is_empty() {
                            out.push_str("=\"");
                            out.push_str(&value.replace('&', "&amp;").replace('"', "&quot;"));
                            out.push('"');
                            rest = &after[value.len()..];
                            continue;
                        }
                    }
                }
                c if c.is_whitespace() => {
                    let after = rest[c.len_utf8()..].trim_start();
                    let word: String = after
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                        .collect();
                    if BARE.contains(&word.as_str()) {
                        let next = after[word.len()..].trim_start().chars().next();
                        if matches!(next, Some('/' | '>') | None)
                            || after[word.len()..].starts_with(char::is_whitespace)
                                && next != Some('=')
                        {
                            let skip = rest.len() - after.len() + word.len();
                            out.push_str(&rest[..skip]);
                            out.push_str("=\"true\"");
                            rest = &rest[skip..];
                            continue;
                        }
                    }
                }
                _ => {}
            }
        } else if c == '<' {
            if let Some(end) = rest.strip_prefix("<!--").and_then(|r| r.find("-->")) {
                let skip = end + 7;
                out.push_str(&rest[..skip]);
                rest = &rest[skip..];
                continue;
            }
            let next = rest[1..].chars().next().unwrap_or(' ');
            if !(next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?' | '_')) {
                out.push_str("&lt;");
                rest = &rest[1..];
                continue;
            }
            tag = Some(
                rest[1..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                    .collect::<String>()
                    .to_ascii_lowercase(),
            );
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The markup without a Markdown code fence around it.
fn unfenced(source: &str) -> String {
    let text = source.trim();
    let inner = text
        .strip_prefix("```")
        .and_then(|t| t.strip_suffix("```"))
        .and_then(|t| t.split_once('\n'));
    match inner {
        // The fence's line stays, empty, so that lines keep their numbers.
        Some((_, body)) => format!("\n{body}"),
        None => source.to_string(),
    }
}

fn starts_entity(s: &str) -> bool {
    ["&amp;", "&lt;", "&gt;", "&quot;", "&apos;", "&#"]
        .iter()
        .any(|e| s.starts_with(e))
}

fn err(line: u32, message: impl Into<String>) -> CanvasError {
    CanvasError::Markup {
        line,
        message: message.into(),
    }
}

/// The closest of `known` to `word`, when it is close enough to be a typo.
fn suggest<'a>(word: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    known
        .into_iter()
        .map(|k| (distance(word, k), k))
        .filter(|(d, k)| *d <= 2 && *d < k.len())
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| k)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != *cb);
            let next = (prev + cost).min(row[j] + 1).min(row[j + 1] + 1);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// Refuses markup nested so deep that the XML reader, which follows it one call per level, could
/// run out of stack. Counted on the raw text, before anything reads it.
fn too_deep(source: &str) -> bool {
    let mut depth = 0usize;
    let mut rest = source;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix("!--") {
            rest = after.find("-->").map_or("", |e| &after[e + 3..]);
        } else if rest.starts_with('/') {
            depth = depth.saturating_sub(1);
        } else if !rest.starts_with(['!', '?']) {
            let end = rest.find('>').unwrap_or(rest.len());
            if !rest[..end].ends_with('/') {
                depth += 1;
                // One for a wrapping <canvas> that may be added.
                if depth > MAX_DEPTH + 2 {
                    return true;
                }
            }
        }
    }
    false
}

struct Builder {
    /// Where each line starts, in bytes.
    lines: Vec<usize>,
    elements: usize,
    ids: std::collections::HashSet<String>,
    counters: std::collections::HashMap<&'static str, usize>,
}

impl Builder {
    fn line(&self, at: usize) -> u32 {
        self.lines.partition_point(|&start| start <= at) as u32
    }

    fn element(
        &mut self,
        node: roxmltree::Node<'_, '_>,
        depth: usize,
    ) -> Result<Element, CanvasError> {
        let line = self.line(node.range().start);
        let tag = node.tag_name().name();
        let Some(kind) = Kind::from_name(tag) else {
            let hint = match suggest(tag, Kind::NAMES.iter().copied()) {
                Some(s) => format!(" Did you mean <{s}>?"),
                None => format!(" The elements are: {}.", Kind::NAMES[1..].join(", ")),
            };
            return Err(err(line, format!("there is no <{tag}> element.{hint}")));
        };
        self.elements += 1;
        if self.elements > MAX_ELEMENTS {
            return Err(CanvasError::Limit(format!(
                "a canvas holds at most {MAX_ELEMENTS} elements; split it into two notes"
            )));
        }
        if depth > MAX_DEPTH {
            return Err(err(
                line,
                format!("elements nest more than {MAX_DEPTH} deep"),
            ));
        }

        let mut attrs = Vec::new();
        for a in node.attributes() {
            let name = a.name();
            if !known(kind, name) {
                let shared: &[&str] = match kind {
                    Kind::Model | Kind::Part => &["id"],
                    _ => COMMON,
                };
                // Never offer the word that was just refused, which TYPE holds for elements without text.
                let all = own_attributes(kind)
                    .iter()
                    .chain(shared)
                    .chain(TYPE)
                    .copied()
                    .filter(|known| *known != name);
                let hint = match suggest(name, all) {
                    Some(s) => format!(" Did you mean `{s}`?"),
                    None if !own_attributes(kind).is_empty() => {
                        let also = if matches!(kind, Kind::Model | Kind::Part) {
                            "id"
                        } else {
                            "the common ones"
                        };
                        format!(
                            " <{tag}> takes {} and {also}.",
                            own_attributes(kind).join(", ")
                        )
                    }
                    None => String::new(),
                };
                return Err(err(
                    line,
                    format!("<{tag}> has no `{name}` attribute.{hint}"),
                ));
            }
            let value = match name {
                // Words a person reads, where `\n` written out asks for a line break.
                "text" | "label" | "title" | "subtitle" | "value" | "placeholder" | "trailing"
                | "delta" | "alt" => line_breaks(a.value()),
                _ => a.value().to_string(),
            };
            attrs.push((name.to_string(), value));
        }

        let mut text = String::new();
        let mut children = Vec::new();
        for child in node.children() {
            if child.is_element() {
                let allowed = allowed_children(kind);
                if let Some(allowed) = allowed {
                    let ok = Kind::from_name(child.tag_name().name())
                        .is_none_or(|c| allowed.contains(&c));
                    if !ok {
                        let what = if allowed.is_empty() {
                            "no elements inside it".to_string()
                        } else {
                            let names: Vec<_> = allowed.iter().map(|k| k.name()).collect();
                            format!("only <{}> inside it", names.join(">, <"))
                        };
                        return Err(err(
                            self.line(child.range().start),
                            format!("<{tag}> takes {what}"),
                        ));
                    }
                }
                let built = self.element(child, depth + 1)?;
                if allowed.is_none() {
                    only_inside(&built, kind)?;
                }
                children.push(built);
            } else if child.is_text() {
                let piece = child.text().unwrap_or_default();
                if !piece.trim().is_empty() {
                    if !takes_words(kind) {
                        return Err(err(
                            self.line(child.range().start),
                            format!("<{tag}> takes no text of its own; put it in <text>"),
                        ));
                    }
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(&unwrap_lines(piece));
                }
            }
        }

        let (id, named) = match node.attribute("id").map(str::trim) {
            Some(id) if !id.is_empty() => {
                if !self.ids.insert(id.to_string()) {
                    return Err(err(line, format!("two elements have the id `{id}`")));
                }
                (id.to_string(), true)
            }
            _ => (String::new(), false),
        };

        Ok(Element {
            kind,
            id,
            named,
            attrs,
            text,
            children,
            span: node.range(),
            line,
        })
    }

    /// Gives every element without an id the next free one of its kind, in document order.
    fn number(&mut self, el: &mut Element) {
        if el.id.is_empty() && el.kind == Kind::Canvas && self.ids.insert("canvas".to_string()) {
            el.id = "canvas".to_string();
        }
        if el.id.is_empty() {
            loop {
                let n = self.counters.entry(el.kind.name()).or_insert(0);
                *n += 1;
                let id = format!("{}{n}", el.kind.name());
                if self.ids.insert(id.clone()) {
                    el.id = id;
                    break;
                }
            }
        }
        for child in &mut el.children {
            self.number(child);
        }
    }
}

/// A model whose parts cannot be built is refused here, with the line, like any other mistake.
/// The triangles of all models are counted together, so a canvas cannot use up a phone.
fn check_models(el: &Element, total: &mut usize) -> Result<(), CanvasError> {
    if el.kind == Kind::Model {
        let solid = crate::solid::build(el)?;
        *total += solid
            .pieces
            .iter()
            .map(|p| p.triangles.len())
            .sum::<usize>();
        if *total > crate::solid::MAX_TRIANGLES {
            return Err(CanvasError::Limit(
                "the 3D models are too detailed together; split them into two notes".into(),
            ));
        }
        return Ok(());
    }
    el.children
        .iter()
        .try_for_each(|child| check_models(child, total))
}

/// Elements that only make sense inside one parent.
fn only_inside(child: &Element, parent: Kind) -> Result<(), CanvasError> {
    let needs = match child.kind {
        Kind::Tab => Some(Kind::Tabbar),
        Kind::Node => Some(Kind::Mindmap),
        Kind::Step | Kind::Link => Some(Kind::Flow),
        Kind::Series => Some(Kind::Chart),
        Kind::Tr => Some(Kind::Table),
        Kind::Event => Some(Kind::Timeline),
        Kind::Actor | Kind::Message => Some(Kind::Sequence),
        Kind::Board | Kind::Canvas => Some(Kind::Canvas),
        Kind::Part if parent != Kind::Model && parent != Kind::Part => Some(Kind::Model),
        _ => None,
    };
    match needs {
        Some(need) if need != parent => Err(err(
            child.line,
            format!("<{}> goes inside <{}>", child.kind.name(), need.name()),
        )),
        _ => Ok(()),
    }
}

/// Text written over several lines of markup reads as one paragraph, and may still ask for breaks.
fn unwrap_lines(s: &str) -> String {
    line_breaks(&s.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// `\n` written out in an attribute or in text is a line break, which is how a model asks for one.
fn line_breaks(s: &str) -> String {
    s.replace("\\n ", "\n").replace("\\n", "\n")
}

/// The markup as it is read and stored: canvas markup, inside a <canvas> when it had several
/// top-level elements, with what had no place in it listed. A canvas is stored this way, so that
/// edits by element id cut it in the right places. Markup that is already canvas markup is kept
/// byte for byte.
pub fn tidy(source: &str) -> Result<Tidied, CanvasError> {
    if source.len() > MAX_SOURCE {
        return Err(CanvasError::Limit(format!(
            "the markup is over {} KB; split the canvas into two notes",
            MAX_SOURCE / 1024
        )));
    }
    let fixed = forgive(source);
    if too_deep(&fixed) {
        return Err(CanvasError::Limit(format!(
            "elements nest more than {MAX_DEPTH} deep"
        )));
    }
    let whole = match roxmltree::Document::parse(&fixed) {
        Ok(_) => None,
        // Several boards with no <canvas> around them.
        Err(roxmltree::Error::UnclosedRootNode | roxmltree::Error::UnexpectedEndOfStream) => None,
        Err(_) => Some(format!("<canvas>{fixed}</canvas>")),
    };
    let whole = match whole {
        Some(wrapped) if roxmltree::Document::parse(&wrapped).is_ok() => wrapped,
        _ => fixed,
    };
    tidy::rewrite(whole)
}

/// [`tidy`], for a caller that only needs the markup.
pub fn normalize(source: &str) -> Result<String, CanvasError> {
    Ok(tidy(source)?.markup)
}

/// Reads markup into a canvas.
pub fn parse(source: &str) -> Result<Canvas, CanvasError> {
    let text = normalize(source)?;
    let text = text.as_str();
    let doc = roxmltree::Document::parse(text).map_err(|e| {
        err(
            e.pos().row,
            format!("the markup is not well formed: {e}. Close every tag and quote every value"),
        )
    })?;

    let mut b = Builder {
        lines: std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect(),
        elements: 0,
        ids: Default::default(),
        counters: Default::default(),
    };
    let node = doc.root_element();
    let built = b.element(node, 0)?;
    let mut root = match built.kind {
        Kind::Canvas => built,
        Kind::Board
        | Kind::Mindmap
        | Kind::Flow
        | Kind::Chart
        | Kind::Table
        | Kind::Timeline
        | Kind::Sequence
        | Kind::Model => Element {
            kind: Kind::Canvas,
            id: String::new(),
            named: false,
            attrs: Vec::new(),
            text: String::new(),
            span: built.span.clone(),
            line: built.line,
            children: vec![built],
        },
        other => {
            return Err(err(
                built.line,
                format!(
                    "a canvas starts with <canvas>, <board>, <model> or a diagram such as \
                     <flow> or <chart>, not <{}>",
                    other.name()
                ),
            ));
        }
    };
    if root.children.is_empty() {
        return Err(err(
            root.line,
            "the canvas is empty: add a <board> or a diagram such as <flow> or <chart>",
        ));
    }
    b.number(&mut root);
    check_models(&root, &mut 0)?;
    Ok(Canvas { root })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_ampersand_and_bare_flags_are_forgiven() {
        let c = parse(
            r#"<board><checkbox checked label="Terms & privacy"/><text>A&amp;B & C</text></board>"#,
        )
        .unwrap();
        let board = &c.root.children[0];
        assert!(board.children[0].flag("checked"));
        assert_eq!(board.children[0].attr("label"), Some("Terms & privacy"));
        assert_eq!(board.children[1].text, "A&B & C");
    }

    #[test]
    fn several_boards_need_no_canvas_around_them() {
        let c = parse(r#"<board name="One"/><board name="Two"/>"#).unwrap();
        assert_eq!(c.board_ids(), ["board1", "board2"]);
    }

    #[test]
    fn mistakes_name_the_line_and_the_fix() {
        let e = parse("<board>\n<buton>Go</buton>\n</board>").unwrap_err();
        assert_eq!(
            e.to_string(),
            "line 2: there is no <buton> element. Did you mean <button>?"
        );
        let e = parse("<board>\n<buton>Go</buton>\n<kanban2/></board>").unwrap_err();
        assert!(
            e.to_string()
                .contains("<buton> (line 2), <kanban2> (line 3)"),
            "{e}"
        );
        let e = parse("<board><tab label=\"x\"/></board>").unwrap_err();
        assert!(e.to_string().contains("inside <tabbar>"), "{e}");
        let e = parse("<board><text>unclosed</board>").unwrap_err();
        assert!(e.to_string().contains("not well formed"), "{e}");
    }

    #[test]
    fn ids_are_unique_and_made_ones_skip_taken_names() {
        let c = parse(r#"<board><text id="text1">a</text><text>b</text></board>"#).unwrap();
        let ids: Vec<_> = c.root.children[0].children.iter().map(|e| &e.id).collect();
        assert_eq!(ids, ["text1", "text2"]);
        let e = parse(r#"<board><text id="a">a</text><text id="a">b</text></board>"#).unwrap_err();
        assert!(e.to_string().contains("two elements"), "{e}");
    }

    #[test]
    fn a_very_deep_or_very_large_canvas_is_refused() {
        let deep = format!(
            "<board>{}{}</board>",
            "<col>".repeat(40),
            "</col>".repeat(40)
        );
        assert!(parse(&deep).is_err());
        let wide = format!("<board>{}</board>", "<box/>".repeat(MAX_ELEMENTS + 1));
        assert!(matches!(parse(&wide), Err(CanvasError::Limit(_))));
    }
}
