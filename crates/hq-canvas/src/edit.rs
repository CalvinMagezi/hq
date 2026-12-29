//! Changing a canvas by element id, so a small fix costs a small call and leaves everything else
//! as it was written.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::model::{Canvas, Element, Kind};
use crate::parse::{normalize, parse, tidy};
use crate::parts::pin;
use crate::{CanvasError, Layout};

/// Where a copied or moved element goes, by the id of what it goes next to.
#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    /// As the last thing inside it.
    Into(String),
    Before(String),
    After(String),
}

impl Place {
    fn id(&self) -> &str {
        match self {
            Place::Into(id) | Place::Before(id) | Place::After(id) => id,
        }
    }
}

/// One change.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Puts `markup` where element `id` was.
    Replace {
        id: String,
        markup: String,
    },
    Remove {
        id: String,
    },
    /// Adds `markup` as the last thing inside `id`.
    Append {
        id: String,
        markup: String,
    },
    Before {
        id: String,
        markup: String,
    },
    After {
        id: String,
        markup: String,
    },
    /// Sets attributes of `id`; `None` takes one away.
    Set {
        id: String,
        attrs: Vec<(String, Option<String>)>,
    },
    /// Replaces the words of `id`.
    Text {
        id: String,
        text: String,
    },
    /// Puts a second `id` right after it, or at `place`. Every id in the copy gets `-2`.
    Copy {
        id: String,
        place: Option<Place>,
    },
    Move {
        id: String,
        place: Place,
    },
}

impl Edit {
    fn id(&self) -> &str {
        match self {
            Edit::Replace { id, .. }
            | Edit::Remove { id }
            | Edit::Append { id, .. }
            | Edit::Before { id, .. }
            | Edit::After { id, .. }
            | Edit::Set { id, .. }
            | Edit::Text { id, .. }
            | Edit::Copy { id, .. }
            | Edit::Move { id, .. } => id,
        }
    }

    fn place(&self) -> Option<&Place> {
        match self {
            Edit::Copy { place, .. } => place.as_ref(),
            Edit::Move { place, .. } => Some(place),
            _ => None,
        }
    }
}

fn find<'a>(canvas: &'a Canvas, id: &str) -> Result<&'a Element, CanvasError> {
    let mut all = Vec::new();
    canvas.root.walk(&mut all);
    all.iter().find(|e| e.id == id).copied().ok_or_else(|| {
        let near: Vec<&str> = all
            .iter()
            .map(|e| e.id.as_str())
            .filter(|i| i.starts_with(id.trim_end_matches(|c: char| c.is_ascii_digit())))
            .take(8)
            .collect();
        CanvasError::NotFound(format!(
            "there is no element `{id}`{}",
            if near.is_empty() {
                "; read the canvas to see the ids".to_string()
            } else {
                format!("; there is {}", near.join(", "))
            }
        ))
    })
}

/// Where the start tag of the element at `span` ends (the byte after its `>`), and whether it
/// closed itself.
fn start_tag(source: &str, span: &Range<usize>) -> (usize, bool) {
    let mut quote = None;
    let mut last = ' ';
    for (i, c) in source[span.clone()].char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => return (span.start + i + 1, last == '/'),
            None => {}
        }
        last = c;
    }
    (span.end, true)
}

fn attr_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
        .replace('\n', "&#10;")
}

fn start_tag_text(tag: &str, attrs: &[(String, String)], closed: bool) -> String {
    let mut out = format!("<{tag}");
    for (key, value) in attrs {
        out.push_str(&format!(" {key}=\"{}\"", attr_text(value)));
    }
    out.push_str(if closed { "/>" } else { ">" });
    out
}

fn tag_of(el: &Element) -> &'static str {
    el.kind_name()
}

/// Writes `id="…"` into an element the markup left unnamed.
fn name(source: &mut String, el: &Element) {
    let at = el.span.start + 1 + tag_of(el).len();
    source.insert_str(at, &format!(" id=\"{}\"", attr_text(&el.id)));
}

