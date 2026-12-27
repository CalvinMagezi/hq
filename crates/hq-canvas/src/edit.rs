//! Changing a canvas by element id, so a small fix costs a small call and leaves everything else
//! as it was written.

use std::ops::Range;

use crate::model::{Canvas, Element};
use crate::parse::{normalize, parse, tidy};
use crate::{CanvasError, Layout};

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
            | Edit::Text { id, .. } => id,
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

fn apply_one(source: &mut String, edit: &Edit) -> Result<(), CanvasError> {
    let canvas = parse(source)?;
    // The element the edit names. A canvas with no <canvas> tag gets one when something is added
    // to the plane itself.
    if edit.id() == "canvas" && !source.trim_start().starts_with("<canvas") {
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
            let mut tag = format!("<{}", tag_of(el));
            for (key, value) in &all {
                tag.push_str(&format!(" {key}=\"{}\"", attr_text(value)));
            }
            tag.push_str(if closed { "/>" } else { ">" });
            source.replace_range(el.span.start..open_end, &tag);
        }
    }
    Ok(())
}

/// Applies `edits` in order to `source` and returns the new markup, which is checked: nothing is
/// returned unless all of it reads.
pub fn apply(source: &str, edits: &[Edit]) -> Result<String, CanvasError> {
    Ok(apply_noted(source, edits)?.0)
}

/// [`apply`], with what the new markup held that has no place on a canvas.
pub fn apply_noted(source: &str, edits: &[Edit]) -> Result<(String, Vec<String>), CanvasError> {
    let mut left_out = Vec::new();
    let mut text = normalize(source)?;
    let canvas = parse(&text)?;
    // Name every unnamed element an edit points at before changing anything, so that removing
    // `text1` does not turn `text2` into `text1` for the edit that follows. Last first, so the
    // earlier positions stay right.
    let mut unnamed = Vec::new();
    for edit in edits {
        if let Ok(el) = find(&canvas, edit.id())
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
            .and_then(|()| {
                // Back to canvas markup before the next change cuts into it.
                let tidied = tidy(&text)?;
                text = tidied.markup;
                left_out.extend(tidied.left_out);
                parse(&text).map(|_| ())
            })
            .map_err(|e| {
                CanvasError::NotFound(format!("change {} of {}: {e}", i + 1, edits.len()))
            })?;
    }
    Ok((normalize(&text)?, left_out))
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
