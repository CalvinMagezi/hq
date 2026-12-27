//! Element names and structure: the names a model reaches for, and the shapes it gives a table,
//! a chart or a list.

use super::{Item, Node, Notes, attrs};
use crate::model::Kind;
use crate::parse::{allowed_children, takes_words};

/// Formatting inside a run of words, whose words are kept and whose styling is not.
const INLINE: &[&str] = &[
    "b", "strong", "i", "em", "u", "code", "span", "br", "font", "a",
];

/// Rewrites `node`, which sits inside an element already named `parent`, and everything in it.
pub(super) fn element(node: &mut Node, parent: &str, notes: &mut Notes) {
    rename(node, parent, notes);
    match node.tag.as_str() {
        "table" => table(node, notes),
        "chart" => chart(node, notes),
        _ => {}
    }
    titled(node, notes);
    if let Some(kind) = Kind::from_name(&node.tag) {
        inline(node, kind, notes);
        attrs::all(node, kind, notes);
        loose_words(node, kind, notes);
    }
    let parent = node.tag.clone();
    for item in &mut node.items {
        if let Item::El(child) = item {
            element(child, &parent, notes);
        }
    }
}

fn rename(node: &mut Node, parent: &str, notes: &mut Notes) {
    let lower = node.tag.to_ascii_lowercase();
    if lower != node.tag {
        notes.changed = true;
        node.tag = lower;
    }
    let tag = node.tag.as_str();
    // Inside a diagram the word for one of its pieces means that piece, whatever else it names.
    let within = match (parent, tag) {
        ("mindmap" | "node", "step" | "item" | "child" | "branch" | "topic" | "li") => Some("node"),
        ("flow", "node" | "item" | "box") => Some("step"),
        ("flow", "edge" | "arrow" | "connector" | "connection" | "transition" | "line") => {
            Some("link")
        }
        ("sequence", "link" | "edge" | "arrow" | "msg" | "call" | "step") => Some("message"),
        ("sequence", "participant" | "lifeline" | "node" | "lane") => Some("actor"),
        ("timeline", "item" | "step" | "milestone" | "li") => Some("event"),
        ("table", "row") => Some("tr"),
        ("chart", "dataset") => Some("series"),
        ("tabbar", "item" | "button" | "li") => Some("tab"),
        _ => None,
    };
    if let Some(new) = within {
        node.tag = new.to_string();
        notes.changed = true;
        return;
    }
    if Kind::from_name(tag).is_some() {
        return;
    }
    let (new, set): (&str, &[(&str, &str)]) = match tag {
        "div" | "section" | "main" | "article" | "aside" | "footer" | "container" | "column"
        | "vstack" | "vbox" | "view" | "panel" | "frame" | "group" | "form" => ("col", &[]),
        "header" | "navbar" | "appbar" | "topbar"
            if node.attr("title").is_some() || node.attr("back").is_some() =>
        {
            ("nav", &[])
        }
        "header" => ("col", &[]),
        "navbar" | "appbar" | "topbar" => ("nav", &[]),
        "tab-bar" | "bottombar" | "bottom-nav" => ("tabbar", &[]),
        "hstack" | "hbox" | "toolbar" | "actions" => ("row", &[]),
        "kanban" => ("row", &[("gap", "12"), ("align", "start")]),
        "screen" | "page" | "artboard" => ("board", &[]),
        "p" | "span" | "label" | "paragraph" => ("text", &[]),
        "h1" | "title" => ("text", &[("style", "title")]),
        "h2" | "heading" => ("text", &[("style", "heading")]),
        "h3" | "h4" | "h5" | "h6" | "subtitle" | "subheading" => ("text", &[("style", "subtitle")]),
        "small" | "caption" => ("text", &[("style", "caption")]),
        "b" | "strong" => ("text", &[("weight", "700")]),
        "i" | "em" | "code" | "u" => ("text", &[]),
        "hr" | "separator" => ("divider", &[]),
        "br" => ("spacer", &[]),
        "img" | "picture" => ("image", &[]),
        "switch" => ("toggle", &[]),
        "textarea" => ("input", &[("multiline", "true")]),
        "select" | "dropdown" => ("input", &[]),
        "tag" | "pill" => ("chip", &[]),
        "a" => ("button", &[("variant", "ghost")]),
        "pie" | "donut" | "piechart" | "pie-chart" => ("chart", &[("type", "donut")]),
        "barchart" | "bar-chart" => ("chart", &[("type", "bar")]),
        "linechart" | "line-chart" => ("chart", &[("type", "line")]),
        "ul" | "ol" | "list" => {
            list(node, notes);
            ("col", &[("gap", "6")])
        }
        "li" => ("text", &[]),
        _ => return,
    };
    for (k, v) in set {
        node.default_attr(k, *v);
    }
    node.tag = new.to_string();
    notes.changed = true;
}

