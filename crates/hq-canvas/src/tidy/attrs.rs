//! Attribute names and values: the CSS and component library spellings of what the canvas has.

use super::{Item, Node, Notes};
use crate::model::Kind;
use crate::parse::{known, takes_words};

/// The canvas's name for `name` on a `kind`, or `name` when it is already right or unknown.
pub(crate) fn canonical(kind: Kind, name: &str) -> &str {
    use Kind::*;
    if known(kind, name) {
        return name;
    }
    let own = match (kind, name) {
        (Board, "title" | "label") => "name",
        (
            Button | Chip | Badge | Checkbox | Radio | Toggle | Tab | Step | Actor,
            "text" | "title" | "name",
        ) => "label",
        (Link | Message, "text" | "title") => "label",
        (Link | Message, "source" | "sender") => "from",
        (Link | Message, "target" | "receiver") => "to",
        (Checkbox | Radio, "selected" | "active" | "value") => "checked",
        (Toggle, "checked" | "selected" | "active" | "value") => "on",
        (Tab, "selected" | "current") => "active",
        (Chip, "active" | "checked") => "selected",
        (Stat, "title" | "name") => "label",
        (Stat, "change" | "trend") => "delta",
        (Item, "label" | "name" | "text") => "title",
        (Item, "description" | "caption" | "detail") => "subtitle",
        (Item, "value" | "meta" | "right") => "trailing",
        (Nav, "label" | "name" | "text") => "title",
        (Input, "hint") => "placeholder",
        (Input, "title" | "name" | "text") => "label",
        (Progress, "percent" | "percentage" | "progress") => "value",
        (Icon, "icon") => "name",
        (Image, "url" | "href" | "source") => "src",
        (Image, "label" | "description" | "title") => "alt",
        (Avatar, "label" | "title" | "initials") => "name",
        (Avatar, "image" | "url") => "src",
        (Event, "date" | "time" | "at") => "when",
        (Event, "label" | "name") => "title",
        (Event, "status") => "state",
        (Series, "data" | "value") => "values",
        (Series, "label" | "title") => "name",
        (Grid, "columns") => "cols",
        (Table, "headers" | "header") => "columns",
        (Mindmap | Flow, "title") => "name",
        (Node, "label" | "title" | "name" | "content") => "text",
        _ => "",
    };
    if !own.is_empty() {
        return own;
    }
    let shared = match name {
        "padding" => "pad",
        "width" => "w",
        "height" => "h",
        "background" | "background-color" | "bg-color" | "fill" => "bg",
        "colour" | "text-color" | "font-color" | "foreground" => "color",
        "border-radius" | "rounded" | "corner-radius" => "radius",
        "border-color" => "border",
        "font-size" => "size",
        "font-weight" => "weight",
        "spacing" => "gap",
        "flex" | "flex-grow" | "expand" => "grow",
        "align-items" | "alignment" => "align",
        "justify-content" => "justify",
        "box-shadow" | "elevation" => "shadow",
        "columns" => "cols",
        _ => return name,
    };
    if known(kind, shared) { shared } else { name }
}

/// `fontSize` and `Font-Size` are `font-size`.
fn kebab(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    let mut lower_before = false;
    for c in name.chars() {
        if c.is_ascii_uppercase() && lower_before {
            out.push('-');
        }
        lower_before = c.is_ascii_lowercase();
        out.push(if c == '_' {
            '-'
        } else {
            c.to_ascii_lowercase()
        });
    }
    out
}

/// Renames, converts or leaves out every attribute of `node`.
pub(super) fn all(node: &mut Node, kind: Kind, notes: &mut Notes) {
    // A model's numbers are its shape: a dimension left out would draw something else, so its
    // reader refuses what it does not know.
    if matches!(kind, Kind::Model | Kind::Part) {
        return;
    }
    let written = std::mem::take(&mut node.attrs);
    let mut kept: Vec<(String, String)> = Vec::new();
    // Right names first, so that a second spelling never displaces one.
    let mut others = Vec::new();
    for (name, value) in written {
        let css = name.eq_ignore_ascii_case("style") && value.contains(':');
        if known(kind, &name) && !css {
            let fixed = worth(kind, &name, &value);
            notes.changed |= fixed != value;
            kept.push((name, fixed));
        } else if css {
            notes.changed = true;
            for (k, v) in value.split(';').filter_map(|d| d.split_once(':')) {
                others.push((k.trim().to_string(), v.trim().to_string()));
            }
        } else {
            others.push((name, value));
        }
    }
    node.attrs = kept;
    for (written, value) in others {
        notes.changed = true;
        other(node, kind, &written, &value, notes);
    }
}