/// The inside of the element: between its tags, expanding a self closed one.
fn inside(source: &mut String, el: &Element) -> Range<usize> {
    let (open_end, closed) = start_tag(source, &el.span);
    if closed {
        let tag = tag_of(el);
        source.replace_range(open_end - 2..open_end, &format!("></{tag}>"));
        return open_end - 1..open_end - 1;
    }
    let close = source[el.span.start..el.span.end]
        .rfind("</")
        .map_or(el.span.end, |i| el.span.start + i);
    open_end..close
}

/// The attributes of this kind of element that hold another element's id.
pub(crate) fn names_another(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Link | Kind::Message => &["from", "to"],
        Kind::Part => &["on"],
        _ => &[],
    }
}

/// The element's markup with a new id on everything in it, and links between them kept.
fn copied(source: &str, canvas: &Canvas, el: &Element) -> (String, String) {
    let mut all = Vec::new();
    canvas.root.walk(&mut all);
    let mut taken: HashSet<String> = all.iter().map(|e| e.id.clone()).collect();

    let mut mine = Vec::new();
    el.walk(&mut mine);
    let mut renamed: HashMap<&str, String> = HashMap::new();
    for e in &mine {
        // A copy of `home-2` is `home-3`, not `home-2-2`.
        let base = match e.id.rsplit_once('-') {
            Some((base, n)) if !base.is_empty() && n.parse::<u32>().is_ok() => base,
            _ => &e.id,
        };
        let mut n = 2;
        while taken.contains(&format!("{base}-{n}")) {
            n += 1;
        }
        let new = format!("{base}-{n}");
        taken.insert(new.clone());
        renamed.insert(&e.id, new);
    }

    let mut text = source[el.span.clone()].to_string();
    // Last first, so the earlier positions stay right.
    mine.sort_by_key(|e| std::cmp::Reverse(e.span.start));
    for e in mine {
        let at = e.span.start - el.span.start;
        let (open_end, closed) = start_tag(&text, &(at..text.len()));
        let mut attrs = e.attrs.clone();
        attrs.retain(|(k, _)| k != "id");
        for (key, value) in &mut attrs {
            if names_another(e.kind).contains(&key.as_str()) {
                if let Some(new) = renamed.get(value.as_str()) {
                    value.clone_from(new);
                }
            } else if key == "name" && e.kind == Kind::Board && e.id == el.id {
                value.push_str(" 2");
            }
        }
        attrs.insert(0, ("id".to_string(), renamed[e.id.as_str()].clone()));
        text.replace_range(at..open_end, &start_tag_text(tag_of(e), &attrs, closed));
    }
    (text, renamed[el.id.as_str()].clone())
}

/// Where `place` is in the markup, in bytes.
fn position(source: &mut String, canvas: &Canvas, place: &Place) -> Result<usize, CanvasError> {
    let target = find(canvas, place.id())?;
    Ok(match place {
        Place::Into(_) => inside(source, target).end,
        _ if target.id == "canvas" => {
            return Err(CanvasError::NotFound(
                "nothing goes beside the canvas; use `into`".into(),
            ));
        }
        Place::Before(_) => target.span.start,
        Place::After(_) => target.span.end,
    })
}

/// Makes a self closed `into` target hold children, before any position is taken.
fn open_target(source: &mut String, place: Option<&Place>) -> Result<(), CanvasError> {
    if let Some(Place::Into(id)) = place {
        let canvas = parse(source)?;
        let target = find(&canvas, id)?;
        if start_tag(source, &target.span).1 {
            inside(source, target);
        }
    }
    Ok(())
}