/// Gives the rows of a list their marks. A row of words becomes text, a row of parts a row.
fn list(node: &mut Node, notes: &mut Notes) {
    let numbered = node.tag == "ol";
    let mut n = 0;
    for item in &mut node.items {
        let Item::El(li) = item else { continue };
        if !li.tag.eq_ignore_ascii_case("li") && !li.tag.eq_ignore_ascii_case("item") {
            continue;
        }
        // `<list><item title="…"/>` is a list of the canvas's own rows.
        if li.tag.eq_ignore_ascii_case("item") && !li.attrs.is_empty() {
            continue;
        }
        n += 1;
        notes.changed = true;
        let words_only = li.items.iter().all(|i| match i {
            Item::El(c) => INLINE.contains(&c.tag.to_ascii_lowercase().as_str()),
            _ => true,
        });
        if words_only {
            let mark = if numbered {
                format!("{n}. ")
            } else {
                "• ".to_string()
            };
            let words = format!("{mark}{}", li.words());
            li.items = vec![Item::Text(words)];
            li.tag = "text".to_string();
        } else {
            li.tag = "row".to_string();
        }
    }
}

/// Takes the elements out of `node` whose lowercased tag `take` accepts.
fn pull(node: &mut Node, take: impl Fn(&str) -> bool) -> Vec<Node> {
    let mut out = Vec::new();
    let mut kept = Vec::new();
    for item in node.items.drain(..) {
        match item {
            Item::El(c) if take(&c.tag.to_ascii_lowercase()) => out.push(c),
            other => kept.push(other),
        }
    }
    node.items = kept;
    out
}

/// A `<title>` written inside a diagram is its title.
fn titled(node: &mut Node, notes: &mut Notes) {
    let name = match node.tag.as_str() {
        "chart" | "table" | "timeline" | "sequence" => "title",
        "mindmap" | "flow" | "model" => "name",
        _ => return,
    };
    if let Some(title) = pull(node, |t| t == "title").first() {
        node.default_attr(name, title.words());
        notes.changed = true;
    }
}

/// `<thead>`, `<tbody>`, `<th>` and `<td>` become rows of `a | b`, with a heading row as `columns`.
fn table(node: &mut Node, notes: &mut Notes) {
    let wrapper = |t: &str| matches!(t, "thead" | "tbody" | "tfoot");
    let mut flat = Vec::new();
    for item in node.items.drain(..) {
        match item {
            Item::El(c) if wrapper(&c.tag.to_ascii_lowercase()) => {
                notes.changed = true;
                flat.extend(c.items);
            }
            other => flat.push(other),
        }
    }
    node.items = flat;

    let mut columns = None;
    let mut first = true;
    let mut heading_at = None;
    for (at, item) in node.items.iter_mut().enumerate() {
        let Item::El(row) = item else { continue };
        let tag = row.tag.to_ascii_lowercase();
        if !matches!(tag.as_str(), "tr" | "row" | "header") {
            continue;
        }
        let cell = |t: &str| matches!(t, "td" | "th" | "cell" | "col" | "column" | "text");
        let lows: Vec<String> = row
            .items
            .iter()
            .filter_map(|i| match i {
                Item::El(c) => Some(c.tag.to_ascii_lowercase()),
                _ => None,
            })
            .collect();
        let was_first = std::mem::replace(&mut first, false);
        if lows.is_empty() || !lows.iter().all(|t| cell(t)) {
            continue;
        }
        let cells: Vec<String> = pull(row, cell)
            .iter()
            .map(|c| c.words().replace('|', "/"))
            .collect();
        notes.changed = true;
        if tag == "header" || was_first && lows.iter().all(|t| t == "th") {
            columns = Some(cells.join(" | "));
            heading_at = Some(at);
        } else {
            row.items = vec![Item::Text(cells.join(" | "))];
            row.tag = "tr".to_string();
        }
    }
    if let (Some(columns), Some(at)) = (columns, heading_at) {
        node.items.remove(at);
        node.default_attr("columns", columns);
    }
}

/// A chart given one element per number (`<bar label value/>`, `<slice>`), or its numbers on
/// itself, becomes labels and one series.
fn chart(node: &mut Node, notes: &mut Notes) {
    let point = |t: &str| {
        matches!(
            t,
            "bar" | "slice" | "point" | "datum" | "data" | "value" | "item" | "entry" | "segment"
        )
    };
    let points = pull(node, point);
    if !points.is_empty() {
        notes.changed = true;
        let mut labels = Vec::new();
        let mut values = Vec::new();
        for p in &points {
            let pick = |names: &[&str]| names.iter().find_map(|n| p.attr(n)).map(str::to_string);
            let value = pick(&["value", "amount", "count", "y"]).unwrap_or_else(|| p.words());
            if value.trim().is_empty() {
                notes.leave_out(format!("<{}> with no value", p.tag), p.line);
                continue;
            }
            labels.push(
                pick(&["label", "name", "title", "x"])
                    .unwrap_or_else(|| (labels.len() + 1).to_string()),
            );
            values.push(value.trim().replace(' ', ""));
        }
        let comma = labels.iter().any(|l| l.contains(','));
        node.default_attr("labels", labels.join(if comma { " | " } else { ", " }));
        series(node, values.join(" "));
    }
    if let Some(values) = node
        .take_attr("values")
        .or_else(|| node.take_attr("data"))
        .filter(|v| !v.trim().is_empty())
    {
        notes.changed = true;
        series(node, values);
    }
}

