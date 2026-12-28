//! The tree an agent wrote, checked but not yet laid out.

use std::ops::Range;

/// What an element is. The names are the tag names of the markup.
macro_rules! kinds {
    ($($variant:ident => $name:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Kind { $($variant),* }

        impl Kind {
            pub(crate) fn name(self) -> &'static str {
                match self { $(Kind::$variant => $name),* }
            }

            pub(crate) fn from_name(name: &str) -> Option<Self> {
                match name { $($name => Some(Kind::$variant),)* _ => None }
            }

            pub(crate) const NAMES: &'static [&'static str] = &[$($name),*];
        }
    };
}

kinds! {
    Canvas => "canvas",
    Board => "board",
    Row => "row",
    Col => "col",
    Card => "card",
    Grid => "grid",
    Stack => "stack",
    Box => "box",
    Text => "text",
    Circle => "circle",
    Divider => "divider",
    Spacer => "spacer",
    Image => "image",
    Icon => "icon",
    Button => "button",
    Input => "input",
    Checkbox => "checkbox",
    Radio => "radio",
    Toggle => "toggle",
    Chip => "chip",
    Badge => "badge",
    Avatar => "avatar",
    Nav => "nav",
    Tabbar => "tabbar",
    Tab => "tab",
    Item => "item",
    Progress => "progress",
    Stat => "stat",
    Note => "note",
    Mindmap => "mindmap",
    Node => "node",
    Flow => "flow",
    Step => "step",
    Link => "link",
    Chart => "chart",
    Series => "series",
    Table => "table",
    Tr => "tr",
    Timeline => "timeline",
    Event => "event",
    Sequence => "sequence",
    Actor => "actor",
    Message => "message",
    Model => "model",
    Part => "part",
}

impl Kind {
    /// Whether the engine draws it as one diagram of its own shape.
    pub(crate) fn is_diagram(self) -> bool {
        matches!(
            self,
            Kind::Mindmap
                | Kind::Flow
                | Kind::Chart
                | Kind::Table
                | Kind::Timeline
                | Kind::Sequence
        )
    }
}

/// One element of the markup.
#[derive(Debug, Clone)]
pub struct Element {
    pub(crate) kind: Kind,
    /// The id the markup gave, or one made from the kind and its order (`text3`).
    pub id: String,
    /// Whether the markup named it, so an edit to another element cannot renumber it.
    pub named: bool,
    pub(crate) attrs: Vec<(String, String)>,
    /// The element's own words (`<button>Continue</button>`), trimmed and unwrapped.
    pub(crate) text: String,
    pub(crate) children: Vec<Element>,
    /// Where the element is in the markup, in bytes.
    pub(crate) span: Range<usize>,
    pub(crate) line: u32,
}

impl Element {
    pub fn kind_name(&self) -> &'static str {
        self.kind.name()
    }

    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub(crate) fn flag(&self, name: &str) -> bool {
        matches!(self.attr(name), Some("true" | "yes" | "1" | ""))
    }

    pub(crate) fn number(&self, name: &str) -> Option<f32> {
        self.attr(name)
            .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
            .filter(|n| n.is_finite())
    }

    /// The element's words: its text content, or else the named attribute.
    pub(crate) fn words(&self, attr: &str) -> String {
        if self.text.is_empty() {
            self.attr(attr).unwrap_or_default().to_string()
        } else {
            self.text.clone()
        }
    }

    pub(crate) fn walk<'a>(&'a self, out: &mut Vec<&'a Element>) {
        out.push(self);
        for child in &self.children {
            child.walk(out);
        }
    }
}

/// A checked canvas.
#[derive(Debug, Clone)]
pub struct Canvas {
    pub(crate) root: Element,
}

impl Canvas {
    /// The theme and accent the whole canvas asks for.
    pub fn look(&self) -> (Option<&str>, Option<&str>) {
        (self.root.attr("theme"), self.root.attr("accent"))
    }

    /// The first `name` a board, mind map or flow gives itself, for a title.
    pub fn first_name(&self) -> Option<&str> {
        self.root.children.iter().find_map(|el| el.attr("name"))
    }

    /// The canvas element, or a stand-in when the markup was one bare board or diagram.
    pub fn root(&self) -> &Element {
        &self.root
    }

    /// The ids of the boards, in order. A diagram at the top level is a board of its own.
    pub fn board_ids(&self) -> Vec<&str> {
        self.root.children.iter().map(|b| b.id.as_str()).collect()
    }
}