fn other(node: &mut Node, kind: Kind, written: &str, value: &str, notes: &mut Notes) {
    let lower = kebab(written);
    match lower.as_str() {
        "bold" if value != "false" && known(kind, "weight") => {
            return node.default_attr("weight", "700");
        }
        "display" | "flex-direction" | "direction"
            if matches!(kind, Kind::Col | Kind::Row | Kind::Box) =>
        {
            match value {
                "row" | "horizontal" => node.tag = "row".to_string(),
                "column" | "vertical" => node.tag = "col".to_string(),
                _ => {}
            }
            return;
        }
        _ => {}
    }
    // `text="…"` or `content="…"` on something whose words are written inside it.
    if matches!(lower.as_str(), "text" | "content")
        && takes_words(kind)
        && !known(kind, "label")
        && canonical(kind, &lower) == lower
        && !node.items.iter().any(|i| matches!(i, Item::Text(_)))
    {
        node.items.push(Item::Text(value.to_string()));
        return;
    }
    let name = canonical(kind, &lower).to_string();
    if known(kind, &name) {
        let value = worth(kind, &name, value);
        node.default_attr(&name, value);
        return;
    }
    let heading = matches!(lower.as_str(), "title" | "name" | "heading" | "header");
    if heading && matches!(kind, Kind::Col | Kind::Card | Kind::Box | Kind::Grid) {
        let mut text = Node::new("text", node.line);
        text.attrs.push(("style".into(), "subtitle".into()));
        text.items.push(Item::Text(value.to_string()));
        node.items.insert(0, Item::El(text));
        return;
    }
    let hint = if lower.starts_with("margin") {
        ": space things with `gap` or `pad`"
    } else {
        ""
    };
    notes.leave_out(
        format!(
            "<{}> has no `{written}`, so it was left out{hint}",
            kind.name()
        ),
        node.line,
    );
}

/// The canvas's word for a value, where another word is in common use.
fn worth(kind: Kind, name: &str, value: &str) -> String {
    let low = value.trim().to_ascii_lowercase();
    let word = match (kind, name, low.as_str()) {
        (Kind::Board, "size", "mobile" | "iphone" | "android" | "mobile-screen") => "phone",
        (Kind::Board, "size", "presentation" | "slides" | "16:9" | "widescreen") => "slide",
        (Kind::Board, "size", "web" | "laptop" | "computer") => "desktop",
        (Kind::Board, "size", "ipad") => "tablet",
        (Kind::Board, "size", "document" | "page") => "a4",
        (Kind::Board, "size", "poster") => "portrait",
        (Kind::Button, "size", "small") => "sm",
        (Kind::Button, "size", "medium") => "md",
        (Kind::Button, "size", "large") => "lg",
        (Kind::Button, "variant", "filled" | "solid" | "contained") => "primary",
        (Kind::Button, "variant", "outlined") => "outline",
        (Kind::Button, "variant", "text" | "link") => "ghost",
        (Kind::Button, "variant", "destructive") => "danger",
        (Kind::Chart, "type", "pie" | "doughnut") => "donut",
        (Kind::Chart, "type", "column") => "bar",
        (Kind::Chart, "type", "area") => "line",
        (Kind::Step, "shape", "diamond") => "decision",
        (Kind::Step, "shape", "pill" | "oval" | "terminator") => "start",
        (Kind::Step, "shape", "rect" | "rectangle" | "process") => "box",
        (_, "color" | "bg" | "border", "red") => "danger",
        (_, "color" | "bg" | "border", "green") => "success",
        (_, "color" | "bg" | "border", "blue") => "info",
        (_, "color" | "bg" | "border", "orange" | "yellow") => "warning",
        (_, "color" | "bg" | "border", "gray" | "grey") => "muted",
        (_, "color" | "bg" | "border", "transparent") => "none",
        (_, "align" | "justify", "flex-start" | "left" | "top") => "start",
        (_, "align" | "justify", "flex-end" | "right" | "bottom") => "end",
        (_, "align" | "justify", "space-between") => "between",
        (_, "align" | "justify", "space-around") => "around",
        (_, "align" | "justify", "space-evenly") => "evenly",
        (_, "weight", "bold") => "700",
        (_, "weight", "semibold") => "600",
        (_, "weight", "normal" | "regular") => "400",
        (_, "w" | "h", "full" | "stretch") => "fill",
        (_, "pad" | "gap" | "w" | "h" | "radius" | "size", _) if low.contains("px") => {
            return low.replace("px", "");
        }
        _ => return value.to_string(),
    };
    word.to_string()
}