fn series(node: &mut Node, values: String) {
    let mut s = Node::new("series", node.line);
    s.attrs.push(("values".to_string(), values));
    node.items.push(Item::El(s));
}

/// `<text>a <b>bold</b> word</text>`: the words stay, the formatting inside a line does not.
fn inline(node: &mut Node, kind: Kind, notes: &mut Notes) {
    if !takes_words(kind) || !matches!(allowed_children(kind), Some(&[]) | None) {
        return;
    }
    let formatted = node.items.iter().any(|i| match i {
        Item::El(c) => INLINE.contains(&c.tag.to_ascii_lowercase().as_str()),
        _ => false,
    });
    let only = node.items.iter().all(|i| match i {
        Item::El(c) => INLINE.contains(&c.tag.to_ascii_lowercase().as_str()),
        _ => true,
    });
    if formatted && only {
        notes.changed = true;
        node.items = vec![Item::Text(node.words())];
    }
}

/// Words written where no words go: an attribute of the element, or a `<text>` in a container.
fn loose_words(node: &mut Node, kind: Kind, notes: &mut Notes) {
    let loose = node
        .items
        .iter()
        .any(|i| matches!(i, Item::Text(t) if !t.trim().is_empty()));
    if !loose || takes_words(kind) {
        return;
    }
    let target = match kind {
        Kind::Avatar | Kind::Icon => Some("name"),
        Kind::Stat | Kind::Progress | Kind::Input => Some("value"),
        Kind::Tab => Some("label"),
        Kind::Nav => Some("title"),
        Kind::Series => Some("values"),
        _ => None,
    };
    if let Some(name) = target {
        let words: Vec<String> = node
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Text(t) if !t.trim().is_empty() => Some(t.trim().to_string()),
                _ => None,
            })
            .collect();
        node.items.retain(|i| !matches!(i, Item::Text(_)));
        node.default_attr(name, words.join(" "));
        notes.changed = true;
        return;
    }
    if allowed_children(kind).is_some_and(|a| kind != Kind::Canvas && !a.contains(&Kind::Text)) {
        return;
    }
    notes.changed = true;
    for item in &mut node.items {
        if let Item::Text(t) = item
            && !t.trim().is_empty()
        {
            let mut text = Node::new("text", node.line);
            text.items.push(Item::Text(t.trim().to_string()));
            *item = Item::El(text);
        }
    }
}

/// Parts written straight onto the plane get a board to sit on, and a lone node gets its map.
pub(super) fn top(mut root: Node, notes: &mut Notes) -> Node {
    let Some(kind) = Kind::from_name(&root.tag) else {
        return root;
    };
    if kind == Kind::Node {
        notes.changed = true;
        let mut map = Node::new("mindmap", root.line);
        map.items.push(Item::El(root));
        return map;
    }
    if kind != Kind::Canvas {
        if !is_part(&root) {
            return root;
        }
        notes.changed = true;
        notes.wrapped = true;
        return board(vec![Item::El(root)]);
    }
    if !root
        .items
        .iter()
        .any(|i| matches!(i, Item::El(c) if is_part(c)))
    {
        return root;
    }
    notes.changed = true;
    notes.wrapped = true;
    let has_board = root
        .items
        .iter()
        .any(|i| matches!(i, Item::El(c) if c.tag == "board"));
    let items = std::mem::take(&mut root.items);
    if !has_board {
        root.items.push(Item::El(board(items)));
        return root;
    }
    let mut run = Vec::new();
    for item in items {
        match item {
            Item::El(c) if is_part(&c) => run.push(Item::El(c)),
            Item::El(c) => {
                if !run.is_empty() {
                    root.items.push(Item::El(board(std::mem::take(&mut run))));
                }
                root.items.push(Item::El(c));
            }
            other => root.items.push(other),
        }
    }
    if !run.is_empty() {
        root.items.push(Item::El(board(run)));
    }
    root
}

/// Something that is drawn on a board and cannot stand on the plane by itself.
fn is_part(node: &Node) -> bool {
    use Kind::*;
    Kind::from_name(&node.tag).is_some_and(|k| {
        !matches!(
            k,
            Canvas
                | Board
                | Mindmap
                | Flow
                | Chart
                | Table
                | Timeline
                | Sequence
                | Model
                | Tab
                | Node
                | Step
                | Link
                | Series
                | Tr
                | Event
                | Actor
                | Message
                | Part
        )
    })
}

fn board(items: Vec<Item>) -> Node {
    fn has_bars(items: &[Item]) -> bool {
        items.iter().any(|i| match i {
            Item::El(c) => matches!(c.tag.as_str(), "nav" | "tabbar") || has_bars(&c.items),
            _ => false,
        })
    }
    let mut board = Node::new("board", 1);
    // A screen with bars is a phone screen. Anything else is as large as what is on it.
    if !has_bars(&items) {
        board.default_attr("size", "auto");
        board.default_attr("pad", "24");
        board.default_attr("gap", "16");
    }
    board.items = items;
    board
}