/// Returns the id of a copy it made, with what it was made from.
fn apply_one(source: &mut String, edit: &Edit) -> Result<Option<(String, String)>, CanvasError> {
    // Copying and moving renumber what is unnamed, so every id is written first.
    if matches!(edit, Edit::Copy { .. } | Edit::Move { .. }) {
        *source = pin(source)?;
    }
    let canvas = parse(source)?;
    // The element the edit names. A canvas with no <canvas> tag gets one when something is added
    // to the plane itself.
    let on_plane = edit.id() == "canvas" || edit.place().is_some_and(|p| p.id() == "canvas");
    if on_plane && !source.trim_start().starts_with("<canvas") {
        *source = format!("<canvas>{source}</canvas>");
        return apply_one(source, edit);
    }
    let el = find(&canvas, edit.id())?;
    match edit {
        Edit::Replace { markup, .. } => source.replace_range(el.span.clone(), markup.trim()),
        Edit::Remove { .. } => {
            if el.id == "canvas" {
                return Err(CanvasError::NotFound(
                    "the canvas itself cannot be removed".into(),
                ));
            }
            source.replace_range(el.span.clone(), "");
        }
        Edit::Append { markup, .. } => {
            let range = inside(source, el);
            source.insert_str(range.end, markup.trim());
        }
        Edit::Before { markup, .. } => source.insert_str(el.span.start, markup.trim()),
        Edit::After { markup, .. } => source.insert_str(el.span.end, markup.trim()),
        Edit::Text { text, .. } => {
            let range = inside(source, el);
            let escaped = text.replace('&', "&amp;").replace('<', "&lt;");
            source.replace_range(range, &escaped);
        }
        Edit::Copy { place, .. } => {
            if el.id == "canvas" {
                return Err(CanvasError::NotFound("the canvas cannot be copied".into()));
            }
            open_target(source, place.as_ref())?;
            let canvas = parse(source)?;
            let el = find(&canvas, edit.id())?;
            let (copy, new) = copied(source, &canvas, el);
            let at = match place {
                Some(place) => position(source, &canvas, place)?,
                None => el.span.end,
            };
            source.insert_str(at, &copy);
            return Ok(Some((el.id.clone(), new)));
        }
        Edit::Move { place, .. } => {
            open_target(source, Some(place))?;
            let canvas = parse(source)?;
            let el = find(&canvas, edit.id())?;
            let target = find(&canvas, place.id())?;
            if el.id == "canvas"
                || el.span.start <= target.span.start && target.span.end <= el.span.end
            {
                return Err(CanvasError::NotFound(format!(
                    "`{}` cannot move to itself or inside itself",
                    el.id
                )));
            }
            let moved = source[el.span.clone()].to_string();
            let at = position(source, &canvas, place)?;
            // Whichever is later in the markup first, so the other position stays right.
            if at >= el.span.end {
                source.insert_str(at, &moved);
                source.replace_range(el.span.clone(), "");
            } else {
                source.replace_range(el.span.clone(), "");
                source.insert_str(at, &moved);
            }
        }
        Edit::Set { attrs, .. } => {
            let (open_end, closed) = start_tag(source, &el.span);
            let mut all = el.attrs.clone();
            for (key, value) in attrs {
                // `padding` sets `pad`, rather than sit beside it.
                let key = &crate::tidy::attribute_name(el.kind, key).to_string();
                if !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || key.is_empty() {
                    return Err(CanvasError::NotFound(format!(
                        "`{key}` is not an attribute name"
                    )));
                }
                all.retain(|(k, _)| k != key);
                if let Some(v) = value {
                    all.push((key.clone(), v.clone()));
                }
            }
            let tag = start_tag_text(tag_of(el), &all, closed);
            source.replace_range(el.span.start..open_end, &tag);
        }
    }
    Ok(None)
}

/// Applies `edits` in order to `source` and returns the new markup, which is checked: nothing is
/// returned unless all of it reads.
pub fn apply(source: &str, edits: &[Edit]) -> Result<String, CanvasError> {
    Ok(apply_noted(source, edits)?.markup)
}

/// What a batch of edits did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub markup: String,
    /// What the new markup held that has no place on a canvas.
    pub left_out: Vec<String>,
    /// Each element that was copied, with the copy's id.
    pub copied: Vec<(String, String)>,
}

