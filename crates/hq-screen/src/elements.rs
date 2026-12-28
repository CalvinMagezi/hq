//! What is on a screen by name: the buttons, links, fields and words an assistive program would
//! read, so a caller can press "Authorize" without guessing where it is. A screen reports them
//! ([`crate::Screen::elements`]); this finds the one meant and writes the list a caller gets.

use serde_json::{Value, json};

use crate::{Display, Fail};

/// Most elements one list carries.
pub(crate) const MAX_ELEMENTS: usize = 250;
const MAX_NAME: usize = 120;
const MAX_VALUE: usize = 200;
/// Most near names a "nothing is called that" carries, and how much of each.
const MAX_NEAR: usize = 3;
const NEAR_NAME: usize = 60;

/// One thing on the screen, placed in the units the pointer moves in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Element {
    /// `button`, `link`, `field`, `checkbox`, `radio`, `menu`, `tab`, `text` or `other`.
    pub role: String,
    pub name: String,
    /// What a field or a switch holds. Empty for none, and always empty for a password.
    pub value: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub disabled: bool,
    pub focused: bool,
}

impl Element {
    pub(crate) fn middle(&self) -> (i32, i32) {
        (
            self.x.saturating_add((self.width / 2) as i32),
            self.y.saturating_add((self.height / 2) as i32),
        )
    }

    /// Whether a click at `(px, py)` would land on this, or within `slack` of it. A thing that
    /// covers much of the display is a pane, not the button under the pointer.
    pub(crate) fn under(&self, (px, py): (i32, i32), slack: u32, display: &Display) -> bool {
        let small = u64::from(self.width) * 10 <= u64::from(display.width) * 6
            && u64::from(self.height) * 5 <= u64::from(display.height);
        let within = |at: i32, from: i32, size: u32| {
            let (at, from, slack) = (i64::from(at), i64::from(from), i64::from(slack));
            at >= from - slack && at <= from + i64::from(size) + slack
        };
        small && within(px, self.x, self.width) && within(py, self.y, self.height)
    }

    fn on(&self, display: &Display) -> bool {
        let (x, y) = self.middle();
        self.width > 0
            && self.height > 0
            && (display.x..display.x.saturating_add(display.width as i32)).contains(&x)
            && (display.y..display.y.saturating_add(display.height as i32)).contains(&y)
    }
}

/// An element and what is inside it, as a platform read it. `handle` is how that platform finds
/// it again (`()` where a place on the screen is enough).
pub(crate) struct Tree<H> {
    pub element: Element,
    pub handle: H,
    pub children: Vec<Tree<H>>,
}

fn pressable(role: &str) -> bool {
    matches!(
        role,
        "button" | "link" | "checkbox" | "radio" | "tab" | "menu"
    )
}

/// The words inside something, for a control that carries no name of its own.
fn words_in<H>(tree: &Tree<H>, out: &mut Vec<String>) {
    for child in &tree.children {
        if out.len() >= 8 {
            return;
        }
        let name = child.element.name.trim();
        if !name.is_empty() && !pressable(&child.element.role) {
            out.push(name.to_string());
        }
        words_in(child, out);
    }
}

/// The tree as a flat list, in reading order. A control is named by the words inside it when it has
/// no name, and those words are then not listed again: a web button and the text in it are one
/// thing, not two with the same name.
pub(crate) fn flatten<H>(tree: Tree<H>, inside_control: bool, out: &mut Vec<(Element, H)>) {
    let mut element = tree.element.clone();
    let control = pressable(&element.role);
    if control && element.name.trim().is_empty() {
        let mut words = Vec::new();
        words_in(&tree, &mut words);
        element.name = cut(&words.join(" "), MAX_NAME);
    }
    let named = !element.name.trim().is_empty();
    let Tree {
        handle, children, ..
    } = tree;
    let repeated = inside_control && matches!(element.role.as_str(), "text" | "other");
    let listed = element.role == "field" || control && named || named && !repeated;
    if listed {
        out.push((element, handle));
    }
    for child in children {
        flatten(child, inside_control || control && named, out);
    }
}

/// Which element a step means: its name as the list gave it, and when two share it, the role and
/// which one (1 is the first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub role: Option<String>,
    pub nth: Option<usize>,
}

/// Characters that are in a name and cannot be seen: direction marks, soft hyphens and the like.
/// The joiners that build emoji and some scripts are part of the name and stay.
fn unseen(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
    )
}

/// The form two names are compared in: without case, unseen characters or runs of spaces, and
/// with the quotes and dots a keyboard types (a Mac writes "Don’t Allow" and "Save As…"). Nothing
/// looser: the name a caller gives is what gets judged before it is pressed, so it has to be what
/// is pressed. Whatever judges a name compares it in this form too.
pub fn plain_name(name: &str) -> String {
    let typed: String = name
        .chars()
        .filter(|c| !unseen(*c))
        .map(|c| match c {
            '‘' | '’' => '\'',
            '“' | '”' => '"',
            c => c,
        })
        .collect();
    typed
        .replace('…', "...")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn cut(text: &str, most: usize) -> String {
    let seen: String = text.chars().filter(|c| !unseen(*c)).collect();
    let one_line = seen.split_whitespace().collect::<Vec<_>>().join(" ");
    match one_line.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &one_line[..end]),
        None => one_line,
    }
}

/// The elements on `display` called that, whatever their role.
fn called(all: &[Element], display: &Display, name: &str) -> Vec<usize> {
    let wanted = plain_name(name);
    // A name the list cut short still finds its element. A shorter one that ends in dots, as
    // "Open..." does, is a whole name.
    let short = wanted
        .strip_suffix("...")
        .filter(|s| s.chars().count() >= MAX_NAME / 2);
    all.iter()
        .enumerate()
        .filter(|(_, e)| e.on(display))
        .filter(|(_, e)| {
            let name = plain_name(&e.name);
            name == wanted || short.is_some_and(|s| name.starts_with(s))
        })
        .map(|(at, _)| at)
        .collect()
}

/// What a step is after when two things share a name: the control to press, or the field to fill,
/// and not the heading beside it that says the same.
fn meant(role: &str, filling: bool) -> bool {
    match filling {
        true => role == "field",
        false => pressable(role),
    }
}

/// Those `what` could mean, and of them the ones of the kind the step is after.
fn candidates(
    all: &[Element],
    display: &Display,
    what: &Named,
    filling: bool,
) -> (Vec<usize>, Vec<usize>) {
    let mut matches = called(all, display, &what.name);
    matches.retain(|at| what.role.as_deref().is_none_or(|r| r == all[*at].role));
    let preferred = matches
        .iter()
        .copied()
        .filter(|at| meant(&all[*at].role, filling))
        .collect();
    (matches, preferred)
}

/// Whether what `what` means is there and can be used, so there is nothing to wait for.
pub(crate) fn ready(all: &[Element], display: &Display, what: &Named, filling: bool) -> bool {
    let (matches, preferred) = candidates(all, display, what, filling);
    let pool = if preferred.is_empty() {
        matches
    } else {
        preferred
    };
    pool.iter().any(|at| !all[*at].disabled)
}

/// Why nothing matched, with what would.
fn missing(all: &[Element], display: &Display, what: &Named) -> String {
    let mut roles: Vec<&str> = called(all, display, &what.name)
        .iter()
        .map(|at| all[*at].role.as_str())
        .collect();
    roles.sort_unstable();
    roles.dedup();
    if let (Some(role), false) = (what.role.as_deref(), roles.is_empty()) {
        return format!(
            "nothing on the screen is called {:?} as a {role}; it is there as {}.",
            what.name,
            roles.join(" and ")
        );
    }
    // Only offered, never pressed: a step takes a whole name.
    let wanted = plain_name(&what.name);
    let mut near: Vec<String> = Vec::new();
    for e in all.iter().filter(|e| e.on(display)) {
        let name = plain_name(&e.name);
        let part = name.chars().count().min(wanted.chars().count()) >= 3;
        if part && (name.contains(&wanted) || wanted.contains(&name)) {
            let shown = format!("{:?}", cut(&e.name, NEAR_NAME));
            if !near.contains(&shown) {
                near.push(shown);
            }
        }
        if near.len() == MAX_NEAR {
            break;
        }
    }
    let near = match near.is_empty() {
        true => String::new(),
        false => format!(" Close to it: {}.", near.join(", ")),
    };
    format!(
        "nothing on the screen is called {:?}.{near} Read the screen again to see what is there.",
        what.name
    )
}