/// [`apply`], with what was left out and what was copied.
pub fn apply_noted(source: &str, edits: &[Edit]) -> Result<Applied, CanvasError> {
    let mut left_out = Vec::new();
    let mut copied = Vec::new();
    let mut text = normalize(source)?;
    let canvas = parse(&text)?;
    // Name every unnamed element an edit points at before changing anything, so that removing
    // `text1` does not turn `text2` into `text1` for the edit that follows. Last first, so the
    // earlier positions stay right.
    let mut unnamed = Vec::new();
    let asked = edits
        .iter()
        .flat_map(|e| [Some(e.id()), e.place().map(Place::id)])
        .flatten();
    for id in asked {
        if let Ok(el) = find(&canvas, id)
            && !el.named
            && el.id != "canvas"
            && !unnamed.iter().any(|e: &&Element| e.id == el.id)
        {
            unnamed.push(el);
        }
    }
    unnamed.sort_by_key(|e| std::cmp::Reverse(e.span.start));
    for el in unnamed {
        name(&mut text, el);
    }
    for (i, edit) in edits.iter().enumerate() {
        apply_one(&mut text, edit)
            .and_then(|copy| {
                // Back to canvas markup before the next change cuts into it.
                let tidied = tidy(&text)?;
                text = tidied.markup;
                left_out.extend(tidied.left_out);
                copied.extend(copy);
                parse(&text).map(|_| ())
            })
            .map_err(|e| {
                CanvasError::NotFound(format!("change {} of {}: {e}", i + 1, edits.len()))
            })?;
    }
    Ok(Applied {
        markup: normalize(&text)?,
        left_out,
        copied,
    })
}

/// The markup of one element, or of the whole canvas, with every id written.
pub fn markup_of(source: &str, id: Option<&str>) -> Result<String, CanvasError> {
    let text = pin(source)?;
    let Some(id) = id else { return Ok(text) };
    let canvas = parse(&text)?;
    let el = find(&canvas, id)?;
    Ok(text[el.span.clone()].to_string())
}

/// Every element with its id, size and first words, indented by depth, for a model to read.
pub fn outline(laid: &Layout) -> String {
    let mut out = String::new();
    for board in &laid.boards {
        out.push_str(&format!(
            "board {} \"{}\" {:.0}x{:.0}\n",
            board.id, board.name, board.w, board.h
        ));
        for el in board.elements() {
            out.push_str(&"  ".repeat(el.depth + 1));
            out.push_str(&format!(
                "{} {} {:.0}x{:.0} at {:.0},{:.0}",
                el.kind, el.id, el.w, el.h, el.x, el.y
            ));
            if !el.text.is_empty() {
                out.push_str(&format!(" \"{}\"", el.text));
            }
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str =
        r#"<board id="home"><text>One</text><text>Two</text><col id="list"/></board>"#;

    fn set(id: &str, key: &str, value: Option<&str>) -> Edit {
        Edit::Set {
            id: id.into(),
            attrs: vec![(key.into(), value.map(str::to_string))],
        }
    }

    #[test]
    fn ids_stay_put_through_a_batch_that_removes_an_earlier_one() {
        let out = apply(
            SRC,
            &[
                Edit::Remove { id: "text1".into() },
                Edit::Text {
                    id: "text2".into(),
                    text: "Second & last".into(),
                },
                Edit::Append {
                    id: "list".into(),
                    markup: "<chip label=\"a\"/>".into(),
                },
            ],
        )
        .unwrap();
        assert_eq!(
            out,
            r#"<board id="home"><text id="text2">Second &amp; last</text><col id="list"><chip label="a"/></col></board>"#
        );
    }

    #[test]
    fn attributes_are_set_and_taken_away_and_the_plane_can_grow() {
        let out = apply(
            SRC,
            &[
                set("home", "name", Some("Home \"A\"")),
                set("list", "gap", Some("4")),
                set("list", "gap", None),
                Edit::Append {
                    id: "canvas".into(),
                    markup: "<board id=\"two\"/>".into(),
                },
                Edit::Before {
                    id: "list".into(),
                    markup: "<divider/>".into(),
                },
            ],
        )
        .unwrap();
        assert!(out.starts_with("<canvas><board"), "{out}");
        assert!(out.contains("name=\"Home &quot;A&quot;\""), "{out}");
        assert!(out.contains("<divider/><col id=\"list\"/>"), "{out}");
        assert_eq!(parse(&out).unwrap().board_ids(), ["home", "two"]);
    }

    #[test]
    fn a_change_that_breaks_the_markup_changes_nothing() {
        let e = apply(
            SRC,
            &[Edit::Replace {
                id: "list".into(),
                markup: "<buton/>".into(),
            }],
        )
        .unwrap_err();
        assert!(e.to_string().contains("change 1 of 1"), "{e}");
        let e = apply(SRC, &[Edit::Remove { id: "nope".into() }]).unwrap_err();
        assert!(e.to_string().contains("no element `nope`"), "{e}");
    }
}