/// The `nth` of `matches`, counted as [`list`] numbers them: among those of one role.
fn nth_of(
    all: &[Element],
    matches: &[usize],
    what: &Named,
    n: usize,
    filling: bool,
) -> Result<usize, Fail> {
    let of = |role: &str| -> Vec<usize> {
        let same = |at: &&usize| all[**at].role == role;
        matches.iter().filter(same).copied().collect()
    };
    let mut numbered: Vec<&str> = matches
        .iter()
        .map(|at| all[*at].role.as_str())
        .filter(|role| of(role).len() > 1)
        .collect();
    numbered.sort_unstable();
    numbered.dedup();
    if numbered.len() > 1 {
        numbered.retain(|role| meant(role, filling));
        if numbered.len() != 1 {
            return Err((
                "invalid",
                format!(
                    "{:?} is numbered for more than one role: say the role as well as nth",
                    what.name
                ),
            ));
        }
    }
    let pool = match numbered.first() {
        Some(role) => of(role),
        None => matches.to_vec(),
    };
    pool.get(n.wrapping_sub(1)).copied().ok_or_else(|| {
        (
            "invalid",
            format!("there are only {} called {:?}", pool.len(), what.name),
        )
    })
}

/// The one element on `display` that is called that, with its place in `all`. `filling` says the
/// step writes into it, rather than presses it.
pub(crate) fn find(
    all: &[Element],
    display: &Display,
    what: &Named,
    filling: bool,
) -> Result<usize, Fail> {
    let (matches, preferred) = candidates(all, display, what, filling);
    let found = match (matches.as_slice(), what.nth) {
        ([], _) => return Err(("invalid", missing(all, display, what))),
        ([one], None) => *one,
        (many, Some(n)) => nth_of(all, many, what, n, filling)?,
        (_, None) if preferred.len() == 1 => preferred[0],
        (many, None) => {
            let roles: Vec<&str> = many.iter().map(|at| all[*at].role.as_str()).collect();
            return Err((
                "invalid",
                format!(
                    "{} things are called {:?} ({}): say which with role and nth",
                    many.len(),
                    what.name,
                    roles.join(", ")
                ),
            ));
        }
    };
    if all[found].disabled {
        return Err(("invalid", format!("{:?} is greyed out", what.name)));
    }
    Ok(found)
}

/// Whether `display` is not where most of what was read is: the front window is on another.
pub(crate) fn mostly_on<'a>(
    all: &[Element],
    display: &Display,
    others: impl IntoIterator<Item = &'a Display>,
) -> Option<usize> {
    let count = |d: &Display| all.iter().filter(|e| e.on(d)).count();
    let here = count(display);
    others
        .into_iter()
        .filter(|d| d.index != display.index)
        .map(|d| (count(d), d.index))
        .filter(|(there, _)| *there > here)
        .max()
        .map(|(_, index)| index)
}

/// The number of the display that has something called that, when `display` has nothing.
pub(crate) fn elsewhere<'a>(
    all: &[Element],
    display: &Display,
    others: impl IntoIterator<Item = &'a Display>,
    name: &str,
) -> Option<usize> {
    if !called(all, display, name).is_empty() {
        return None;
    }
    others
        .into_iter()
        .find(|d| d.index != display.index && !called(all, d, name).is_empty())
        .map(|d| d.index)
}

/// The list a caller gets for `display`: each with the middle of it as fractions of the picture.
pub(crate) fn list(all: &[Element], display: &Display) -> (Vec<Value>, bool) {
    let shown: Vec<&Element> = all
        .iter()
        .filter(|e| e.on(display) && (!e.name.trim().is_empty() || e.role == "field"))
        .collect();
    let part = |at: i32, from: i32, size: u32| {
        let part = f64::from(at - from) / f64::from(size.saturating_sub(1).max(1));
        (part.clamp(0.0, 1.0) * 1000.0).round() / 1000.0
    };
    let same =
        |a: &Element, b: &Element| a.role == b.role && plain_name(&a.name) == plain_name(&b.name);
    let rows = shown
        .iter()
        .take(MAX_ELEMENTS)
        .enumerate()
        .map(|(at, e)| {
            let (x, y) = e.middle();
            let mut row = json!({
                "role": e.role,
                "name": cut(&e.name, MAX_NAME),
                "x": part(x, display.x, display.width),
                "y": part(y, display.y, display.height),
            });
            if !e.value.is_empty() {
                row["value"] = json!(cut(&e.value, MAX_VALUE));
            }
            if e.disabled {
                row["disabled"] = json!(true);
            }
            if e.focused {
                row["focused"] = json!(true);
            }
            if shown.iter().filter(|o| same(o, e)).count() > 1 {
                row["nth"] = json!(shown[..=at].iter().filter(|o| same(o, e)).count());
            }
            row
        })
        .collect();
    (rows, shown.len() > MAX_ELEMENTS)
}
